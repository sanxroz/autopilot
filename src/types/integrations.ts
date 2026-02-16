export type AppMode = "coding" | "operations" | "agent";

export type ProviderKey = "google" | "slack" | "linear" | "github_ops";

export type ConnectionStatus = "disconnected" | "authorizing" | "connected" | "error";

export type SyncStatus = "idle" | "syncing" | "error";

export type WorkItemCategory =
  | "inbox"
  | "calendar"
  | "mail"
  | "tasks"
  | "comms"
  | "meetings";

export type WorkItemUrgency = "low" | "medium" | "high" | "critical";

export interface ConnectionState {
  provider: ProviderKey;
  status: ConnectionStatus;
  connectedAccountId: string | null;
  scopes: string[];
  expiresAt: string | null;
  lastError: string | null;
}

export interface OAuthStartResult {
  provider: ProviderKey;
  authorizationUrl: string;
  state: string;
  callbackScheme: string;
}

export interface WorkItemAction {
  id: string;
  label: string;
  action: string;
  provider: ProviderKey;
  payload?: Record<string, unknown>;
}

export interface WorkItem {
  id: string;
  provider: ProviderKey;
  providerObjectId: string;
  sourceFingerprint: string;
  category: WorkItemCategory;
  title: string;
  summary: string | null;
  urgency: WorkItemUrgency;
  startAt: string | null;
  dueAt: string | null;
  actionUrl: string | null;
  actions: WorkItemAction[];
}

export interface MeetingCaptureJob {
  jobId: string;
  eventId: string;
  strategy: "native" | "bot" | "hybrid";
  status: "scheduled" | "running" | "completed" | "failed";
  scheduledAt: string;
}

export interface ProviderSyncState {
  provider: ProviderKey;
  status: SyncStatus;
  cursor: string | null;
  lastSyncedAt: string | null;
  lastError: string | null;
}

export interface ProviderSyncResult {
  provider: ProviderKey;
  cursor: string | null;
  syncedAt: string;
  itemsUpserted: number;
}

export interface OpsListFilters {
  providers?: ProviderKey[];
  categories?: WorkItemCategory[];
  urgency?: WorkItemUrgency;
  search?: string;
  limit?: number;
}

export type AgentSessionStatus = "active" | "archived";
export type AgentMessageRole = "user" | "assistant";
export type ToolTrustLevel = "read" | "write" | "high_impact";
export type ToolCallStatus =
  | "started"
  | "awaiting_approval"
  | "approved"
  | "denied"
  | "completed"
  | "failed";

export interface AgentSession {
  sessionId: string;
  title: string;
  status: AgentSessionStatus;
  createdAt: string;
  updatedAt: string;
  pinned: boolean;
}

export interface AgentMessage {
  messageId: string;
  sessionId: string;
  role: AgentMessageRole;
  content: string;
  createdAt: string;
}

export interface AgentToolCall {
  toolCallId: string;
  sessionId: string;
  messageId: string | null;
  toolName: string;
  inputJson: string;
  resultJson: string | null;
  status: ToolCallStatus;
  startedAt: string;
  endedAt: string | null;
}

export interface AgentApproval {
  approvalId: string;
  toolCallId: string;
  requiredLevel: ToolTrustLevel;
  decision: "approved" | "denied";
  reason: string | null;
  decidedAt: string;
}
