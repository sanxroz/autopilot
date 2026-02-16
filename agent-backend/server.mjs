import { createServer } from "node:http";
import { randomUUID, createHash } from "node:crypto";
import { mkdir, readFile, writeFile, rm } from "node:fs/promises";
import { dirname, join } from "node:path";
import { homedir } from "node:os";
import { createAnthropic } from "@ai-sdk/anthropic";
import { streamText } from "ai";
import { getAgentToolContext } from "./tool-registry.mjs";
import { closeLinearMcpRuntime } from "./mcp-linear.mjs";

const PORT = Number.parseInt(process.env.PORT ?? "8788", 10);
const HOST = process.env.HOST ?? "127.0.0.1";
const AUTH_FILE_PATH = process.env.AUTOPILOT_AGENT_AUTH_PATH ?? join(homedir(), ".local", "share", "autopilot", "agent-auth.json");
const ANTHROPIC_CLIENT_ID = process.env.AUTOPILOT_ANTHROPIC_CLIENT_ID ?? "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const ANTHROPIC_REDIRECT_URI = "https://console.anthropic.com/oauth/code/callback";
const pendingAnthropicAuth = new Map();
const PENDING_AUTH_CLEANUP_INTERVAL_MS = 60_000;
const PENDING_AUTH_MAX_ENTRIES = 100;

function isAllowedLocalRequest(req) {
  const origin = req.headers.origin;
  if (origin) {
    const allowed = /^https?:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?$/.test(origin);
    if (!allowed) return false;
  }
  const host = (req.headers.host ?? "").split(":")[0];
  if (host && host !== "127.0.0.1" && host !== "localhost" && host !== "[::1]") {
    return false;
  }
  return true;
}

function cleanupExpiredPendingAuth() {
  const now = Date.now();
  for (const [state, entry] of pendingAnthropicAuth) {
    if (entry.expiresAt < now) {
      pendingAnthropicAuth.delete(state);
    }
  }
  if (pendingAnthropicAuth.size > PENDING_AUTH_MAX_ENTRIES) {
    const sorted = [...pendingAnthropicAuth.entries()].sort((a, b) => a[1].expiresAt - b[1].expiresAt);
    const toRemove = sorted.slice(0, pendingAnthropicAuth.size - PENDING_AUTH_MAX_ENTRIES);
    for (const [state] of toRemove) {
      pendingAnthropicAuth.delete(state);
    }
  }
}

setInterval(cleanupExpiredPendingAuth, PENDING_AUTH_CLEANUP_INTERVAL_MS);

function sendJson(res, status, payload) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(payload));
}

async function readJson(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  const raw = Buffer.concat(chunks).toString("utf8").trim();
  return raw ? JSON.parse(raw) : {};
}

function base64UrlEncode(input) {
  return Buffer.from(input)
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/g, "");
}

function generateCodeVerifier() {
  return base64UrlEncode(randomUUID().replace(/-/g, "") + randomUUID().replace(/-/g, ""));
}

function codeChallengeFor(verifier) {
  const digest = createHash("sha256").update(verifier).digest();
  return base64UrlEncode(digest);
}

async function readAuthState() {
  try {
    const raw = await readFile(AUTH_FILE_PATH, "utf8");
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return {};
    return parsed;
  } catch {
    return {};
  }
}

async function writeAuthState(next) {
  await mkdir(dirname(AUTH_FILE_PATH), { recursive: true });
  await writeFile(AUTH_FILE_PATH, JSON.stringify(next, null, 2), { mode: 0o600 });
}

async function clearAnthropicAuth() {
  const current = await readAuthState();
  delete current.anthropic;
  await writeAuthState(current);
}

async function getAnthropicState() {
  const current = await readAuthState();
  return current.anthropic ?? null;
}

async function setAnthropicState(state) {
  const current = await readAuthState();
  current.anthropic = state;
  await writeAuthState(current);
}

