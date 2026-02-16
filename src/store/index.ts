import { create } from 'zustand';
import { invoke } from '@tauri-apps/api/core';
import { load } from '@tauri-apps/plugin-store';
import type { Repository, WorktreeInfo, TerminalInstance, ProcessStatus, DiffViewMode, AIAgent } from '../types';
import type { GitHubSettings, PRStatus, PRChecksResult, PRDetailedInfo } from '../types/github';
import type {
  AppMode,
  ConnectionState,
  OAuthStartResult,
  OpsListFilters,
  ProviderKey,
  ProviderSyncResult,
  ProviderSyncState,
  WorkItem,
} from '../types/integrations';
import { DEFAULT_GITHUB_SETTINGS } from '../types/github';
import { setThemeMode as setGlobalThemeMode, getThemeMode, type ThemeMode } from '../theme';

interface PersistedState {
  repositoryPaths: string[];
  defaultAIAgent?: AIAgent;
  appMode?: AppMode;
  integrations?: Record<ProviderKey, ConnectionState>;
  syncStatus?: Record<ProviderKey, ProviderSyncState>;
}

interface WorktreeTerminals {
  terminals: TerminalInstance[];
  activeTerminalId: string | null;
}

interface PRDataCache {
  checksResult: PRChecksResult | null;
  prDetails: PRDetailedInfo | null;
  lastUpdated: number;
}

type AddressedCommentsMap = Record<string, Set<string>>;

interface AppStore {
  repositories: Repository[];
  selectedWorktree: WorktreeInfo | null;
  terminalsByWorktree: Record<string, WorktreeTerminals>;
  currentTerminals: TerminalInstance[];
  currentActiveTerminalId: string | null;
  isInitialized: boolean;
  githubSettings: GitHubSettings;
  prStatusByBranch: Record<string, Record<string, PRStatus>>;
  prDataCache: Record<string, PRDataCache>;
  collapsedRepos: Set<string>;
  settingsOpen: boolean;
  codeReviewOpen: boolean;
  diffOverlayOpen: boolean;
  diffViewMode: DiffViewMode;
  gitFileDiffPreview: { filePath: string; worktreePath: string; isStaged: boolean } | null;
  processStatusByPath: Record<string, ProcessStatus>;
  defaultAIAgent: AIAgent;
  addressedComments: AddressedCommentsMap;
  appMode: AppMode;
  integrations: Record<ProviderKey, ConnectionState>;
  oauthPendingByProvider: Record<ProviderKey, OAuthStartResult | null>;
  operationsItems: WorkItem[];
  syncStatus: Record<ProviderKey, ProviderSyncState>;

