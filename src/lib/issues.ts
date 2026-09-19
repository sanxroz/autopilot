import type { Issue, IssueBinding, IssueConnection } from "../types/issues";
import { NATIVE_ISSUE_BINDING } from "../types/issues";

export function resolveIssueBinding(
  bindings: Readonly<Record<string, IssueBinding>>,
  repositoryPath: string | null,
): IssueBinding {
  if (!repositoryPath) return NATIVE_ISSUE_BINDING;
  return bindings[repositoryPath] ?? NATIVE_ISSUE_BINDING;
}

export function createNativeIssue(
  repositoryPath: string,
  sequence: number,
  title: string,
  description: string,
  now = new Date(),
): Issue {
  const timestamp = now.toISOString();
  return {
    id: crypto.randomUUID(),
    identifier: `LOCAL-${sequence}`,
    title: title.trim(),
    description,
    url: null,
    state: { id: "native-todo", name: "Todo", category: "unstarted", color: null },
    priority: null,
    priorityLabel: null,
    assignee: null,
    team: { id: repositoryPath, name: "Autopilot" },
    project: null,
    createdAt: timestamp,
    updatedAt: timestamp,
  };
}

export function replaceIssueConnection(
  connections: readonly IssueConnection[],
  bindings: Readonly<Record<string, IssueBinding>>,
  incoming: IssueConnection,
): {
  connections: IssueConnection[];
  bindings: Record<string, IssueBinding>;
  replacedIds: string[];
} {
  const replacedIds = connections
    .filter((connection) => connection.workspaceId === incoming.workspaceId)
    .map((connection) => connection.id);
  const replaced = new Set(replacedIds);
  return {
    connections: [
      ...connections.filter((connection) => connection.workspaceId !== incoming.workspaceId),
      incoming,
    ],
    bindings: Object.fromEntries(
      Object.entries(bindings).map(([repositoryPath, binding]) => [
        repositoryPath,
        binding.connectionId && replaced.has(binding.connectionId)
          ? { ...binding, connectionId: incoming.id }
          : binding,
      ]),
    ),
    replacedIds: replacedIds.filter((id) => id !== incoming.id),
  };
}
