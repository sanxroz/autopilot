import { experimental_createMCPClient as createMCPClient } from "ai";

const bridgeBaseUrl = process.env.AUTOPILOT_AGENT_BRIDGE_URL ?? "http://127.0.0.1:8790";
const linearSseUrl = process.env.AUTOPILOT_LINEAR_MCP_SSE_URL ?? "https://mcp.linear.app/sse";
const linearEnabled = process.env.AUTOPILOT_LINEAR_MCP_ENABLED !== "false";
const toolPrefix = process.env.AUTOPILOT_LINEAR_MCP_TOOL_PREFIX ?? "linear_mcp_";
const allowWrites = process.env.AUTOPILOT_LINEAR_MCP_ALLOW_WRITE !== "false";
const cacheTtlMs = Number.parseInt(process.env.AUTOPILOT_LINEAR_MCP_CACHE_TTL_MS ?? "60000", 10);

const writePattern = /(create|update|delete|archive|remove|close|reopen|assign|comment|edit|set|mark|move|convert|link|unlink|merge)/i;

const state = {
  token: null,
  client: null,
  loadedAt: 0,
  tools: {},
  metadata: {},
  warnings: [],
};

function inferTrustLevel(toolName) {
  return writePattern.test(toolName) ? "write" : "read";
}

function normalizeTools(tools) {
  const mapped = {};
  const metadata = {};
  for (const [rawName, tool] of Object.entries(tools)) {
    const trustLevel = inferTrustLevel(rawName);
    if (!allowWrites && trustLevel !== "read") {
      continue;
    }
    const name = `${toolPrefix}${rawName}`;
    mapped[name] = tool;
    metadata[name] = {
      toolName: name,
      description: typeof tool?.description === "string" ? tool.description : `MCP tool: ${rawName}`,
      trustLevel,
      needsApproval: trustLevel !== "read",
      source: "linear_mcp",
      originalToolName: rawName,
    };
  }
  return { mapped, metadata };
}

async function fetchLinearBearerToken() {
  const direct = process.env.AUTOPILOT_LINEAR_MCP_BEARER_TOKEN;
  if (typeof direct === "string" && direct.trim()) {
    return direct.trim();
  }

  const response = await fetch(`${bridgeBaseUrl}/provider/token`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ provider: "linear" }),
  });

  if (!response.ok) {
    const body = await response.text().catch(() => "<failed to read response body>");
    throw new Error(`Linear token bridge failed with status ${response.status}: ${body}`);
  }

  const payload = await response.json();
  const token = payload?.accessToken;
  if (typeof token !== "string" || token.trim().length === 0) {
    throw new Error("Linear token bridge returned no access token");
  }
  return token.trim();
}

async function buildClient(token) {
  return createMCPClient({
    name: "autopilot-linear-mcp",
    transport: {
      type: "sse",
      url: linearSseUrl,
      headers: { Authorization: `Bearer ${token}` },
    },
  });
}

export async function getLinearMcpRuntime() {
  if (!linearEnabled) {
    return { tools: {}, metadata: {}, warnings: ["Linear MCP is disabled (AUTOPILOT_LINEAR_MCP_ENABLED=false)"] };
  }

  const warnings = [];

  let token;
  try {
    token = await fetchLinearBearerToken();
  } catch (err) {
    const msg = `Linear MCP token fetch failed: ${err?.message ?? err}. Ensure Linear is connected in Operations > Connection Center.`;
    console.warn(`[mcp-linear] ${msg}`);
    return { tools: {}, metadata: {}, warnings: [msg] };
  }

  const now = Date.now();
  if (
    state.client &&
    state.token === token &&
    now - state.loadedAt < Math.max(1_000, cacheTtlMs) &&
    Object.keys(state.tools).length
  ) {
    return { tools: state.tools, metadata: state.metadata, warnings: state.warnings };
  }

  if (state.client && state.token !== token) {
    await state.client.close().catch(() => undefined);
    state.client = null;
  }

  let client;
  try {
    client = await buildClient(token);
  } catch (err) {
    const msg = `Linear MCP client connection failed (SSE): ${err?.message ?? err}`;
    console.warn(`[mcp-linear] ${msg}`);
    return { tools: {}, metadata: {}, warnings: [msg] };
  }

  let discovered;
  try {
    discovered = await client.tools();
  } catch (err) {
    const msg = `Linear MCP tool discovery failed: ${err?.message ?? err}`;
    console.warn(`[mcp-linear] ${msg}`);
    await client.close().catch(() => undefined);
    return { tools: {}, metadata: {}, warnings: [msg] };
  }

  const { mapped, metadata } = normalizeTools(discovered);

  if (Object.keys(mapped).length === 0 && Object.keys(discovered).length > 0) {
    const msg = `Discovered ${Object.keys(discovered).length} MCP tools but all were filtered (allowWrites=${allowWrites}). Set AUTOPILOT_LINEAR_MCP_ALLOW_WRITE=true to include write tools.`;
    console.warn(`[mcp-linear] ${msg}`);
    warnings.push(msg);
  }

  console.log(`[mcp-linear] Loaded ${Object.keys(mapped).length} tools via SSE transport from Linear MCP`);

  state.token = token;
  state.client = client;
  state.tools = mapped;
  state.metadata = metadata;
  state.loadedAt = now;
  state.warnings = warnings;

  return { tools: mapped, metadata, warnings };
}

export async function closeLinearMcpRuntime() {
  if (!state.client) {
    return;
  }
  await state.client.close().catch(() => undefined);
  state.client = null;
  state.tools = {};
  state.metadata = {};
  state.token = null;
  state.loadedAt = 0;
  state.warnings = [];
}