  initialize: () => Promise<void>;
  addRepository: (path: string) => Promise<void>;
  removeRepository: (path: string) => void;
  toggleRepoExpanded: (path: string) => void;
  refreshWorktrees: (repoPath: string) => Promise<void>;
  updateWorktreeBranch: (worktreePath: string) => Promise<void>;
  selectWorktree: (worktree: WorktreeInfo) => Promise<void>;
  addTerminal: () => Promise<string | null>;
  addTerminalWithCommand: (command: string) => Promise<string | null>;
  removeTerminal: (terminalId: string) => void;
  setActiveTerminal: (terminalId: string) => void;
  toggleRepoCollapsed: (path: string) => void;
  setThemeMode: (mode: ThemeMode) => Promise<void>;
  toggleSettings: () => void;
  setCodeReviewOpen: (open: boolean) => void;
  toggleCodeReview: () => void;
  setDiffOverlayOpen: (open: boolean) => void;
  toggleDiffOverlay: () => void;
  setDiffViewMode: (mode: DiffViewMode) => void;
  setGitFileDiffPreview: (preview: { filePath: string; worktreePath: string; isStaged: boolean } | null) => void;
  toggleDiffViewMode: () => void;
  createWorktreeAuto: (repoPath: string) => Promise<WorktreeInfo | null>;
  deleteWorktree: (repoPath: string, worktreeName: string) => Promise<void>;
  setPRStatusBatch: (batch: Record<string, Record<string, PRStatus>>) => void;
  setPRDataCache: (repoPath: string, prNumber: number, data: { checksResult?: PRChecksResult | null; prDetails?: PRDetailedInfo | null }) => void;
  getPRDataCache: (repoPath: string, prNumber: number) => PRDataCache | null;
  clearPRDataCacheForRepo: (repoPath: string) => void;
  setPollingInterval: (intervalMs: number) => void;
  checkGitHubCli: () => Promise<void>;
  refreshProcessStatuses: () => Promise<void>;
  getProcessStatus: (worktreePath: string) => ProcessStatus;
  setDefaultAIAgent: (agent: AIAgent) => Promise<void>;
  setAppMode: (mode: AppMode) => Promise<void>;
  connectProvider: (provider: ProviderKey, scopes?: string[]) => Promise<OAuthStartResult | null>;
  completeProviderOAuth: (provider: ProviderKey, callbackUrlOrCode: string) => Promise<boolean>;
  disconnectProvider: (provider: ProviderKey) => Promise<void>;
  refreshProvider: (provider: ProviderKey) => Promise<void>;
  refreshAllProviders: () => Promise<void>;
  refreshOperationsItems: () => Promise<void>;
  updateWorktreeDiffStats: (stats: Array<{ path: string; diff_stats: { additions: number; deletions: number } | null }>) => void;
  toggleAddressedComment: (repoPath: string, prNumber: number, commentId: string) => void;
  isCommentAddressed: (repoPath: string, prNumber: number, commentId: string) => boolean;
  getAddressedCount: (repoPath: string, prNumber: number) => number;
  clearAddressedComments: (repoPath: string, prNumber: number) => void;
}

const STORE_PATH = 'autopilot-settings.json';
const DEFAULT_APP_MODE: AppMode = 'coding';
const ALL_PROVIDERS: ProviderKey[] = ['google', 'slack', 'linear', 'github_ops'];

function defaultConnectionState(provider: ProviderKey): ConnectionState {
  return {
    provider,
    status: 'disconnected',
    connectedAccountId: null,
    scopes: [],
    expiresAt: null,
    lastError: null,
  };
}

function defaultSyncState(provider: ProviderKey): ProviderSyncState {
  return {
    provider,
    status: 'idle',
    cursor: null,
    lastSyncedAt: null,
    lastError: null,
  };
}

function defaultIntegrations(): Record<ProviderKey, ConnectionState> {
  return ALL_PROVIDERS.reduce((acc, provider) => {
    acc[provider] = defaultConnectionState(provider);
    return acc;
  }, {} as Record<ProviderKey, ConnectionState>);
}

function defaultPendingOAuth(): Record<ProviderKey, OAuthStartResult | null> {
  return ALL_PROVIDERS.reduce((acc, provider) => {
    acc[provider] = null;
    return acc;
  }, {} as Record<ProviderKey, OAuthStartResult | null>);
}

function defaultSyncStatus(): Record<ProviderKey, ProviderSyncState> {
  return ALL_PROVIDERS.reduce((acc, provider) => {
    acc[provider] = defaultSyncState(provider);
    return acc;
  }, {} as Record<ProviderKey, ProviderSyncState>);
}

function mergeConnections(raw?: Partial<Record<ProviderKey, ConnectionState>>): Record<ProviderKey, ConnectionState> {
  const merged = defaultIntegrations();
  if (!raw) return merged;

  for (const provider of ALL_PROVIDERS) {
    const next = raw[provider];
    if (!next) continue;
    merged[provider] = {
      ...merged[provider],
      ...next,
      provider,
    };
  }
  return merged;
}

function mergeSyncStatus(raw?: Partial<Record<ProviderKey, ProviderSyncState>>): Record<ProviderKey, ProviderSyncState> {
  const merged = defaultSyncStatus();
  if (!raw) return merged;

  for (const provider of ALL_PROVIDERS) {
    const next = raw[provider];
    if (!next) continue;
    merged[provider] = {
      ...merged[provider],
      ...next,
      provider,
    };
  }
  return merged;
}

