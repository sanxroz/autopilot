export type IssueProviderKind = "native" | "linear";

export const LINEAR_OAUTH_CLIENT_ID = "4b646209b6138bfe52d0357349886f64";

export interface IssueConnection {
  id: string;
  workspaceId: string;
  workspaceName: string;
  viewerId: string;
  viewerName: string;
}

export interface IssueBinding {
  provider: IssueProviderKind;
  connectionId: string | null;
  linearTeamIds: string[];
  linearProjectIds: string[];
}

export const NATIVE_ISSUE_BINDING: IssueBinding = {
  provider: "native",
  connectionId: null,
  linearTeamIds: [],
  linearProjectIds: [],
};

export interface IssueOption {
  id: string;
  name: string;
  key: string | null;
}

export interface LinearConnectionOptions {
  teams: IssueOption[];
  projects: IssueOption[];
  states: Array<{ id: string; name: string; category: IssueState["category"]; teamId: string }>;
}

export interface IssueState {
  id: string;
  name: string;
  category: "triage" | "backlog" | "unstarted" | "started" | "completed" | "canceled" | "cancelled";
  color: string | null;
}

export interface Issue {
  id: string;
  identifier: string;
  title: string;
  description: string;
  url: string | null;
  state: IssueState;
  priority: number | null;
  priorityLabel: string | null;
  assignee: { id: string; name: string } | null;
  team: { id: string; name: string } | null;
  project: { id: string; name: string } | null;
  createdAt: string;
  updatedAt: string;
}

export interface IssuePage {
  issues: Issue[];
  endCursor: string | null;
  hasNextPage: boolean;
}

export interface WorktreeIssueLink {
  provider: IssueProviderKind;
  connectionId: string | null;
  issueId: string;
  identifier: string;
}

export type NativeIssueInput = Pick<Issue, "title" | "description">;