function resolvedAnthropicApiKey() {
  return process.env.AUTOPILOT_ANTHROPIC_API_KEY || process.env.ANTHROPIC_API_KEY || null;
}

async function activeAnthropicApiKey() {
  const fromEnv = resolvedAnthropicApiKey();
  if (fromEnv) return fromEnv;
  const fromFile = await getAnthropicState();
  if (fromFile?.type === "api") {
    return fromFile.apiKey ?? null;
  }
  return null;
}

async function refreshAnthropicOauth(auth) {
  const response = await fetch("https://console.anthropic.com/v1/oauth/token", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      grant_type: "refresh_token",
      refresh_token: auth.refreshToken,
      client_id: ANTHROPIC_CLIENT_ID,
    }),
  });
  if (!response.ok) {
    throw new Error(`Anthropic OAuth refresh failed with status ${response.status}`);
  }
  const json = await response.json();
  const next = {
    type: "oauth",
    source: auth.source ?? "claude_pro_max_oauth",
    accessToken: json.access_token,
    refreshToken: json.refresh_token,
    expiresAt: Date.now() + Number(json.expires_in || 0) * 1000,
    createdAt: auth.createdAt ?? new Date().toISOString(),
    updatedAt: new Date().toISOString(),
  };
  await setAnthropicState(next);
  return next;
}

async function getValidAnthropicOauthState() {
  const auth = await getAnthropicState();
  if (!auth || auth.type !== "oauth") {
    return null;
  }
  const now = Date.now();
  if (!auth.accessToken || !auth.expiresAt || now >= Number(auth.expiresAt) - 60_000) {
    return refreshAnthropicOauth(auth);
  }
  return auth;
}

function mergeAnthropicBetaHeaders(existingValue) {
  const required = ["oauth-2025-04-20", "interleaved-thinking-2025-05-14"];
  const existing = String(existingValue || "")
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
  return [...new Set([...required, ...existing])].join(",");
}

function requestUrlFromInput(input) {
  try {
    if (typeof input === "string") return new URL(input);
    if (input instanceof URL) return new URL(input.toString());
    if (input instanceof Request) return new URL(input.url);
  } catch {
    return null;
  }
  return null;
}

function withAnthropicOAuthFetch(auth) {
  return async (input, init) => {
    const valid = await getValidAnthropicOauthState();
    if (!valid?.accessToken) {
      throw new Error("Anthropic OAuth is not connected. Reconnect Claude Pro/Max.");
    }

    const headers = new Headers(input instanceof Request ? input.headers : undefined);
    if (init?.headers) {
      new Headers(init.headers).forEach((value, key) => headers.set(key, value));
    }

    headers.set("authorization", `Bearer ${valid.accessToken}`);
    headers.set("anthropic-beta", mergeAnthropicBetaHeaders(headers.get("anthropic-beta")));
    headers.set("user-agent", "claude-cli/2.1.2 (external, cli)");
    headers.delete("x-api-key");

    const url = requestUrlFromInput(input);
    let requestInput = input;
    if (url && url.pathname === "/v1/messages" && !url.searchParams.has("beta")) {
      url.searchParams.set("beta", "true");
      requestInput = input instanceof Request ? new Request(url.toString(), input) : url.toString();
    }

    return fetch(requestInput, {
      ...init,
      headers,
    });
  };
}

function modelFor(modelName) {
  const resolved = modelName || process.env.AUTOPILOT_AGENT_MODEL || "claude-haiku-4-5";
  return { provider: "anthropic", model: resolved };
}

function anthropicSdkWithApiKey(apiKey) {
  return createAnthropic({ apiKey });
}