async function loadPersistedState(): Promise<PersistedState & { themeMode?: ThemeMode; addressedComments?: AddressedCommentsMap }> {
  try {
    const store = await load(STORE_PATH, { autoSave: true, defaults: {} });
    const paths = await store.get<string[]>('repositoryPaths');
    const themeMode = await store.get<ThemeMode>('themeMode');
    const defaultAIAgent = await store.get<AIAgent>('defaultAIAgent');
    const appMode = await store.get<AppMode>('appMode');
    const integrations = mergeConnections(
      await store.get<Partial<Record<ProviderKey, ConnectionState>>>('integrations')
    );
    const syncStatus = mergeSyncStatus(
      await store.get<Partial<Record<ProviderKey, ProviderSyncState>>>('syncStatus')
    );
    const rawAddressed = await store.get<Record<string, string[]>>('addressedComments');
    let addressedComments: AddressedCommentsMap | undefined;
    if (rawAddressed) {
      addressedComments = {};
      for (const [key, value] of Object.entries(rawAddressed)) {
        const addressed = Array.isArray(value)
          ? value.filter((item): item is string => typeof item === 'string')
          : [];
        addressedComments[key] = new Set(addressed);
      }
    }
    return {
      repositoryPaths: paths || [],
      themeMode,
      defaultAIAgent,
      appMode,
      integrations,
      syncStatus,
      addressedComments,
    };
  } catch {
    return { repositoryPaths: [] };
  }
}

async function savePersistedState(state: PersistedState): Promise<void> {
  try {
    const store = await load(STORE_PATH, { autoSave: true, defaults: {} });
    await store.set('repositoryPaths', state.repositoryPaths);
    await store.save();
  } catch (e) {
    console.error('Failed to save state:', e);
  }
}

async function saveAddressedComments(addressedComments: AddressedCommentsMap): Promise<void> {
  try {
    const store = await load(STORE_PATH, { autoSave: true, defaults: {} });
    const serialized: Record<string, string[]> = {};
    for (const [key, set] of Object.entries(addressedComments)) {
      serialized[key] = Array.from(set);
    }
    await store.set('addressedComments', serialized);
    await store.save();
  } catch (e) {
    console.error('Failed to save addressed comments:', e);
  }
}

async function saveAppMode(mode: AppMode): Promise<void> {
  try {
    const store = await load(STORE_PATH, { autoSave: true, defaults: {} });
    await store.set('appMode', mode);
    await store.save();
  } catch (e) {
    console.error('Failed to save app mode:', e);
  }
}

async function saveIntegrationsMetadata(
  integrations: Record<ProviderKey, ConnectionState>,
  syncStatus: Record<ProviderKey, ProviderSyncState>,
): Promise<void> {
  try {
    const store = await load(STORE_PATH, { autoSave: true, defaults: {} });
    await store.set('integrations', integrations);
    await store.set('syncStatus', syncStatus);
    await store.save();
  } catch (e) {
    console.error('Failed to save integrations metadata:', e);
  }
}

async function loadOperationsItems(filters?: OpsListFilters): Promise<WorkItem[]> {
  try {
    return await invoke<WorkItem[]>('ops_list_items', { filters: filters ?? null });
  } catch (e) {
    console.error('Failed to load operations items:', e);
    return [];
  }
}

