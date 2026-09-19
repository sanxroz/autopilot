import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ArrowLeft, CheckCircle2, Circle, CircleDot, ExternalLink, ListTodo, Loader, Plus, RefreshCw, Settings2, X } from "lucide-react";
import ReactMarkdown from "react-markdown";
import { useAppStore } from "../../store";
import { resolveIssueBinding } from "../../lib/issues";
import type {
  Issue,
  IssueBinding,
  IssueConnection,
  IssuePage,
  LinearConnectionOptions,
} from "../../types/issues";
import { cn } from "../../utils/cn";

const NATIVE_STATES = [
  { id: "native-todo", name: "Todo", category: "unstarted" as const },
  { id: "native-started", name: "In progress", category: "started" as const },
  { id: "native-done", name: "Done", category: "completed" as const },
];
const EMPTY_ISSUES: Issue[] = [];

function formatRelativeTime(value: string): string {
  const seconds = Math.max(0, Math.round((Date.now() - new Date(value).getTime()) / 1000));
  if (seconds < 60) return "now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h`;
  return `${Math.floor(seconds / 86400)}d`;
}

function StatusIcon({ category, className }: { category: Issue["state"]["category"]; className?: string }) {
  if (category === "completed") return <CheckCircle2 className={cn("text-semantic-success", className)} />;
  if (category === "started") return <CircleDot className={cn("text-semantic-warning", className)} />;
  return <Circle className={cn("text-tertiary", className)} />;
}

