import { describe, expect, test } from "bun:test";
import { createNativeIssue, replaceIssueConnection, resolveIssueBinding } from "../src/lib/issues";
import { NATIVE_ISSUE_BINDING } from "../src/types/issues";

describe("issue bindings", () => {
  test("uses native tracking when a repository has no binding", () => {
    expect(resolveIssueBinding({}, "/repo")).toEqual(NATIVE_ISSUE_BINDING);
  });

  test("keeps Linear configuration isolated by repository", () => {
    const linear = {
      provider: "linear" as const,
      connectionId: "client-workspace",
      linearTeamIds: ["team"],
      linearProjectIds: ["project"],
    };
    expect(resolveIssueBinding({ "/client": linear }, "/client")).toEqual(linear);
    expect(resolveIssueBinding({ "/client": linear }, "/personal")).toEqual(NATIVE_ISSUE_BINDING);
  });

  test("replaces a duplicate Linear workspace and preserves repository bindings", () => {
    const oldConnection = {
      id: "old", workspaceId: "workspace", workspaceName: "Acme", viewerId: "user", viewerName: "Santiago",
    };
    const newConnection = { ...oldConnection, id: "new" };
    const binding = {
      provider: "linear" as const,
      connectionId: "old",
      linearTeamIds: ["team"],
      linearProjectIds: ["project"],
    };

    const result = replaceIssueConnection([oldConnection], { "/repo": binding }, newConnection);

    expect(result.connections).toEqual([newConnection]);
    expect(result.bindings["/repo"]).toEqual({ ...binding, connectionId: "new" });
    expect(result.replacedIds).toEqual(["old"]);
  });
});

describe("native issues", () => {
  test("creates a normalized issue scoped to its repository", () => {
    const issue = createNativeIssue(
      "/repo",
      4,
      "  Fix settings  ",
      "Details",
      new Date("2026-09-15T12:00:00Z"),
    );
    expect(issue.identifier).toBe("LOCAL-4");
    expect(issue.title).toBe("Fix settings");
    expect(issue.team?.id).toBe("/repo");
    expect(issue.state.category).toBe("unstarted");
  });
});
