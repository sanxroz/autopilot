import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Bot, Pin, PinOff, Plus, Send, Trash2 } from "lucide-react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { useEffect, useMemo, useRef, useState } from "react";
import { useAppStore } from "../../store";
import type {
  AgentMessage,
  AgentSession,
  AgentToolCall,
  OpsListFilters,
  WorkItem,
} from "../../types/integrations";

type TraceEvent =
  | "message.delta"
  | "trace.note"
  | "tool.call.started"
  | "tool.call.awaiting_approval"
  | "tool.call.approved"
  | "tool.call.denied"
  | "tool.call.completed"
  | "tool.call.failed"
  | "run.completed";

interface AgentStreamEventEnvelope {
  sessionId: string;
  event: Record<string, unknown>;
}

interface AnthropicAuthStartResponse {
  state: string;
  authorizationUrl: string;
  instructions: string;
}

interface AnthropicAuthStatusResponse {
  connected: boolean;
  source: string;
}

function normalizeAssistantText(content: string): string {
  const normalized = content.replace(/\r\n/g, "\n").trim();
  if (!normalized) {
    return normalized;
  }
  if (normalized.includes("\n\n")) {
    return normalized;
  }
  const hasListLikeStructure = /^\s*(?:[-*]|\d+\.)\s+/m.test(normalized);
  if (hasListLikeStructure) {
    return normalized;
  }
  const sentenceCount = (normalized.match(/[.!?](?:\s|$)/g) ?? []).length;
  if (sentenceCount < 2 || normalized.length < 120) {
    return normalized;
  }
  return normalized.replace(/([.!?])\s+(?=[A-Z0-9])/g, "$1\n\n");
}

function renderMarkdown(text: string) {
  return (
    <ReactMarkdown
      remarkPlugins={[remarkGfm]}
      components={{
        p: ({ children }) => <p className="my-1.5 first:mt-0 last:mb-0 leading-relaxed">{children}</p>,
        ul: ({ children }) => <ul className="list-disc pl-5 my-1.5 space-y-0.5">{children}</ul>,
        ol: ({ children }) => <ol className="list-decimal pl-5 my-1.5 space-y-0.5">{children}</ol>,
        li: ({ children }) => <li>{children}</li>,
        code: ({ children }) => (
          <code className="rounded bg-active/70 px-1 py-0.5 text-[12px] text-primary">{children}</code>
        ),
        pre: ({ children }) => (
          <pre className="my-2 overflow-auto rounded-md border border-border bg-primary/60 p-2 text-[12px]">{children}</pre>
        ),
        blockquote: ({ children }) => (
          <blockquote className="border-l-2 border-border pl-3 my-2 text-secondary">{children}</blockquote>
        ),
        a: ({ href, children }) => (
          <a href={href} target="_blank" rel="noreferrer" className="text-accent-primary underline underline-offset-2">
            {children}
          </a>
        ),
      }}
    >
      {text}
    </ReactMarkdown>
  );
}