export const useAppStore = create<AppStore>((set, get) => ({
  repositories: [],
  selectedWorktree: null,
  terminalsByWorktree: {},
  currentTerminals: [],
  currentActiveTerminalId: null,
  isInitialized: false,
  githubSettings: DEFAULT_GITHUB_SETTINGS,
  prStatusByBranch: {},
  prDataCache: {},
  collapsedRepos: new Set<string>(),
  settingsOpen: false,
  codeReviewOpen: false,
  diffOverlayOpen: false,
  diffViewMode: 'overlay',
  gitFileDiffPreview: null,
  processStatusByPath: {},
  defaultAIAgent: 'opencode',
  addressedComments: {},
  appMode: DEFAULT_APP_MODE,
  integrations: defaultIntegrations(),
  oauthPendingByProvider: defaultPendingOAuth(),
  operationsItems: [],
  syncStatus: defaultSyncStatus(),

  initialize: async () => {
    if (get().isInitialized) return;

    const persisted = await loadPersistedState();
    
    if (persisted.themeMode) {
      setGlobalThemeMode(persisted.themeMode);
    }

    if (persisted.defaultAIAgent) {
      set({ defaultAIAgent: persisted.defaultAIAgent });
    }

    if (persisted.appMode) {
      set({ appMode: persisted.appMode });
    }

    if (persisted.integrations) {
      set({ integrations: mergeConnections(persisted.integrations) });
    }

    if (persisted.syncStatus) {
      set({ syncStatus: mergeSyncStatus(persisted.syncStatus) });
    }

    try {
      const restored = await invoke<ConnectionState[]>('oauth_restore_connections');
      set((state) => {
        const integrations = { ...state.integrations };
        for (const metadata of restored) {
          integrations[metadata.provider] = {
            ...integrations[metadata.provider],
            ...metadata,
            provider: metadata.provider,
          };
        }
        void saveIntegrationsMetadata(integrations, state.syncStatus);
        return { integrations };
      });
    } catch (e) {
      console.error('Failed to restore OAuth connections:', e);
    }

    if (persisted.addressedComments) {
      set({ addressedComments: persisted.addressedComments });
    }
    
    const restoredRepositories = await Promise.all(
      persisted.repositoryPaths.map(async (path) => {
        try {
          const info = await invoke<{ path: string; name: string }>('discover_repository', { path });
          const worktrees = await invoke<WorktreeInfo[]>('list_worktrees', { repoPath: info.path });
          return { info, worktrees, isExpanded: true };
        } catch (e) {
          console.error(`Failed to load repository ${path}:`, e);
          return null;
        }
      })
    );

    const repositories = restoredRepositories.filter((repo): repo is Repository => repo !== null);
    set({ repositories });

    set({ isInitialized: true });

    void get().checkGitHubCli();
  },

  addRepository: async (path: string) => {
    try {
      const info = await invoke<{ path: string; name: string }>('discover_repository', { path });
      const worktrees = await invoke<WorktreeInfo[]>('list_worktrees', { repoPath: info.path });

      set((state) => {
        const newRepos = [
          ...state.repositories.filter((r) => r.info.path !== info.path),
          { info, worktrees, isExpanded: true },
        ];
        
        savePersistedState({ repositoryPaths: newRepos.map((r) => r.info.path) });
        
        return { repositories: newRepos };
      });
    } catch (e) {
      console.error('Failed to add repository:', e);
      throw e;
    }
  },

  removeRepository: (path: string) => {
    set((state) => {
      const newRepos = state.repositories.filter((r) => r.info.path !== path);
      savePersistedState({ repositoryPaths: newRepos.map((r) => r.info.path) });
      return { repositories: newRepos };
    });
  },

  toggleRepoExpanded: (path: string) => {
    set((state) => ({
      repositories: state.repositories.map((r) =>
        r.info.path === path ? { ...r, isExpanded: !r.isExpanded } : r
      ),
    }));
  },

  refreshWorktrees: async (repoPath: string) => {
    const worktrees = await invoke<WorktreeInfo[]>('list_worktrees', { repoPath });
    set((state) => ({
      repositories: state.repositories.map((r) =>
        r.info.path === repoPath ? { ...r, worktrees } : r
      ),
    }));
  },

  updateWorktreeBranch: async (worktreePath: string) => {
    const branch = await invoke<string | null>('get_worktree_branch_name', { worktreePath });
    set((state) => ({
      repositories: state.repositories.map((repo) => ({
        ...repo,
        worktrees: repo.worktrees.map((wt) =>
          wt.path === worktreePath ? { ...wt, branch } : wt
        ),
      })),
      selectedWorktree: state.selectedWorktree?.path === worktreePath
        ? { ...state.selectedWorktree, branch }
        : state.selectedWorktree,
    }));
  },

  selectWorktree: async (worktree: WorktreeInfo) => {
    const state = get();
    
    if (state.selectedWorktree?.path === worktree.path) return;

    const existing = state.terminalsByWorktree[worktree.path];
    
    if (existing && existing.terminals.length > 0) {
      set({
        selectedWorktree: worktree,
        currentTerminals: existing.terminals,
        currentActiveTerminalId: existing.activeTerminalId,
        gitFileDiffPreview: null,
      });
      return;
    }

    const result = await invoke<{ terminal_id: string }>('spawn_terminal', {
      cwd: worktree.path,
      cols: 80,
      rows: 24,
      isDarkMode: getThemeMode() === 'dark',
    });

    const terminal: TerminalInstance = {
      id: result.terminal_id,
      worktreePath: worktree.path,
      worktreeName: worktree.name,
    };

    set((state) => ({
      selectedWorktree: worktree,
      currentTerminals: [terminal],
      currentActiveTerminalId: terminal.id,
      gitFileDiffPreview: null,
      terminalsByWorktree: {
        ...state.terminalsByWorktree,
        [worktree.path]: {
          terminals: [terminal],
          activeTerminalId: terminal.id,
        },
      },
    }));
  },

  addTerminal: async () => {
    const state = get();
    const worktree = state.selectedWorktree;
    if (!worktree) return null;

    const result = await invoke<{ terminal_id: string }>('spawn_terminal', {
      cwd: worktree.path,
      cols: 80,
      rows: 24,
      isDarkMode: getThemeMode() === 'dark',
    });

    const terminal: TerminalInstance = {
      id: result.terminal_id,
      worktreePath: worktree.path,
      worktreeName: worktree.name,
    };

    set((state) => {
      const newTerminals = [...state.currentTerminals, terminal];
      return {
        currentTerminals: newTerminals,
        currentActiveTerminalId: terminal.id,
        terminalsByWorktree: {
          ...state.terminalsByWorktree,
          [worktree.path]: {
            terminals: newTerminals,
            activeTerminalId: terminal.id,
          },
        },
      };
    });

    return terminal.id;
  },

  addTerminalWithCommand: async (command: string) => {
    const state = get();
    const worktree = state.selectedWorktree;
    if (!worktree) return null;

    const result = await invoke<{ terminal_id: string }>('spawn_terminal_with_command', {
      cwd: worktree.path,
      command,
      args: [],
      cols: 80,
      rows: 24,
      isDarkMode: getThemeMode() === 'dark',
    });

    const terminal: TerminalInstance = {
      id: result.terminal_id,
      worktreePath: worktree.path,
      worktreeName: worktree.name,
    };

    set((state) => {
      const newTerminals = [...state.currentTerminals, terminal];
      return {
        currentTerminals: newTerminals,
        currentActiveTerminalId: terminal.id,
        terminalsByWorktree: {
          ...state.terminalsByWorktree,
          [worktree.path]: {
            terminals: newTerminals,
            activeTerminalId: terminal.id,
          },
        },
      };
    });

    return terminal.id;
  },

  removeTerminal: (terminalId: string) => {
    invoke('close_terminal', { terminalId }).catch(console.error);

    const state = get();
    const worktree = state.selectedWorktree;
    if (!worktree) return;

    set((state) => {
      const newTerminals = state.currentTerminals.filter((t) => t.id !== terminalId);
      const newActiveId = state.currentActiveTerminalId === terminalId
        ? newTerminals[newTerminals.length - 1]?.id || null
        : state.currentActiveTerminalId;

      return {
        currentTerminals: newTerminals,
        currentActiveTerminalId: newActiveId,
        terminalsByWorktree: {
          ...state.terminalsByWorktree,
          [worktree.path]: {
            terminals: newTerminals,
            activeTerminalId: newActiveId,
          },
        },
      };
    });
  },

  setActiveTerminal: (terminalId: string) => {
    const state = get();
    const worktree = state.selectedWorktree;
    if (!worktree) return;

    set((state) => ({
      currentActiveTerminalId: terminalId,
      terminalsByWorktree: {
        ...state.terminalsByWorktree,
        [worktree.path]: {
          ...state.terminalsByWorktree[worktree.path],
          activeTerminalId: terminalId,
        },
      },
    }));
  },

  toggleRepoCollapsed: (path: string) => {
    set((state) => {
      const newCollapsed = new Set(state.collapsedRepos);
      if (newCollapsed.has(path)) {
        newCollapsed.delete(path);
      } else {
        newCollapsed.add(path);
      }
      return { collapsedRepos: newCollapsed };
    });
  },

  setThemeMode: async (mode: ThemeMode) => {
    setGlobalThemeMode(mode);
    try {
      const store = await load(STORE_PATH, { autoSave: true, defaults: {} });
      await store.set('themeMode', mode);
      await store.save();
    } catch (e) {
      console.error('Failed to save theme mode:', e);
    }
  },

  toggleSettings: () => {
    set((state) => ({ settingsOpen: !state.settingsOpen }));
  },

  setCodeReviewOpen: (open: boolean) => {
    set({ codeReviewOpen: open });
  },

  toggleCodeReview: () => {
    set((state) => ({ codeReviewOpen: !state.codeReviewOpen }));
  },

  setDiffOverlayOpen: (open: boolean) => {
    set({ diffOverlayOpen: open });
  },

  toggleDiffOverlay: () => {
    set((state) => ({ diffOverlayOpen: !state.diffOverlayOpen }));
  },

  setDiffViewMode: (mode: DiffViewMode) => {
    set({ diffViewMode: mode });
  },

  setGitFileDiffPreview: (preview) => {
    set({ gitFileDiffPreview: preview });
  },

  toggleDiffViewMode: () => {
    set((state) => ({ diffViewMode: state.diffViewMode === 'overlay' ? 'sidebar' : 'overlay' }));
  },

  createWorktreeAuto: async (repoPath: string) => {
    try {
      const worktree = await invoke<WorktreeInfo>('create_worktree_auto', { repoPath });
      await get().refreshWorktrees(repoPath);
      return worktree;
    } catch (e) {
      console.error('Failed to create worktree:', e);
      throw e;
    }
  },

  deleteWorktree: async (repoPath: string, worktreeName: string) => {
    try {
      await invoke('delete_worktree', { repoPath, worktreeName, force: true });
      await get().refreshWorktrees(repoPath);
    } catch (e) {
      console.error('Failed to delete worktree:', e);
      throw e;
    }
  },

  setPRStatusBatch: (batch: Record<string, Record<string, PRStatus>>) => {
    set((state) => ({
      prStatusByBranch: { ...state.prStatusByBranch, ...batch },
    }));
  },

  setPRDataCache: (repoPath: string, prNumber: number, data: { checksResult?: PRChecksResult | null; prDetails?: PRDetailedInfo | null }) => {
    const cacheKey = `${repoPath}:${prNumber}`;
    set((state) => {
      const existing = state.prDataCache[cacheKey] || { checksResult: null, prDetails: null, lastUpdated: 0 };
      return {
        prDataCache: {
          ...state.prDataCache,
          [cacheKey]: {
            checksResult: data.checksResult !== undefined ? data.checksResult : existing.checksResult,
            prDetails: data.prDetails !== undefined ? data.prDetails : existing.prDetails,
            lastUpdated: Date.now(),
          },
        },
      };
    });
  },

  getPRDataCache: (repoPath: string, prNumber: number) => {
    const cacheKey = `${repoPath}:${prNumber}`;
    const cached = get().prDataCache[cacheKey];
    if (!cached) return null;
    
    const CACHE_TTL_MS = 5 * 60 * 1000;
    if (Date.now() - cached.lastUpdated > CACHE_TTL_MS) return null;
    
    return cached;
  },

  clearPRDataCacheForRepo: (repoPath: string) => {
    set((state) => {
      const prefix = `${repoPath}:`;
      const newCache = Object.fromEntries(
        Object.entries(state.prDataCache).filter(([key]) => !key.startsWith(prefix))
      );
      return { prDataCache: newCache };
    });
  },

  setPollingInterval: (intervalMs: number) => {
    set((state) => ({
      githubSettings: { ...state.githubSettings, pollingIntervalMs: intervalMs },
    }));
  },

  checkGitHubCli: async () => {
    try {
      const available = await invoke<boolean>('check_gh_cli');
      let user: string | null = null;
      
      if (available) {
        try {
          user = await invoke<string>('check_gh_auth');
        } catch {
          user = null;
        }
      }
      
      set((state) => ({
        githubSettings: {
          ...state.githubSettings,
          ghCliAvailable: available,
          ghAuthUser: user,
        },
      }));
    } catch (e) {
      console.error('Failed to check GitHub CLI:', e);
      set((state) => ({
        githubSettings: {
          ...state.githubSettings,
          ghCliAvailable: false,
          ghAuthUser: null,
        },
      }));
    }
  },

  refreshProcessStatuses: async () => {},

  getProcessStatus: (worktreePath: string): ProcessStatus => {
    return get().processStatusByPath[worktreePath] || 'none';
  },

  setDefaultAIAgent: async (agent: AIAgent) => {
    set({ defaultAIAgent: agent });
    try {
      const store = await load(STORE_PATH, { autoSave: true, defaults: {} });
      await store.set('defaultAIAgent', agent);
      await store.save();
    } catch (e) {
      console.error('Failed to save default AI agent:', e);
    }
  },

  setAppMode: async (mode: AppMode) => {
    set({ appMode: mode });
    await saveAppMode(mode);
  },

  connectProvider: async (provider: ProviderKey, scopes: string[] = []) => {
    set((state) => ({
      integrations: {
        ...state.integrations,
        [provider]: {
          ...state.integrations[provider],
          status: 'authorizing',
          lastError: null,
        },
      },
    }));

    try {
      const oauthStart = await invoke<OAuthStartResult>('oauth_start', { provider, scopes });
      set((state) => {
        const oauthPendingByProvider = {
          ...state.oauthPendingByProvider,
          [provider]: oauthStart,
        };
        return { oauthPendingByProvider };
      });

      return oauthStart;
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      set((state) => {
        const integrations = {
          ...state.integrations,
          [provider]: {
            ...state.integrations[provider],
            status: 'error',
            lastError: message,
          },
        };
        const oauthPendingByProvider = {
          ...state.oauthPendingByProvider,
          [provider]: null,
        };
        saveIntegrationsMetadata(integrations, state.syncStatus);
        return { integrations, oauthPendingByProvider };
      });
      return null;
    }
  },

  completeProviderOAuth: async (provider: ProviderKey, callbackUrlOrCode: string) => {
    const input = callbackUrlOrCode.trim();
    if (!input) return false;

    try {
      const metadata = await invoke<ConnectionState>('oauth_complete', {
        provider,
        callbackUrlOrCode: input,
      });

      set((state) => {
        const integrations = {
          ...state.integrations,
          [provider]: {
            ...state.integrations[provider],
            ...metadata,
            provider,
            status: 'connected',
            lastError: null,
          },
        };
        const oauthPendingByProvider = {
          ...state.oauthPendingByProvider,
          [provider]: null,
        };
        saveIntegrationsMetadata(integrations, state.syncStatus);
        return { integrations, oauthPendingByProvider };
      });
      return true;
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      set((state) => {
        const integrations = {
          ...state.integrations,
          [provider]: {
            ...state.integrations[provider],
            status: 'error',
            lastError: message,
          },
        };
        const oauthPendingByProvider = {
          ...state.oauthPendingByProvider,
          [provider]: null,
        };
        saveIntegrationsMetadata(integrations, state.syncStatus);
        return { integrations, oauthPendingByProvider };
      });
      return false;
    }
  },

  disconnectProvider: async (provider: ProviderKey) => {
    try {
      await invoke('provider_disconnect', { provider });
    } catch (e) {
      console.error(`Failed to disconnect provider ${provider}:`, e);
    }

    const operationsItems = await loadOperationsItems();

    set((state) => {
      const integrations = {
        ...state.integrations,
        [provider]: defaultConnectionState(provider),
      };
      const syncStatus = {
        ...state.syncStatus,
        [provider]: defaultSyncState(provider),
      };
      const oauthPendingByProvider = {
        ...state.oauthPendingByProvider,
        [provider]: null,
      };
      saveIntegrationsMetadata(integrations, syncStatus);
      return { integrations, syncStatus, oauthPendingByProvider, operationsItems };
    });
  },

  refreshProvider: async (provider: ProviderKey) => {
    set((state) => ({
      syncStatus: {
        ...state.syncStatus,
        [provider]: {
          ...state.syncStatus[provider],
          status: 'syncing',
          lastError: null,
        },
      },
    }));

    try {
      const existingCursor = get().syncStatus[provider]?.cursor ?? null;
      const syncResult = await invoke<ProviderSyncResult>('provider_sync', {
        provider,
        cursor: existingCursor,
      });
      const items = await loadOperationsItems();

      set((state) => {
        const syncStatus = {
          ...state.syncStatus,
          [provider]: {
            ...state.syncStatus[provider],
            status: 'idle',
            cursor: syncResult.cursor,
            lastSyncedAt: syncResult.syncedAt,
            lastError: null,
          },
        };
        saveIntegrationsMetadata(state.integrations, syncStatus);
        return {
          syncStatus,
          operationsItems: items,
        };
      });
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      const missingConnection = message.includes("is not connected");
      set((state) => {
        const syncStatus = {
          ...state.syncStatus,
          [provider]: {
            ...state.syncStatus[provider],
            status: 'error',
            lastError: message,
          },
        };
        const integrations = missingConnection
          ? {
              ...state.integrations,
              [provider]: {
                ...state.integrations[provider],
                status: 'disconnected',
                connectedAccountId: null,
                lastError: message,
              },
            }
          : state.integrations;
        saveIntegrationsMetadata(integrations, syncStatus);
        return { syncStatus, integrations };
      });
    }
  },

  refreshAllProviders: async () => {
    const providers = (Object.keys(get().integrations) as ProviderKey[]).filter(
      (provider) => get().integrations[provider].status === 'connected'
    );
    await Promise.all(providers.map((provider) => get().refreshProvider(provider)));
  },

  refreshOperationsItems: async () => {
    const operationsItems = await loadOperationsItems();
    set({ operationsItems });
  },

  updateWorktreeDiffStats: (stats) => {
    const statsMap = new Map(stats.map(s => [s.path, s.diff_stats]));
    set((state) => ({
      repositories: state.repositories.map((repo) => ({
        ...repo,
        worktrees: repo.worktrees.map((wt) => {
          if (statsMap.has(wt.path)) {
            return { ...wt, diff_stats: statsMap.get(wt.path) ?? undefined };
          }
          return wt;
        }),
      })),
    }));
  },

  toggleAddressedComment: (repoPath: string, prNumber: number, commentId: string) => {
    const cacheKey = `${repoPath}:${prNumber}`;
    set((state) => {
      const existing = state.addressedComments[cacheKey] || new Set<string>();
      const next = new Set(existing);
      if (next.has(commentId)) {
        next.delete(commentId);
      } else {
        next.add(commentId);
      }
      const updated = {
        ...state.addressedComments,
        [cacheKey]: next,
      };
      saveAddressedComments(updated);
      return { addressedComments: updated };
    });
  },

  isCommentAddressed: (repoPath: string, prNumber: number, commentId: string) => {
    const cacheKey = `${repoPath}:${prNumber}`;
    return get().addressedComments[cacheKey]?.has(commentId) ?? false;
  },

  getAddressedCount: (repoPath: string, prNumber: number) => {
    const cacheKey = `${repoPath}:${prNumber}`;
    return get().addressedComments[cacheKey]?.size ?? 0;
  },

  clearAddressedComments: (repoPath: string, prNumber: number) => {
    const cacheKey = `${repoPath}:${prNumber}`;
    set((state) => {
      const { [cacheKey]: _, ...rest } = state.addressedComments;
      saveAddressedComments(rest);
      return { addressedComments: rest };
    });
  },
}));