async function runAgent({ payload, res }) {
  const modelTarget = modelFor(payload.model);
  const { tools, metadata, mcpWarnings } = await getAgentToolContext();

  const apiKey = await activeAnthropicApiKey();
  if (apiKey) {
    const provider = anthropicSdkWithApiKey(apiKey);
    const model = provider(modelTarget.model);
    return runWithModel({ model, payload, tools, metadata, mcpWarnings, res, modelName: modelTarget.model });
  }

  const oauth = await getValidAnthropicOauthState();
  if (!oauth?.accessToken) {
    throw new Error("No Anthropic auth configured. Connect Claude Pro/Max or set AUTOPILOT_ANTHROPIC_API_KEY.");
  }

  const provider = createAnthropic({
    apiKey: "oauth-local",
    fetch: withAnthropicOAuthFetch(oauth),
  });
  const model = provider(modelTarget.model);
  return runWithModel({ model, payload, tools, metadata, mcpWarnings, res, modelName: modelTarget.model });
}

function summarizeForTrace(value, maxLength = 220) {
  if (value == null) return null;
  const source = typeof value === "string" ? value : JSON.stringify(value);
  if (!source) return null;
  return source.length > maxLength ? `${source.slice(0, maxLength)}...` : source;
}

function oneLine(value) {
  return String(value || "")
    .replace(/\s+/g, " ")
    .trim();
}

async function runWithModel({ model, payload, tools, metadata, mcpWarnings, res, modelName }) {
  const requestId = randomUUID();
  const startedAt = Date.now();

  res.writeHead(200, {
    "content-type": "text/event-stream",
    "cache-control": "no-cache",
    connection: "keep-alive",
  });
  const encoder = (event) => `data: ${JSON.stringify(event)}\n\n`;
  res.write(
    encoder({
      type: "run.started",
      requestId,
      model: modelName,
      toolMetadata: metadata,
    })
  );
  res.write(
    encoder({
      type: "trace.note",
      requestId,
      label: "Examining request",
      detail: oneLine(payload.userMessage || "").slice(0, 200),
    })
  );
  res.write(
    encoder({
      type: "trace.note",
      requestId,
      label: "Initializing tool context",
      detail: `${Object.keys(tools).length} tools available`,
    })
  );
  if (mcpWarnings.length > 0) {
    res.write(
      encoder({
        type: "trace.note",
        requestId,
        label: "MCP tool loading issue",
        detail: mcpWarnings.join("; "),
      })
    );
  }
  const heartbeat = setInterval(() => {
    res.write(encoder({ type: "run.heartbeat", requestId, at: new Date().toISOString() }));
  }, 2000);

  try {
    const result = streamText({
      model,
      system: buildSystemPrompt(metadata, mcpWarnings),
      messages: buildMessages(payload.history, payload.userMessage),
      tools,
      maxSteps: 8,
    });

    let reasoningBuffer = "";
    let lastReasoningEmitAt = 0;
    let stepIndex = 0;
    let stepToolCalls = 0;
    let stepToolResults = 0;

    const flushReasoning = () => {
      const summary = summarizeForTrace(oneLine(reasoningBuffer));
      if (summary) {
        res.write(
          encoder({
            type: "trace.note",
            requestId,
            label: "Thinking",
            detail: summary,
          })
        );
      }
      reasoningBuffer = "";
      lastReasoningEmitAt = Date.now();
    };

    for await (const part of result.fullStream) {
      if (!part || typeof part !== "object") continue;
      const partType = String(part.type ?? "unknown");

      if (partType === "text-delta") {
        const textDelta = typeof part.textDelta === "string" ? part.textDelta : "";
        if (textDelta) {
          res.write(encoder({ type: "message.delta", value: textDelta }));
        }
        continue;
      }

      if (partType === "reasoning-start") {
        res.write(
          encoder({
            type: "trace.note",
            requestId,
            label: "Reasoning started",
          })
        );
        continue;
      }

      if (partType === "reasoning-delta") {
        const delta = typeof part.textDelta === "string" ? part.textDelta : typeof part.text === "string" ? part.text : "";
        if (!delta) continue;
        reasoningBuffer += delta;
        const now = Date.now();
        const readyByTime = now - lastReasoningEmitAt >= 2500;
        const readyByBoundary = /[\n.!?]$/.test(reasoningBuffer);
        if (readyByTime || readyByBoundary) {
          flushReasoning();
        }
        continue;
      }

      if (partType === "reasoning-end") {
        flushReasoning();
        continue;
      }

      if (partType === "start-step") {
        stepIndex += 1;
        stepToolCalls = 0;
        stepToolResults = 0;
        res.write(
          encoder({
            type: "trace.note",
            requestId,
            label: `Step ${stepIndex} started`,
          })
        );
        continue;
      }

      if (partType === "tool-input-start") {
        const toolName = typeof part.toolName === "string" ? part.toolName : "unknown";
        res.write(
          encoder({
            type: "trace.note",
            requestId,
            label: `Preparing ${toolName} input`,
          })
        );
        continue;
      }

      if (partType === "tool-call") {
        stepToolCalls += 1;
        res.write(
          encoder({
            type: "tool.call.started",
            requestId,
            call: {
              toolCallId: part.toolCallId,
              toolName: part.toolName,
              input: part.input,
            },
          })
        );
        continue;
      }

      if (partType === "tool-result") {
        if (part.preliminary) {
          continue;
        }
        stepToolResults += 1;
        res.write(
          encoder({
            type: "tool.call.completed",
            requestId,
            output: {
              toolCallId: part.toolCallId,
              toolName: part.toolName,
              result: part.output,
            },
          })
        );
        continue;
      }

      if (partType === "tool-error") {
        const toolName = typeof part.toolName === "string" ? part.toolName : "unknown";
        const message =
          typeof part.errorText === "string"
            ? part.errorText
            : typeof part.error === "string"
              ? part.error
              : "Tool execution failed";
        res.write(
          encoder({
            type: "tool.call.failed",
            requestId,
            toolName,
            message,
          })
        );
        continue;
      }

      if (partType === "finish-step") {
        const finishReason = typeof part.finishReason === "string" ? part.finishReason : "unknown";
        const textSummary = summarizeForTrace(oneLine(typeof part.text === "string" ? part.text : ""));
        res.write(
          encoder({
            type: "step.finished",
            requestId,
            finishReason,
            usage: part.usage,
            hasText: Boolean(part.text),
            textSummary,
            toolCalls: stepToolCalls,
            toolResults: stepToolResults,
          })
        );
        continue;
      }
    }

    flushReasoning();
    await result.text;
    res.write(
      encoder({
        type: "run.completed",
        requestId,
        durationMs: Date.now() - startedAt,
      })
    );
  } catch (error) {
    res.write(
      encoder({
        type: "run.error",
        requestId,
        durationMs: Date.now() - startedAt,
        message: error instanceof Error ? error.message : String(error),
      })
    );
  } finally {
    clearInterval(heartbeat);
    res.end();
  }
  return null;
}

