import { useEffect, useRef, useState } from "react";
import { Navbar } from "./components/Navbar";
import { Sidebar } from "./components/Sidebar";
import { TerminalGrid } from "./components/TerminalGrid";
import { RightPanel } from "./components/RightPanel";
import { DiffOverlay } from "./components/DiffOverlay";
import { GitFileDiffOverlay } from "./components/GitFileDiffOverlay";
import { SettingsPanel } from "./components/SettingsPanel";
import { CommandMenu } from "./components/CommandMenu";
import { UpdateNotification } from "./components/UpdateNotification";
import { OperationsHub } from "./components/Operations/OperationsHub";
import { AgentHub } from "./components/Agent/AgentHub";
import { Toaster } from "sonner";
import { getCurrent, onOpenUrl } from "@tauri-apps/plugin-deep-link";
import { useAppStore } from "./store";
import { usePRStatusPolling } from "./hooks/usePRStatus";
import { useGitWatcher } from "./hooks/useGitWatcher";
import { useUpdater } from "./hooks/useUpdater";
import { useDiffStatsLoader } from "./hooks/useDiffStats";
import type { ProviderKey } from "./types/integrations";

function App() {
  const initialize = useAppStore((state) => state.initialize);
  const isInitialized = useAppStore((state) => state.isInitialized);
  const selectedWorktree = useAppStore((state) => state.selectedWorktree);
  const codeReviewOpen = useAppStore((state) => state.codeReviewOpen);
  const setCodeReviewOpen = useAppStore((state) => state.setCodeReviewOpen);
  const diffOverlayOpen = useAppStore((state) => state.diffOverlayOpen);
  const setDiffOverlayOpen = useAppStore((state) => state.setDiffOverlayOpen);
  const diffViewMode = useAppStore((state) => state.diffViewMode);
  const settingsOpen = useAppStore((state) => state.settingsOpen);
  const toggleSettings = useAppStore((state) => state.toggleSettings);
  const appMode = useAppStore((state) => state.appMode);
  const oauthPendingByProvider = useAppStore((state) => state.oauthPendingByProvider);
  const completeProviderOAuth = useAppStore((state) => state.completeProviderOAuth);
  const [commandMenuOpen, setCommandMenuOpen] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [startupTasksEnabled, setStartupTasksEnabled] = useState(false);
  const codingStartupTasksEnabled = startupTasksEnabled && appMode === "coding";
  const pendingOAuthRef = useRef(oauthPendingByProvider);
  const handledCallbackUrlsRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    pendingOAuthRef.current = oauthPendingByProvider;
  }, [oauthPendingByProvider]);

  useEffect(() => {
    initialize();
  }, [initialize]);

  useEffect(() => {
    if (!isInitialized) return;

    const timer = setTimeout(() => {
      setStartupTasksEnabled(true);
    }, 500);

    return () => clearTimeout(timer);
  }, [isInitialized]);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "p") {
        e.preventDefault();
        setCommandMenuOpen((prev) => !prev);
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;

    const processUrls = (urls: string[]) => {
      const pendingOAuth = pendingOAuthRef.current;
      const providers = Object.keys(pendingOAuth) as ProviderKey[];
      for (const url of urls) {
        const callback = url.trim();
        if (!callback) continue;
        if (handledCallbackUrlsRef.current.has(callback)) continue;

        const providerFromUrl = providers.find((provider) => {
          const pending = pendingOAuth[provider];
          if (!pending) return false;
          const callbackScheme = pending.callbackScheme.trim();
          return callbackScheme.length > 0 && callback.startsWith(callbackScheme);
        });
        const provider = providerFromUrl;

        if (provider && pendingOAuth[provider]) {
          handledCallbackUrlsRef.current.add(callback);
          void completeProviderOAuth(provider, callback);
        }
      }
    };

    const attach = async () => {
      try {
        const current = await getCurrent();
        if (current?.length) {
          processUrls(current);
        }

        unlisten = await onOpenUrl((urls: string[]) => {
          processUrls(urls);
        });

        if (disposed && unlisten) {
          unlisten();
          unlisten = null;
        }
      } catch (e) {
        console.error("Failed to register deep-link listener:", e);
      }
    };

    void attach();

    return () => {
      disposed = true;
      if (unlisten) {
        unlisten();
      }
    };
  }, [completeProviderOAuth]);

  usePRStatusPolling(codingStartupTasksEnabled);
  useGitWatcher(codingStartupTasksEnabled);
  useDiffStatsLoader(codingStartupTasksEnabled);

  const {
    status: updateStatus,
    updateInfo,
    downloadProgress,
    error: updateError,
    downloadAndInstall,
    restart,
    dismissUpdate,
    checkForUpdates,
  } = useUpdater();

  const [updateModalOpen, setUpdateModalOpen] = useState(false);

  useEffect(() => {
    if (updateStatus === "available") {
      setUpdateModalOpen(true);
    }
  }, [updateStatus]);

  return (
    <div className="h-dvh overflow-hidden rounded-lg flex flex-col bg-transparent">
      <div className="overflow-hidden flex h-full bg-primary text-primary ring-1 ring-inset ring-border-subtle">
        {appMode === "coding" ? (
          <>
            <Sidebar isOpen={sidebarOpen} />
            <div className="flex flex-col flex-1 overflow-hidden relative">
              <Navbar sidebarOpen={sidebarOpen} onToggleSidebar={() => setSidebarOpen(!sidebarOpen)} />
              <TerminalGrid />
              {diffOverlayOpen && diffViewMode === 'overlay' && (
                <DiffOverlay
                  worktreePath={selectedWorktree?.path ?? null}
                  onClose={() => setDiffOverlayOpen(false)}
                />
              )}
              <GitFileDiffOverlay />
            </div>
            {codeReviewOpen && (
              <RightPanel
                worktreePath={selectedWorktree?.path ?? null}
                onClose={() => setCodeReviewOpen(false)}
              />
            )}
          </>
        ) : appMode === "operations" ? (
          <div className="flex flex-col flex-1 overflow-hidden relative">
            <Navbar sidebarOpen={false} onToggleSidebar={() => undefined} showCodingControls={false} />
            <OperationsHub />
          </div>
        ) : (
          <div className="flex flex-col flex-1 overflow-hidden relative">
            <Navbar sidebarOpen={false} onToggleSidebar={() => undefined} showCodingControls={false} />
            <AgentHub />
          </div>
        )}
      </div>

      {settingsOpen && <SettingsPanel onClose={toggleSettings} />}

      <CommandMenu open={commandMenuOpen} onOpenChange={setCommandMenuOpen} />

      <UpdateNotification
        open={updateModalOpen}
        onOpenChange={setUpdateModalOpen}
        updateInfo={updateInfo}
        downloadProgress={downloadProgress}
        status={updateStatus}
        error={updateError}
        onUpdate={downloadAndInstall}
        onLater={dismissUpdate}
        onRestart={restart}
        onRetry={checkForUpdates}
      />

      <Toaster position="bottom-right" theme="system" />
    </div>
  );
}

export default App;
