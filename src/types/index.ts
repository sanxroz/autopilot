export interface RepoInfo {
  path: string;
  name: string;
}

export interface WorktreeInfo {
  name: string;
  path: string;
  branch: string | null;
  last_modified: string | null;
  diff_stats?: DiffStats;
}

export interface BranchInfo {
  name: string;
  is_remote: boolean;
  is_head: boolean;
}

export interface TerminalInstance {
  id: string;
  worktreePath: string;
  worktreeName: string;
}

export interface TerminalPane {
  id: string;
  terminals: TerminalInstance[];
  activeTerminalId: string | null;
}

export interface DiffStats {
  additions: number;
  deletions: number;
}

export interface Repository {
  info: RepoInfo;
  worktrees: WorktreeInfo[];
  isExpanded: boolean;
}

export type ProcessStatus = 'dev_server' | 'agent_running' | 'none';

export type DiffViewMode = 'overlay' | 'sidebar';

export type FileStatus = 'added' | 'modified' | 'deleted' | 'renamed' | 'copied' | 'untracked';

export interface ChangedFile {
  path: string;
  status: FileStatus;
  additions: number;
  deletions: number;
}

export interface FileDiffData {
  path: string;
  patch: string;
}

export interface GitStatusFile {
  path: string;
  status: string;
  staged: boolean;
}

export interface GitStatus {
  staged: GitStatusFile[];
  unstaged: GitStatusFile[];
  branch: string | null;
  upstream_branch: string | null;
  ahead: number;
  behind: number;
}

export interface AIAgentConfig {
  id: string;
  name: string;
  command: string;
  headlessTemplate: string;
  isBuiltIn: boolean;
}

export const BUILTIN_AI_AGENTS: AIAgentConfig[] = [
  { id: 'opencode', name: 'OpenCode', command: 'opencode', headlessTemplate: 'opencode run "{prompt}"', isBuiltIn: true },
  { id: 'claude', name: 'Claude CLI', command: 'claude', headlessTemplate: 'claude -p "{prompt}" --allowedTools "Bash(git diff:*),Bash(git status:*)"', isBuiltIn: true },
  { id: 'amp', name: 'Amp', command: 'amp', headlessTemplate: 'amp --execute "{prompt}"', isBuiltIn: true },
  { id: 'codex', name: 'Codex', command: 'codex', headlessTemplate: 'codex exec "{prompt}"', isBuiltIn: true },
  { id: 'custom', name: 'Custom', command: '', headlessTemplate: '', isBuiltIn: true },
];

// Legacy export for backwards compatibility
export type AIAgent = string;
export const AI_AGENTS = BUILTIN_AI_AGENTS;