function buildSystemPrompt(metadata, mcpWarnings) {
  const lines = [
    "You are the Autopilot operations agent.",
    "When user asks about schedule, tasks, or planning day: sync relevant providers first (google, linear).",
    "Prefer tools over guesses. If data is missing, say what to sync/connect.",
    "Prefer read tools first.",
    "If a write/high-impact operation is needed, request approval and do not auto-retry on denial.",
    "Return concise output.",
    "Format for readability:",
    "- Use short paragraphs separated by a blank line.",
    "- Put each major action/result on its own line (no run-on paragraphs).",
    "- If listing steps or options, use numbered lists.",
    "- Keep final answer scannable in chat UI.",
  ];

  if (metadata && typeof metadata === "object") {
    const entries = Object.values(metadata);
    if (entries.length > 0) {
      const nativeTools = entries.filter((m) => m.source !== "linear_mcp");
      const mcpTools = entries.filter((m) => m.source === "linear_mcp");

      lines.push("");
      lines.push("## Available tools");

      if (nativeTools.length > 0) {
        lines.push("");
        lines.push("### Native tools");
        for (const t of nativeTools) {
          lines.push(`- ${t.toolName}: ${t.description}${t.needsApproval ? " [requires approval]" : ""}`);
        }
      }

      if (mcpTools.length > 0) {
        lines.push("");
        lines.push(`### Linear MCP tools (${mcpTools.length} tools via Linear's Model Context Protocol)`);
        lines.push("These tools connect directly to the user's Linear workspace. Use them for issues, projects, teams, documents, cycles, milestones, initiatives, and more.");
        for (const t of mcpTools) {
          lines.push(`- ${t.toolName}: ${t.description}${t.needsApproval ? " [requires approval]" : ""}`);
        }
      }
    }
  }

  if (Array.isArray(mcpWarnings) && mcpWarnings.length > 0) {
    lines.push("");
    lines.push("## MCP Tool Loading Issues");
    lines.push("The following issues occurred while loading MCP tools. Inform the user about these issues when relevant:");
    for (const w of mcpWarnings) {
      lines.push(`- ${w}`);
    }
  }

  return lines.join("\n");
}