export function AgentHub() {
  const integrations = useAppStore((state) => state.integrations);
  const [sessions, setSessions] = useState<AgentSession[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null);
  const [messages, setMessages] = useState<AgentMessage[]>([]);
  const [prompt, setPrompt] = useState("");
  const [pending, setPending] = useState(false);
  const [streamingText, setStreamingText] = useState("");
  const threadScrollRef = useRef<HTMLDivElement | null>(null);
  const stickToBottomRef = useRef(true);
  const [selectedModel, setSelectedModel] = useState("claude-haiku-4-5");
  const [anthropicAuth, setAnthropicAuth] = useState<AnthropicAuthStatusResponse>({ connected: false, source: "none" });
  const [anthropicOauthState, setAnthropicOauthState] = useState<string | null>(null);
  const [anthropicCode, setAnthropicCode] = useState("");
  const [anthropicPending, setAnthropicPending] = useState(false);

  const connectedProviders = useMemo(
    () => Object.values(integrations).filter((it) => it.status === "connected").length,
    [integrations]
  );

  async function loadSessions(selectNewest = false) {
    const rows = await invoke<AgentSession[]>("agent_list_sessions");
    setSessions(rows);
    if (!rows.length) {
      const created = await invoke<AgentSession>("agent_create_session", { title: "New agent session" });
      setSessions([created]);
      setActiveSessionId(created.sessionId);
      return;
    }
    if (selectNewest || !activeSessionId || !rows.find((it) => it.sessionId === activeSessionId)) {
      setActiveSessionId(rows[0].sessionId);
    }
  }

  async function loadSessionData(sessionId: string) {
    const sessionMessages = await invoke<AgentMessage[]>("agent_get_messages", { sessionId });
    setMessages(sessionMessages);
  }

  useEffect(() => {
    void loadSessions(true);
    const timer = setTimeout(() => {
      void refreshAnthropicStatus();
    }, 400);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!activeSessionId) return;
    void loadSessionData(activeSessionId);
  }, [activeSessionId]);

  useEffect(() => {
    if (!threadScrollRef.current) return;
    threadScrollRef.current.scrollTop = threadScrollRef.current.scrollHeight;
    stickToBottomRef.current = true;
  }, [activeSessionId]);

  useEffect(() => {
    if (!threadScrollRef.current || !stickToBottomRef.current) return;
    threadScrollRef.current.scrollTop = threadScrollRef.current.scrollHeight;
  }, [messages, streamingText, pending]);

  async function togglePin(session: AgentSession) {
    await invoke("agent_set_session_pinned", {
      sessionId: session.sessionId,
      pinned: !session.pinned,
    });
    await loadSessions();
  }

  async function createConversation() {
    const created = await invoke<AgentSession>("agent_create_session", { title: "New conversation" });
    await loadSessions(true);
    setActiveSessionId(created.sessionId);
  }

  async function deleteConversation(sessionId: string) {
    await invoke("agent_delete_session", { sessionId });
    if (activeSessionId === sessionId) {
      setActiveSessionId(null);
    }
    await loadSessions(true);
  }

  async function runReadOnlyPlan(sessionId: string, inputText: string, userMessageId: string) {
    const normalizedInput = inputText.toLowerCase();
    const asksForMeeting = normalizedInput.includes("meeting");
    const requestedFilters: OpsListFilters = asksForMeeting
      ? { categories: ["calendar", "meetings"], limit: 200 }
      : { limit: 10 };

    const toolCall = await invoke<AgentToolCall>("agent_start_tool_call", {
      sessionId,
      messageId: userMessageId,
      toolName: "list_work_items",
      inputJson: JSON.stringify({ filters: requestedFilters }),
      status: "started",
    });

    await invoke("agent_append_audit_event", {
      requestId: toolCall.toolCallId,
      sessionId,
      eventType: "tool.call.started" as TraceEvent,
      payloadJson: JSON.stringify({ toolCallId: toolCall.toolCallId, toolName: toolCall.toolName }),
    });

    let items = await invoke<WorkItem[]>("ops_list_items", { filters: requestedFilters });
    const getNextMeeting = (rows: WorkItem[]) => {
      const now = Date.now();
      return rows
        .filter((item) => item.category === "calendar" || item.category === "meetings")
        .filter((item) => item.startAt)
        .map((item) => ({ item, atMs: Date.parse(item.startAt as string) }))
        .filter((entry) => Number.isFinite(entry.atMs) && entry.atMs >= now)
        .sort((a, b) => a.atMs - b.atMs)[0]?.item;
    };

    let nextMeeting = asksForMeeting ? getNextMeeting(items) : undefined;
    let attemptedCalendarSync = false;

    if (asksForMeeting && !nextMeeting && integrations.google?.status === "connected") {
      attemptedCalendarSync = true;
      try {
        await invoke("provider_sync", { provider: "google", cursor: null as string | null });
        items = await invoke<WorkItem[]>("ops_list_items", { filters: requestedFilters });
        nextMeeting = getNextMeeting(items);
      } catch {
      }
    }

    const resultJson = JSON.stringify({ count: items.length, items }, null, 2);

    await invoke("agent_finish_tool_call", {
      toolCallId: toolCall.toolCallId,
      status: "completed",
      resultJson,
    });

    await invoke("agent_append_audit_event", {
      requestId: toolCall.toolCallId,
      sessionId,
      eventType: "tool.call.completed" as TraceEvent,
      payloadJson: JSON.stringify({ toolCallId: toolCall.toolCallId, count: items.length }),
    });

    let summary: string;
    if (asksForMeeting) {
      if (nextMeeting?.startAt) {
        summary = [
          `You asked: ${inputText}`,
          `Your next meeting is: ${nextMeeting.title}`,
          `Start: ${nextMeeting.startAt}`,
        ].join("\n\n");
      } else {
        const googleConnected = integrations.google?.status === "connected";
        summary = [
          `You asked: ${inputText}`,
          "I could not find an upcoming meeting in your local cache.",
          attemptedCalendarSync
            ? "I attempted a Google calendar sync, but still found no upcoming meetings."
            : !googleConnected
              ? "Google Calendar is not connected. Connect it in Operations > Connection Center, then ask again."
            : "Try syncing your calendar connection, then ask again.",
        ].join("\n\n");
      }
    } else {
      summary = [
        `You asked: ${inputText}`,
        `I fetched ${items.length} work items with \`list_work_items\`.`,
        items.slice(0, 5).map((item, idx) => `${idx + 1}. ${item.title} (${item.category})`).join("\n"),
      ]
        .filter(Boolean)
        .join("\n\n");
    }

    await invoke<AgentMessage>("agent_add_message", {
      sessionId,
      role: "assistant",
      content: summary,
    });

    await invoke("agent_append_audit_event", {
      requestId: toolCall.toolCallId,
      sessionId,
      eventType: "run.completed" as TraceEvent,
      payloadJson: JSON.stringify({ sessionId }),
    });
  }

  async function sendPrompt() {
    if (!activeSessionId || !prompt.trim() || pending) return;
    if (!anthropicAuth.connected) {
      return;
    }
    const clean = prompt.trim();
    setPrompt("");
    setPending(true);
    setStreamingText("");
    const sessionId = activeSessionId;
    try {
      const userMessage = await invoke<AgentMessage>("agent_add_message", {
        sessionId,
        role: "user",
        content: clean,
      });

      await invoke("agent_append_audit_event", {
        requestId: userMessage.messageId,
        sessionId,
        eventType: "message.delta" as TraceEvent,
        payloadJson: JSON.stringify({ role: "user", content: clean }),
      });

      try {
        let accumulated = "";
        await new Promise<void>((resolve, reject) => {
          const streamTimeoutMs = 120000;
          const stallTimeoutMs = 45000;
          let settled = false;
          let lastEventAt = Date.now();
          let streamRequestStarted = false;
          let unlisten: (() => void) | null = null;
          const settleResolve = () => {
            if (settled) return;
            settled = true;
            window.clearTimeout(timeout);
            window.clearInterval(stallWatch);
            if (unlisten) {
              unlisten();
            }
            resolve();
          };
          const settleReject = (error: Error) => {
            if (settled) return;
            settled = true;
            window.clearTimeout(timeout);
            window.clearInterval(stallWatch);
            if (unlisten) {
              unlisten();
            }
            reject(error);
          };
          const timeout = window.setTimeout(() => {
            settleReject(new Error("Agent stream timed out before completion."));
          }, streamTimeoutMs);
          const stallWatch = window.setInterval(() => {
            if (settled) return;
            if (!streamRequestStarted) return;
            if (Date.now() - lastEventAt < stallTimeoutMs) return;
            settleReject(new Error("Agent stream stalled with no events."));
          }, 1000);

          listen<AgentStreamEventEnvelope>("agent-stream-event", async (evt) => {
            if (evt.payload.sessionId !== sessionId) return;
            lastEventAt = Date.now();
            const event = evt.payload.event;
            const eventType = String(event.type ?? "run.event");
            void invoke("agent_append_audit_event", {
              requestId: String(event.requestId ?? userMessage.messageId),
              sessionId,
              eventType,
              payloadJson: JSON.stringify(event),
            }).catch(() => {});

            if (eventType === "message.delta") {
              const value = typeof event.value === "string" ? event.value : "";
              accumulated += value;
              setStreamingText(accumulated);
              return;
            }

            if (eventType === "run.error") {
              const message =
                typeof event.message === "string" ? event.message : "Agent stream failed unexpectedly.";
              accumulated = `Agent stream failed: ${message}`;
              setStreamingText(accumulated);
              settleResolve();
              return;
            }

            if (eventType === "run.completed") {
              settleResolve();
              return;
            }
          })
            .then((dispose) => {
              unlisten = dispose;
              streamRequestStarted = true;
              return invoke<string>("agent_stream_run_live", {
                sessionId,
                userMessage: clean,
                model: selectedModel,
              });
            })
            .catch((err) => {
              const detail = err instanceof Error ? err : new Error(String(err));
              settleReject(detail);
            });
        });

        const normalizedAccumulated = normalizeAssistantText(accumulated);
        if (normalizedAccumulated.trim()) {
          await invoke<AgentMessage>("agent_add_message", {
            sessionId,
            role: "assistant",
            content: normalizedAccumulated,
          });
        }
        setStreamingText("");
      } catch (streamErr) {
        const detail = streamErr instanceof Error ? streamErr.message : String(streamErr);
        if (detail.includes("stalled with no events")) {
          await runReadOnlyPlan(sessionId, clean, userMessage.messageId);
        } else {
          await invoke<AgentMessage>("agent_add_message", {
            sessionId,
            role: "assistant",
            content: normalizeAssistantText(`Request failed: ${detail}`),
          });
        }
        setStreamingText("");
      }

      await loadSessionData(sessionId);
      await loadSessions();
    } finally {
      setPending(false);
    }
  }

  async function refreshAnthropicStatus() {
    try {
      const status = await invoke<AnthropicAuthStatusResponse>("anthropic_auth_status");
      setAnthropicAuth(status);
    } catch {
      setAnthropicAuth({ connected: false, source: "none" });
    }
  }

  async function startAnthropicOauth() {
    setAnthropicPending(true);
    try {
      const start = await invoke<AnthropicAuthStartResponse>("anthropic_auth_start", { mode: "max" });
      setAnthropicOauthState(start.state);
      setAnthropicCode("");
      await openUrl(start.authorizationUrl);
    } finally {
      setAnthropicPending(false);
    }
  }

  async function completeAnthropicOauth() {
    if (!anthropicOauthState || !anthropicCode.trim()) return;
    setAnthropicPending(true);
    try {
      const status = await invoke<AnthropicAuthStatusResponse>("anthropic_auth_complete", {
        state: anthropicOauthState,
        code: anthropicCode.trim(),
      });
      setAnthropicAuth(status);
      setAnthropicCode("");
      setAnthropicOauthState(null);
      setSelectedModel("claude-haiku-4-5");
    } finally {
      setAnthropicPending(false);
    }
  }

  async function disconnectAnthropic() {
    setAnthropicPending(true);
    try {
      const status = await invoke<AnthropicAuthStatusResponse>("anthropic_auth_disconnect");
      setAnthropicAuth(status);
      setAnthropicOauthState(null);
      setAnthropicCode("");
      setSelectedModel("claude-haiku-4-5");
    } finally {
      setAnthropicPending(false);
    }
  }

  return (
    <div className="h-full min-h-0 p-3 md:p-4">
      <div className="h-full min-h-0 grid grid-cols-1 lg:grid-cols-[280px_1fr] gap-3">
        <section className="rounded-md border border-border bg-tertiary/40 min-h-0 flex flex-col">
          <div className="px-3 py-2 border-b border-border flex items-center justify-between">
            <p className="text-xs text-secondary">Conversations</p>
            <div className="flex items-center gap-1">
              <button
                onClick={() => void createConversation()}
                className="inline-flex items-center gap-1 text-xs text-tertiary hover:text-primary"
              >
                <Plus className="w-3.5 h-3.5" /> New
              </button>
              <button
                onClick={() => void loadSessions(true)}
                className="text-xs text-tertiary hover:text-primary"
              >
                Refresh
              </button>
            </div>
          </div>
          <div className="overflow-auto min-h-0 p-2 space-y-1">
            {sessions.map((session) => (
              <button
                key={session.sessionId}
                onClick={() => setActiveSessionId(session.sessionId)}
                className={`w-full text-left rounded-md px-2 py-2 border ${
                  activeSessionId === session.sessionId
                    ? "border-accent-primary/60 bg-active"
                    : "border-transparent hover:border-border hover:bg-hover"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <p className="text-xs text-primary truncate">{session.title}</p>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        void deleteConversation(session.sessionId);
                      }}
                      className="text-tertiary hover:text-primary"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        void togglePin(session);
                      }}
                      className="text-tertiary hover:text-primary"
                    >
                      {session.pinned ? <Pin className="w-3.5 h-3.5" /> : <PinOff className="w-3.5 h-3.5" />}
                    </button>
                  </div>
                </div>
                <p className="text-[11px] text-tertiary mt-1">{new Date(session.updatedAt).toLocaleString()}</p>
              </button>
            ))}
          </div>
        </section>

        <section className="rounded-md border border-border bg-tertiary/30 min-h-0 flex flex-col">
          <div className="px-3 py-2 border-b border-border flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs text-secondary">
              <Bot className="w-3.5 h-3.5" />
              <span>Agent mode</span>
            </div>
            <div className="flex items-center gap-2">
              <select
                value={selectedModel}
                onChange={(e) => setSelectedModel(e.target.value)}
                className="text-[11px] rounded border border-border bg-primary px-1.5 py-1 text-primary"
              >
                <option value="claude-sonnet-4-5">Claude Sonnet 4.5</option>
                <option value="claude-opus-4-5">Claude Opus 4.5</option>
                <option value="claude-haiku-4-5">Claude Haiku 4.5</option>
              </select>
              <div className="text-xs text-tertiary">{connectedProviders} connected tools</div>
            </div>
          </div>

          <div className="px-3 py-2 border-b border-border flex items-center justify-between gap-3 text-xs">
            <div className="text-secondary">
              Claude auth: {anthropicAuth.connected ? `connected (${anthropicAuth.source})` : "not connected"}
            </div>
            <div className="flex items-center gap-1.5">
              {!anthropicAuth.connected ? (
                <button
                  onClick={() => void startAnthropicOauth()}
                  disabled={anthropicPending}
                  className="px-2 py-1 rounded border border-border bg-active text-primary disabled:opacity-50"
                >
                  Connect Claude Pro/Max
                </button>
              ) : (
                <button
                  onClick={() => void disconnectAnthropic()}
                  disabled={anthropicPending}
                  className="px-2 py-1 rounded border border-border bg-primary text-primary disabled:opacity-50"
                >
                  Disconnect Claude
                </button>
              )}
              <button
                onClick={() => void refreshAnthropicStatus()}
                className="px-2 py-1 rounded border border-border bg-primary text-primary"
              >
                Refresh
              </button>
            </div>
          </div>

          {anthropicOauthState && !anthropicAuth.connected && (
            <div className="px-3 py-2 border-b border-border flex items-center gap-2 text-xs">
              <input
                value={anthropicCode}
                onChange={(e) => setAnthropicCode(e.target.value)}
                placeholder="Paste authorization code"
                className="flex-1 rounded border border-border bg-primary px-2 py-1 text-primary"
              />
              <button
                onClick={() => void completeAnthropicOauth()}
                disabled={anthropicPending || !anthropicCode.trim()}
                className="px-2 py-1 rounded border border-border bg-active text-primary disabled:opacity-50"
              >
                Complete
              </button>
            </div>
          )}

          <div
            ref={threadScrollRef}
            onScroll={(event) => {
              const node = event.currentTarget;
              const distanceFromBottom = node.scrollHeight - node.scrollTop - node.clientHeight;
              stickToBottomRef.current = distanceFromBottom <= 80;
            }}
            className="flex-1 min-h-0 overflow-auto p-3 space-y-3"
          >
            {messages.map((msg) => (
              <div
                key={msg.messageId}
                className={`rounded-md border px-3 py-2 text-sm ${
                  msg.role === "user"
                    ? "border-border bg-active/60 text-primary"
                    : "border-border-subtle bg-primary/30 text-secondary"
                }`}
              >
                <div className="text-[11px] text-tertiary mb-1">{msg.role}</div>
                {renderMarkdown(msg.role === "assistant" ? normalizeAssistantText(msg.content) : msg.content)}
              </div>
            ))}
            {streamingText ? (
              <div className="rounded-md border border-border-subtle bg-primary/30 px-3 py-2 text-sm text-secondary">
                <div className="text-[11px] text-tertiary mb-1">assistant</div>
                {renderMarkdown(normalizeAssistantText(streamingText))}
              </div>
            ) : null}
          </div>

          <div className="p-3 border-t border-border flex items-center gap-2">
            <textarea
              value={prompt}
              onChange={(e) => setPrompt(e.target.value)}
              onKeyDown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                  e.preventDefault();
                  void sendPrompt();
                }
              }}
              placeholder="Ask the agent to sync providers, list work, or schedule capture..."
              className="flex-1 h-16 resize-none rounded-md border border-border bg-primary px-2 py-1.5 text-sm text-primary"
            />
            <button
              onClick={() => void sendPrompt()}
              disabled={pending || !prompt.trim()}
              className="inline-flex items-center gap-1 rounded-md px-3 py-2 text-xs bg-active text-primary border border-border disabled:opacity-50"
            >
              <Send className="w-3.5 h-3.5" /> Send
            </button>
          </div>
        </section>
      </div>
    </div>
  );
}