export function IssuesTab({ repositoryPath, worktreePath }: { repositoryPath: string | null; worktreePath: string | null }) {
  const issueConnections = useAppStore((state) => state.issueConnections);
  const issueBindings = useAppStore((state) => state.issueBindingsByRepoPath);
  const nativeIssues = useAppStore((state) => repositoryPath ? state.nativeIssuesByRepoPath[repositoryPath] ?? EMPTY_ISSUES : EMPTY_ISSUES);
  const worktreeIssueLink = useAppStore((state) => worktreePath ? state.worktreeIssueLinks[worktreePath] ?? null : null);
  const setIssueBinding = useAppStore((state) => state.setIssueBinding);
  const createNativeIssue = useAppStore((state) => state.createNativeIssue);
  const updateNativeIssue = useAppStore((state) => state.updateNativeIssue);
  const setWorktreeIssueLink = useAppStore((state) => state.setWorktreeIssueLink);
  const binding = resolveIssueBinding(issueBindings, repositoryPath);
  const connection = issueConnections.find((candidate) => candidate.id === binding.connectionId) ?? null;

  const [linearIssues, setLinearIssues] = useState<Issue[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [options, setOptions] = useState<LinearConnectionOptions | null>(null);
  const [selectedIssueId, setSelectedIssueId] = useState<string | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [showCreate, setShowCreate] = useState(false);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestIdRef = useRef(0);
  const issues = (binding.provider === "linear" ? linearIssues : nativeIssues).filter(
    (issue) => !["completed", "canceled", "cancelled"].includes(issue.state.category),
  );
  const selectedIssue = issues.find((issue) => issue.id === selectedIssueId) ?? null;

  const refresh = useCallback(async () => {
    if (binding.provider !== "linear" || !binding.connectionId) return;
    const requestId = ++requestIdRef.current;
    setIsLoading(true);
    setError(null);
    try {
      const page = await invoke<IssuePage>("list_linear_issues", {
        connectionId: binding.connectionId,
        teamIds: binding.linearTeamIds,
        projectIds: binding.linearProjectIds,
        cursor: null,
      });
      if (requestId === requestIdRef.current) {
        setLinearIssues(page.issues);
        setNextCursor(page.hasNextPage ? page.endCursor : null);
      }
    } catch (loadError) {
      if (requestId === requestIdRef.current) setError(String(loadError));
    } finally {
      if (requestId === requestIdRef.current) setIsLoading(false);
    }
  }, [binding.connectionId, binding.linearProjectIds, binding.linearTeamIds, binding.provider]);

  useEffect(() => {
    setSelectedIssueId(null);
    setLinearIssues([]);
    setNextCursor(null);
    setOptions(null);
    if (binding.provider === "linear" && binding.connectionId) {
      void refresh();
      void invoke<LinearConnectionOptions>("get_linear_connection_options", {
        connectionId: binding.connectionId,
      }).then(setOptions).catch((loadError) => setError(String(loadError)));
    }
    return () => { requestIdRef.current += 1; };
  }, [binding.connectionId, binding.provider, refresh, repositoryPath]);

  useEffect(() => {
    const refreshOnFocus = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    window.addEventListener("focus", refreshOnFocus);
    return () => window.removeEventListener("focus", refreshOnFocus);
  }, [refresh]);

  const saveBinding = async (next: IssueBinding) => {
    if (!repositoryPath) return;
    await setIssueBinding(repositoryPath, next);
  };

  const loadMore = async () => {
    if (!binding.connectionId || !nextCursor || isLoading) return;
    setIsLoading(true);
    setError(null);
    try {
      const page = await invoke<IssuePage>("list_linear_issues", {
        connectionId: binding.connectionId,
        teamIds: binding.linearTeamIds,
        projectIds: binding.linearProjectIds,
        cursor: nextCursor,
      });
      setLinearIssues((current) => [...current, ...page.issues.filter((issue) => !current.some((existing) => existing.id === issue.id))]);
      setNextCursor(page.hasNextPage ? page.endCursor : null);
    } catch (loadError) {
      setError(String(loadError));
    } finally {
      setIsLoading(false);
    }
  };

  if (!repositoryPath) {
    return <div className="flex h-full items-center justify-center px-6 text-center text-sm text-tertiary">Select a workspace to view its issues.</div>;
  }

  return (
    <div className="flex h-full min-h-0 flex-col bg-primary">
      <header className="flex h-12 shrink-0 items-center gap-1 border-b border-border px-3">
        <div className="min-w-0 flex-1">
          <div className="flex items-baseline gap-2">
            <h2 className="text-sm font-medium text-primary">Issues</h2>
            <span className="text-[11px] tabular-nums text-tertiary">{issues.length}</span>
          </div>
          <p className="truncate text-[10px] text-tertiary">{connection ? connection.workspaceName : "This space"}</p>
        </div>
        <button type="button" onClick={() => void refresh()} disabled={isLoading || binding.provider !== "linear"} aria-label="Refresh issues" className="flex h-8 w-8 items-center justify-center rounded-md text-secondary transition-colors hover:bg-hover focus-visible:outline focus-visible:outline-2 focus-visible:outline-accent-primary disabled:opacity-30">
          <RefreshCw className={cn("h-4 w-4", isLoading && "animate-spin motion-reduce:animate-none")} />
        </button>
        <button type="button" onClick={() => setShowSettings((open) => !open)} aria-label="Configure issue tracking" aria-expanded={showSettings} className={cn("flex h-8 w-8 items-center justify-center rounded-md text-secondary transition-colors hover:bg-hover focus-visible:outline focus-visible:outline-2 focus-visible:outline-accent-primary", showSettings && "bg-hover text-primary")}>
          <Settings2 className="h-4 w-4" />
        </button>
        <button type="button" onClick={() => { setShowSettings(false); setShowCreate(true); }} aria-label="Create issue" className="flex h-8 w-8 items-center justify-center rounded-md bg-accent-primary text-bg-primary transition-colors hover:bg-accent-hover active:scale-[0.97] focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-primary">
          <Plus className="h-4 w-4" />
        </button>
      </header>

      {error ? <div role="alert" className="m-4 rounded-lg bg-semantic-error/10 px-3 py-2 text-xs leading-5 text-semantic-error">{error}</div> : null}

      <div className="min-h-0 flex-1 overflow-y-auto">
        {showSettings ? (
          <SourceSettings
            binding={binding}
            connections={issueConnections}
            options={options}
            onBack={() => setShowSettings(false)}
            onSelect={saveBinding}
          />
        ) : showCreate ? (
          <IssueForm
            title="New issue"
            submitLabel="Create issue"
            linearConfig={binding.provider === "linear" ? {
              options,
              initialTeamId: binding.linearTeamIds[0] ?? "",
              initialProjectId: binding.linearProjectIds[0] ?? "",
            } : undefined}
            onCancel={() => setShowCreate(false)}
            onSubmit={async ({ title, description, teamId, projectId }) => {
              if (binding.provider === "native") {
                const issue = await createNativeIssue(repositoryPath, { title, description });
                setSelectedIssueId(issue.id);
              } else if (binding.connectionId && teamId) {
                const issue = await invoke<Issue>("create_linear_issue", {
                  connectionId: binding.connectionId,
                  input: { teamId, projectId: projectId || null, title, description },
                });
                await saveBinding({
                  ...binding,
                  linearTeamIds: [teamId],
                  linearProjectIds: projectId ? [projectId] : [],
                });
                setLinearIssues((current) => [issue, ...current]);
                setSelectedIssueId(issue.id);
              }
              setShowCreate(false);
            }}
          />
        ) : selectedIssue ? (
          <IssueDetail
            issue={selectedIssue}
            provider={binding.provider}
            states={binding.provider === "native" ? NATIVE_STATES : options?.states.filter((state) => state.teamId === selectedIssue.team?.id) ?? []}
            linked={worktreeIssueLink?.issueId === selectedIssue.id}
            onBack={() => setSelectedIssueId(null)}
            onSave={async (patch) => {
              if (binding.provider === "native") {
                await updateNativeIssue(repositoryPath, selectedIssue.id, patch);
              } else if (binding.connectionId) {
                const updated = await invoke<Issue>("update_linear_issue", { connectionId: binding.connectionId, issueId: selectedIssue.id, input: { title: patch.title, description: patch.description, stateId: patch.state?.id ?? null } });
                setLinearIssues((current) => current.map((issue) => issue.id === updated.id ? updated : issue));
              }
            }}
            onLink={worktreePath ? async () => {
              await setWorktreeIssueLink(worktreePath, worktreeIssueLink?.issueId === selectedIssue.id ? null : {
                provider: binding.provider,
                connectionId: binding.connectionId,
                issueId: selectedIssue.id,
                identifier: selectedIssue.identifier,
              });
            } : null}
          />
        ) : isLoading && issues.length === 0 ? (
          <div role="status" className="space-y-2 p-4" aria-label="Loading issues">
            {[0, 1, 2].map((row) => <div key={row} className="h-16 animate-pulse rounded-lg bg-secondary motion-reduce:animate-none" />)}
          </div>
        ) : issues.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center px-8 text-center">
            <ListTodo className="mb-3 h-8 w-8 text-tertiary" strokeWidth={1.25} />
            <h3 className="text-sm font-medium text-primary">No active issues</h3>
            <p className="mt-1 max-w-[28ch] text-xs leading-5 text-tertiary">Create the first issue for this Space, or adjust its provider settings.</p>
            {nextCursor ? <button type="button" onClick={() => void loadMore()} disabled={isLoading} className="mt-4 min-h-11 rounded-lg border border-border px-3 text-xs font-medium text-primary hover:bg-hover disabled:opacity-50">Search more Linear issues</button> : null}
          </div>
        ) : (
          <><ul aria-label="Active issues" className="divide-y divide-border-subtle">
            {issues.map((issue) => (
              <li key={issue.id}>
                <button type="button" onClick={() => setSelectedIssueId(issue.id)} className="flex min-h-14 w-full items-start gap-3 px-3 py-2.5 text-left transition-colors hover:bg-hover focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-accent-primary">
                  <StatusIcon category={issue.state.category} className="mt-0.5 h-4 w-4 shrink-0" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm text-primary">{issue.title}</span>
                    <span className="mt-1 flex items-center gap-2 text-[11px] text-tertiary">
                      <span className="font-mono tabular-nums">{issue.identifier}</span>
                      <span>{issue.state.name}</span>
                      {issue.priorityLabel ? <span>{issue.priorityLabel}</span> : null}
                    </span>
                  </span>
                  <span className="shrink-0 text-[11px] tabular-nums text-tertiary">{formatRelativeTime(issue.updatedAt)}</span>
                </button>
              </li>
            ))}
          </ul>{nextCursor ? <div className="p-3"><button type="button" onClick={() => void loadMore()} disabled={isLoading} className="min-h-11 w-full rounded-lg border border-border text-xs font-medium text-primary hover:bg-hover disabled:opacity-50">{isLoading ? "Loading…" : "Load more"}</button></div> : null}</>
        )}
      </div>
    </div>
  );
}