function buildMessages(history, userMessage) {
  const messages = [];

  if (Array.isArray(history)) {
    for (const msg of history) {
      const role = msg.role === "assistant" ? "assistant" : "user";
      const content = typeof msg.content === "string" ? msg.content.trim() : "";
      if (content) {
        messages.push({ role, content });
      }
    }
  }

  const lastIsCurrentUser =
    messages.length > 0 &&
    messages[messages.length - 1].role === "user" &&
    messages[messages.length - 1].content === (userMessage || "").trim();

  if (!lastIsCurrentUser && userMessage) {
    messages.push({ role: "user", content: userMessage });
  }

  return messages;
}

function getAnthropicAuthorizationUrl({ state, verifier, mode }) {
  const host = mode === "console" ? "console.anthropic.com" : "claude.ai";
  const url = new URL(`https://${host}/oauth/authorize`);
  url.searchParams.set("code", "true");
  url.searchParams.set("client_id", ANTHROPIC_CLIENT_ID);
  url.searchParams.set("response_type", "code");
  url.searchParams.set("redirect_uri", ANTHROPIC_REDIRECT_URI);
  url.searchParams.set("scope", "org:create_api_key user:profile user:inference");
  url.searchParams.set("code_challenge", codeChallengeFor(verifier));
  url.searchParams.set("code_challenge_method", "S256");
  url.searchParams.set("state", state);
  return url.toString();
}

async function anthropicExchangeCode({ code, verifier }) {
  const [authCode, callbackState] = String(code).split("#");
  const response = await fetch("https://console.anthropic.com/v1/oauth/token", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      code: authCode,
      state: callbackState,
      grant_type: "authorization_code",
      client_id: ANTHROPIC_CLIENT_ID,
      redirect_uri: ANTHROPIC_REDIRECT_URI,
      code_verifier: verifier,
    }),
  });
  if (!response.ok) {
    throw new Error(`Anthropic token exchange failed with status ${response.status}`);
  }
  return await response.json();
}

async function anthropicCreateApiKey(accessToken) {
  const response = await fetch("https://api.anthropic.com/api/oauth/claude_cli/create_api_key", {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: `Bearer ${accessToken}`,
    },
  });

  if (!response.ok) {
    throw new Error(`Anthropic API key creation failed with status ${response.status}`);
  }
  return await response.json();
}

async function handleAnthropicStart(payload) {
  const state = randomUUID();
  const verifier = generateCodeVerifier();
  const mode = payload.mode === "console" ? "console" : "max";
  const expiresAt = Date.now() + 10 * 60 * 1000;
  pendingAnthropicAuth.set(state, { verifier, expiresAt, mode });
  return {
    state,
    authorizationUrl: getAnthropicAuthorizationUrl({ state, verifier, mode }),
    instructions: "Complete login in browser, then paste the full authorization code here.",
  };
}

