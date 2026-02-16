import { tool } from "ai";
import { z } from "zod";
import { TRUST_LEVELS, needsApproval } from "./policy.mjs";
import { getLinearMcpRuntime } from "./mcp-linear.mjs";

const bridgeBaseUrl = process.env.AUTOPILOT_AGENT_BRIDGE_URL ?? "http://127.0.0.1:8790";

async function postBridge(path, payload) {
  const response = await fetch(`${bridgeBaseUrl}${path}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(payload ?? {}),
  });

  if (!response.ok) {
    const body = await response.text().catch(() => "<failed to read response body>");
    throw new Error(`Bridge ${path} failed with status ${response.status}: ${body}`);
  }

  return await response.json();
}

const ProviderSchema = z.enum(["google", "slack", "linear", "github_ops"]);

export const toolRegistry = {
  sync_provider: {
    toolName: "sync_provider",
    description: "Sync a connected provider and refresh cached work items",
    trustLevel: TRUST_LEVELS.READ,
    inputSchema: z.object({
      provider: ProviderSchema,
      cursor: z.string().optional(),
    }),
    toSdkTool() {
      return tool({
        description: this.description,
        parameters: this.inputSchema,
        execute: async (input) => postBridge("/provider/sync", input),
      });
    },
  },
  list_work_items: {
    toolName: "list_work_items",
    description: "List work items from local operations cache",
    trustLevel: TRUST_LEVELS.READ,
    inputSchema: z.object({
      filters: z
        .object({
          providers: z.array(ProviderSchema).optional(),
          categories: z
            .array(z.enum(["inbox", "calendar", "mail", "tasks", "comms", "meetings"]))
            .optional(),
          urgency: z.enum(["low", "medium", "high", "critical"]).optional(),
          search: z.string().optional(),
          limit: z.number().int().min(1).max(200).optional(),
        })
        .optional(),
    }),
    toSdkTool() {
      return tool({
        description: this.description,
        parameters: this.inputSchema,
        execute: async (input) => postBridge("/work-items/list", input),
      });
    },
  },
  get_next_meeting: {
    toolName: "get_next_meeting",
    description: "Get next upcoming meeting from Google calendar cache",
    trustLevel: TRUST_LEVELS.READ,
    inputSchema: z.object({
      withinHours: z.number().int().min(1).max(168).default(48),
    }),
    toSdkTool() {
      return tool({
        description: this.description,
        parameters: this.inputSchema,
        execute: async (input) => postBridge("/work-items/next-meeting", {
          withinHours: input.withinHours,
        }),
      });
    },
  },
  get_day_agenda: {
    toolName: "get_day_agenda",
    description: "Get agenda entries for a day from local cache",
    trustLevel: TRUST_LEVELS.READ,
    inputSchema: z.object({
      date: z.string().optional().describe("YYYY-MM-DD; defaults to today"),
      limit: z.number().int().min(1).max(300).default(200),
    }),
    toSdkTool() {
      return tool({
        description: this.description,
        parameters: this.inputSchema,
        execute: async (input) => postBridge("/agenda/day", input),
      });
    },
  },
  create_calendar_event: {
    toolName: "create_calendar_event",
    description: "Create a Google Calendar event",
    trustLevel: TRUST_LEVELS.WRITE,
    inputSchema: z.object({
      summary: z.string().min(1),
      startAt: z.string().min(1),
      endAt: z.string().min(1),
      description: z.string().optional(),
    }),
    toSdkTool() {
      return tool({
        description: this.description,
        parameters: this.inputSchema,
        execute: async (input) =>
          postBridge("/provider/action", {
            provider: "google",
            action: "create_calendar_event",
            payload: input,
          }),
      });
    },
  },
  create_linear_issue: {
    toolName: "create_linear_issue",
    description: "Create a new Linear issue",
    trustLevel: TRUST_LEVELS.WRITE,
    inputSchema: z.object({
      teamId: z.string().min(1),
      title: z.string().min(1),
      description: z.string().optional(),
    }),
    toSdkTool() {
      return tool({
        description: this.description,
        parameters: this.inputSchema,
        execute: async (input) =>
          postBridge("/provider/action", {
            provider: "linear",
            action: "create_issue",
            payload: input,
          }),
      });
    },
  },
  update_linear_issue_status: {
    toolName: "update_linear_issue_status",
    description: "Update status of a Linear issue",
    trustLevel: TRUST_LEVELS.WRITE,
    inputSchema: z.object({
      issueId: z.string().min(1),
      status: z.enum(["todo", "in_progress", "done"]),
    }),
    toSdkTool() {
      return tool({
        description: this.description,
        parameters: this.inputSchema,
        execute: async (input) =>
          postBridge("/provider/action", {
            provider: "linear",
            action: "update_issue_status",
            payload: input,
          }),
      });
    },
  },
};

function nativeSdkTools() {
  return Object.fromEntries(Object.entries(toolRegistry).map(([key, value]) => [key, value.toSdkTool()]));
}

function nativeToolMetadata() {
  return Object.fromEntries(
    Object.entries(toolRegistry).map(([key, value]) => [
      key,
      {
        toolName: value.toolName,
        description: value.description,
        trustLevel: value.trustLevel,
        needsApproval: needsApproval({ trustLevel: value.trustLevel }),
      },
    ])
  );
}

export async function getAgentToolContext() {
  const nativeTools = nativeSdkTools();
  const nativeMeta = nativeToolMetadata();

  const mcp = await getLinearMcpRuntime().catch((err) => {
    const msg = `Linear MCP runtime error: ${err?.message ?? err}`;
    console.warn(`[tool-registry] ${msg}`);
    return { tools: {}, metadata: {}, warnings: [msg] };
  });

  return {
    tools: { ...nativeTools, ...(mcp.tools ?? {}) },
    metadata: { ...nativeMeta, ...(mcp.metadata ?? {}) },
    mcpWarnings: mcp.warnings ?? [],
  };
}