function SourceSettings({ binding, connections, options, onBack, onSelect }: {
  binding: IssueBinding;
  connections: IssueConnection[];
  options: LinearConnectionOptions | null;
  onBack: () => void;
  onSelect: (binding: IssueBinding) => Promise<void>;
}) {
  const nativeSelected = binding.provider === "native";
  return (
    <section aria-label="Issue source settings" className="p-4">
      <button type="button" onClick={onBack} className="mb-4 inline-flex min-h-8 items-center gap-1 rounded-md px-1.5 text-xs text-secondary hover:bg-hover">
        <ArrowLeft className="h-3.5 w-3.5" /> Issues
      </button>
      <h3 className="text-base font-medium text-primary">Tracking for this space</h3>
      <p className="mt-1 text-xs leading-5 text-tertiary">This choice only affects the current repository.</p>

      <div className="mt-5 grid grid-cols-2 rounded-lg bg-secondary p-1" role="group" aria-label="Issue provider">
        <button type="button" aria-pressed={nativeSelected} onClick={() => void onSelect({ provider: "native", connectionId: null, linearTeamIds: [], linearProjectIds: [] })} className={cn("min-h-10 rounded-md px-3 text-xs font-medium", nativeSelected ? "bg-primary text-primary shadow-sm" : "text-tertiary hover:text-primary")}>Autopilot</button>
        <button type="button" aria-pressed={!nativeSelected} disabled={!connections.length} onClick={() => { const connectionId = binding.connectionId ?? connections[0]?.id; if (connectionId) void onSelect({ provider: "linear", connectionId, linearTeamIds: binding.linearTeamIds, linearProjectIds: binding.linearProjectIds }); }} className={cn("min-h-10 rounded-md px-3 text-xs font-medium", !nativeSelected ? "bg-primary text-primary shadow-sm" : "text-tertiary hover:text-primary", !connections.length && "cursor-not-allowed opacity-40")}>Linear</button>
      </div>

      {nativeSelected ? (
        <div className="mt-4 rounded-lg border border-border p-3">
          <p className="text-sm font-medium text-primary">Stored in Autopilot</p>
          <p className="mt-1 text-xs leading-5 text-tertiary">Private issues for this repository. Nothing is sent to another service.</p>
        </div>
      ) : (
        <div className="mt-4 space-y-4 rounded-lg border border-border p-3">
          <label className="block space-y-1.5 text-xs font-medium text-secondary">
            Workspace
            <select value={binding.connectionId ?? ""} onChange={(event) => void onSelect({ provider: "linear", connectionId: event.target.value, linearTeamIds: [], linearProjectIds: [] })} className="min-h-11 w-full rounded-lg border border-border bg-secondary px-3 text-base text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent-primary">
              {connections.map((connection) => <option key={connection.id} value={connection.id}>{connection.workspaceName}</option>)}
            </select>
          </label>
          <div className="grid grid-cols-2 gap-2">
            <label className="space-y-1.5 text-xs font-medium text-secondary">
              Default team
              <select value={binding.linearTeamIds[0] ?? ""} onChange={(event) => void onSelect({ ...binding, linearTeamIds: event.target.value ? [event.target.value] : [] })} className="min-h-11 w-full rounded-lg border border-border bg-secondary px-2 text-base text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent-primary">
                <option value="">Any team</option>
                {options?.teams.map((team) => <option key={team.id} value={team.id}>{team.name}</option>)}
              </select>
            </label>
            <label className="space-y-1.5 text-xs font-medium text-secondary">
              Default project
              <select value={binding.linearProjectIds[0] ?? ""} onChange={(event) => void onSelect({ ...binding, linearProjectIds: event.target.value ? [event.target.value] : [] })} className="min-h-11 w-full rounded-lg border border-border bg-secondary px-2 text-base text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent-primary">
                <option value="">Any project</option>
                {options?.projects.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
              </select>
            </label>
          </div>
          <p className="text-[11px] leading-4 text-tertiary">Defaults filter the list and prefill new issues. You can change them while creating an issue.</p>
        </div>
      )}

      {!connections.length ? <p className="mt-4 rounded-lg bg-secondary px-3 py-2 text-xs leading-5 text-tertiary">Connect Linear in Settings → Integrations to use it here.</p> : null}
    </section>
  );
}

function IssueForm({ title, submitLabel, linearConfig, initialIssue, onCancel, onSubmit }: {
  title: string;
  submitLabel: string;
  linearConfig?: {
    options: LinearConnectionOptions | null;
    initialTeamId: string;
    initialProjectId: string;
  };
  initialIssue?: Issue;
  onCancel: () => void;
  onSubmit: (input: { title: string; description: string; teamId: string; projectId: string }) => Promise<void>;
}) {
  const [issueTitle, setIssueTitle] = useState(initialIssue?.title ?? "");
  const [description, setDescription] = useState(initialIssue?.description ?? "");
  const [teamId, setTeamId] = useState(
    linearConfig?.initialTeamId || (linearConfig?.options?.teams.length === 1 ? linearConfig.options.teams[0].id : ""),
  );
  const [projectId, setProjectId] = useState(linearConfig?.initialProjectId ?? "");
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const needsTeam = Boolean(linearConfig && !teamId);
  return (
    <form className="space-y-4 p-4" onSubmit={async (event) => {
      event.preventDefault();
      if (!issueTitle.trim() || isSaving || needsTeam) return;
      setIsSaving(true);
      setError(null);
      try { await onSubmit({ title: issueTitle.trim(), description, teamId, projectId }); } catch (saveError) { setError(String(saveError)); } finally { setIsSaving(false); }
    }}>
      <div className="flex items-center justify-between"><h3 className="text-sm font-medium text-primary">{title}</h3><button type="button" onClick={onCancel} aria-label="Cancel issue form" className="flex min-h-11 min-w-11 items-center justify-center rounded-lg text-secondary hover:bg-hover"><X className="h-4 w-4" /></button></div>
      {linearConfig ? (
        <div className="grid grid-cols-2 gap-2">
          <label className="space-y-1 text-xs font-medium text-secondary">Team
            <select value={teamId} onChange={(event) => setTeamId(event.target.value)} disabled={!linearConfig.options} className="min-h-11 w-full rounded-lg border border-border bg-secondary px-2 text-base text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent-primary disabled:opacity-50">
              <option value="">Choose team…</option>
              {linearConfig.options?.teams.map((team) => <option key={team.id} value={team.id}>{team.name}</option>)}
            </select>
          </label>
          <label className="space-y-1 text-xs font-medium text-secondary">Project
            <select value={projectId} onChange={(event) => setProjectId(event.target.value)} disabled={!linearConfig.options} className="min-h-11 w-full rounded-lg border border-border bg-secondary px-2 text-base text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent-primary disabled:opacity-50">
              <option value="">No project</option>
              {linearConfig.options?.projects.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
            </select>
          </label>
        </div>
      ) : null}
      <label className="block space-y-1 text-xs font-medium text-primary">Title<input value={issueTitle} onChange={(event) => setIssueTitle(event.target.value)} className="min-h-11 w-full rounded-lg border border-border bg-secondary px-3 text-base text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent-primary" /></label>
      <label className="block space-y-1 text-xs font-medium text-primary">Description<textarea value={description} onChange={(event) => setDescription(event.target.value)} onKeyDown={(event) => { if ((event.metaKey || event.ctrlKey) && event.key === "Enter") event.currentTarget.form?.requestSubmit(); }} className="min-h-32 w-full resize-y rounded-lg border border-border bg-secondary px-3 py-2 text-base leading-6 text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent-primary" /></label>
      {error ? <p role="alert" className="text-xs text-semantic-error">{error}</p> : null}
      <button type="submit" disabled={!issueTitle.trim() || isSaving || needsTeam} className="flex min-h-11 w-full items-center justify-center gap-2 rounded-lg bg-accent-primary px-3 text-sm font-medium text-bg-primary hover:bg-accent-hover active:scale-[0.97] disabled:opacity-50">{isSaving ? <Loader className="h-4 w-4 animate-spin motion-reduce:animate-none" /> : null}{isSaving ? "Saving…" : submitLabel}</button>
    </form>
  );
}

function IssueDetail({ issue, provider, states, linked, onBack, onSave, onLink }: {
  issue: Issue;
  provider: "native" | "linear";
  states: Array<{ id: string; name: string; category: Issue["state"]["category"] }>;
  linked: boolean;
  onBack: () => void;
  onSave: (patch: Pick<Issue, "title" | "description" | "state">) => Promise<void>;
  onLink: (() => Promise<void>) | null;
}) {
  const [editing, setEditing] = useState(false);
  const [isUpdatingState, setIsUpdatingState] = useState(false);
  const [stateError, setStateError] = useState<string | null>(null);
  const availableStates = useMemo(() => states.length ? states : [issue.state], [issue.state, states]);
  if (editing) return <IssueForm title={issue.identifier} submitLabel="Save changes" initialIssue={issue} onCancel={() => setEditing(false)} onSubmit={async ({ title, description }) => { await onSave({ title, description, state: issue.state }); setEditing(false); }} />;
  return (
    <article className="select-text p-4">
      <div className="mb-4 flex items-center justify-between gap-2"><button type="button" onClick={onBack} className="min-h-11 rounded-lg px-2 text-xs text-secondary hover:bg-hover">← All issues</button><button type="button" onClick={() => setEditing(true)} className="min-h-11 rounded-lg border border-border px-3 text-xs font-medium text-primary hover:bg-hover">Edit</button></div>
      <div className="flex items-start gap-3"><StatusIcon category={issue.state.category} className="mt-1.5 h-4 w-4 shrink-0" /><div className="min-w-0"><p className="font-mono text-xs tabular-nums text-tertiary">{issue.identifier}</p><h3 className="mt-1 text-base font-medium leading-6 text-primary">{issue.title}</h3></div></div>
      <div className="mt-4 grid grid-cols-2 gap-2 text-xs"><label className="rounded-lg bg-secondary p-3"><span className="block text-tertiary">Status</span><select value={issue.state.id} disabled={isUpdatingState} onChange={async (event) => { const state = availableStates.find((candidate) => candidate.id === event.target.value); if (!state) return; setIsUpdatingState(true); setStateError(null); try { await onSave({ title: issue.title, description: issue.description, state: { ...issue.state, ...state } }); } catch (saveError) { setStateError(String(saveError)); } finally { setIsUpdatingState(false); } }} className="mt-1 min-h-8 w-full bg-transparent text-base text-primary outline-none disabled:opacity-50">{availableStates.map((state) => <option key={state.id} value={state.id}>{state.name}</option>)}</select></label><div className="rounded-lg bg-secondary p-3"><span className="block text-tertiary">Provider</span><span className="mt-2 block capitalize text-primary">{provider}</span></div></div>
      {stateError ? <p role="alert" className="mt-2 text-xs text-semantic-error">{stateError}</p> : null}
      {issue.description ? <div className="prose prose-sm mt-5 max-w-none text-sm leading-6 text-secondary"><ReactMarkdown>{issue.description}</ReactMarkdown></div> : <p className="mt-5 text-sm text-tertiary">No description.</p>}
      {onLink ? <button type="button" onClick={() => void onLink()} className="mt-6 min-h-11 rounded-lg border border-border px-3 text-xs font-medium text-primary hover:bg-hover">{linked ? "Unlink from this worktree" : "Link to this worktree"}</button> : null}
      {issue.url ? <a href={issue.url} target="_blank" rel="noopener noreferrer" className="mt-6 inline-flex min-h-11 items-center gap-2 rounded-lg border border-border px-3 text-xs font-medium text-primary hover:bg-hover">Open in Linear <ExternalLink className="h-3.5 w-3.5" /></a> : null}
    </article>
  );
}