async function handleAnthropicComplete(payload) {
  const stateEntry = pendingAnthropicAuth.get(payload.state);
  if (!stateEntry || stateEntry.expiresAt < Date.now()) {
    pendingAnthropicAuth.delete(payload.state);
    throw new Error("Anthropic auth session expired. Start authentication again.");
  }

  const tokenResponse = await anthropicExchangeCode({
    code: payload.code,
    verifier: stateEntry.verifier,
  });
  pendingAnthropicAuth.delete(payload.state);

  if (stateEntry.mode === "max") {
    await setAnthropicState({
      type: "oauth",
      source: "claude_pro_max_oauth",
      accessToken: tokenResponse.access_token,
      refreshToken: tokenResponse.refresh_token,
      expiresAt: Date.now() + Number(tokenResponse.expires_in || 0) * 1000,
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    });
    return {
      connected: true,
      source: "local_oauth",
    };
  }

  const apiKeyResponse = await anthropicCreateApiKey(tokenResponse.access_token);
  if (!apiKeyResponse.raw_key) {
    throw new Error("Anthropic API key response did not include raw_key.");
  }
  await setAnthropicState({
    type: "api",
    source: "anthropic_console_api_key",
    apiKey: apiKeyResponse.raw_key,
    createdAt: new Date().toISOString(),
  });

  return {
    connected: true,
    source: "local_file",
  };
}

async function handleAnthropicStatus() {
  const fromEnv = resolvedAnthropicApiKey();
  if (fromEnv) {
    return { connected: true, source: "env" };
  }
  const state = await getAnthropicState();
  if (state?.type === "api" && state?.apiKey) {
    return { connected: true, source: state.source || "local_api_key" };
  }
  if (state?.type === "oauth" && state?.refreshToken) {
    return { connected: true, source: state.source || "local_oauth" };
  }
  return { connected: false, source: "none" };
}

async function handleAnthropicDisconnect() {
  await clearAnthropicAuth();
  return { connected: false, source: "none" };
}

const server = createServer(async (req, res) => {
  try {
    if (!isAllowedLocalRequest(req)) {
      sendJson(res, 403, { error: "forbidden", errorDescription: "Requests must originate from localhost" });
      return;
    }

    if (req.method === "GET" && req.url === "/v1/health") {
      sendJson(res, 200, { ok: true });
      return;
    }

    if (req.method !== "POST") {
      sendJson(res, 405, { error: "method_not_allowed" });
      return;
    }

    const payload = await readJson(req);

    if (req.url === "/v1/agent/stream") {
      await runAgent({ payload, res });
      return;
    }

    if (req.url === "/v1/auth/anthropic/start") {
      sendJson(res, 200, await handleAnthropicStart(payload));
      return;
    }

    if (req.url === "/v1/auth/anthropic/complete") {
      sendJson(res, 200, await handleAnthropicComplete(payload));
      return;
    }

    if (req.url === "/v1/auth/anthropic/status") {
      sendJson(res, 200, await handleAnthropicStatus());
      return;
    }

    if (req.url === "/v1/auth/anthropic/disconnect") {
      sendJson(res, 200, await handleAnthropicDisconnect());
      return;
    }

    sendJson(res, 404, { error: "not_found" });
  } catch (error) {
    console.error("agent-backend error", error);
    sendJson(res, 500, {
      error: "agent_backend_error",
      errorDescription: error instanceof Error ? error.message : String(error),
    });
  }
});

process.on("SIGINT", async () => {
  try {
    await closeLinearMcpRuntime();
    if (AUTH_FILE_PATH.endsWith(".tmp")) {
      await rm(AUTH_FILE_PATH, { force: true });
    }
  } finally {
    process.exit(0);
  }
});

process.on("SIGTERM", async () => {
  await closeLinearMcpRuntime();
  process.exit(0);
});

server.listen(PORT, HOST, () => {
  console.log(`agent-backend listening on http://${HOST}:${PORT}`);
});
