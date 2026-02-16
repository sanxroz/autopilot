import { LoaderCircle, RefreshCcw } from "lucide-react";
import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  ConnectionState,
  OAuthStartResult,
  ProviderKey,
  ProviderSyncState,
} from "../../types/integrations";
import { cn } from "../../utils/cn";

interface ConnectionCenterProps {
  integrations: Record<ProviderKey, ConnectionState>;
  oauthPendingByProvider: Record<ProviderKey, OAuthStartResult | null>;
  syncStatus: Record<ProviderKey, ProviderSyncState>;
  connectProvider: (provider: ProviderKey, scopes?: string[]) => Promise<OAuthStartResult | null>;
  completeProviderOAuth: (provider: ProviderKey, callbackUrlOrCode: string) => Promise<boolean>;
  disconnectProvider: (provider: ProviderKey) => Promise<void>;
  refreshProvider: (provider: ProviderKey) => Promise<void>;
}

const PROVIDER_LABELS: Record<ProviderKey, string> = {
  google: "Google",
  slack: "Slack",
  linear: "Linear",
  github_ops: "GitHub",
};

const RECOMMENDED_SCOPES: Record<ProviderKey, string[]> = {
  google: [
    "https://www.googleapis.com/auth/calendar.events",
    "https://www.googleapis.com/auth/gmail.modify",
    "https://www.googleapis.com/auth/gmail.send",
    "https://www.googleapis.com/auth/meetings.space.readonly",
  ],
  slack: [
    "channels:read",
    "channels:history",
    "groups:read",
    "groups:history",
    "im:read",
    "im:history",
    "mpim:read",
    "mpim:history",
    "users:read",
    "chat:write",
    "reactions:write",
  ],
  linear: ["read", "write"],
  github_ops: ["repo", "notifications", "read:user"],
};

type PendingAction = "connect" | "disconnect" | "refresh" | null;

export function ConnectionCenter({
  integrations,
  oauthPendingByProvider,
  syncStatus,
  connectProvider,
  completeProviderOAuth,
  disconnectProvider,
  refreshProvider,
}: ConnectionCenterProps) {
  const [pending, setPending] = useState<Record<ProviderKey, PendingAction>>({
    google: null,
    slack: null,
    linear: null,
    github_ops: null,
  });
  const [callbackInputByProvider, setCallbackInputByProvider] = useState<Record<ProviderKey, string>>({
    google: "",
    slack: "",
    linear: "",
    github_ops: "",
  });

  async function runPendingAction(provider: ProviderKey, action: PendingAction, fn: () => Promise<void>) {
    if (!action) return;
    setPending((state) => ({ ...state, [provider]: action }));
    try {
      await fn();
    } finally {
      setPending((state) => ({ ...state, [provider]: null }));
    }
  }

  async function handleConnect(provider: ProviderKey) {
    await runPendingAction(provider, "connect", async () => {
      const startResult = await connectProvider(provider, RECOMMENDED_SCOPES[provider]);
      if (startResult?.authorizationUrl) {
        await openUrl(startResult.authorizationUrl);
      }
    });
  }

  async function handleComplete(provider: ProviderKey) {
    const callbackUrlOrCode = callbackInputByProvider[provider]?.trim() ?? "";
    if (!callbackUrlOrCode) return;

    await runPendingAction(provider, "connect", async () => {
      const success = await completeProviderOAuth(provider, callbackUrlOrCode);
      if (success) {
        setCallbackInputByProvider((state) => ({ ...state, [provider]: "" }));
      }
    });
  }

  return (
    <section className="rounded-xl border border-border bg-secondary p-3">
      <div className="flex items-center justify-between mb-2">
        <h3 className="text-sm font-medium text-primary">Connection Center</h3>
      </div>
      <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
        {(Object.keys(PROVIDER_LABELS) as ProviderKey[]).map((provider) => {
          const connection = integrations[provider];
          const pendingOAuth = oauthPendingByProvider[provider];
          const sync = syncStatus[provider];
          const isBusy = pending[provider] !== null || sync.status === "syncing";
          const canRefresh = connection.status === "connected";
          const scopeHealth =
            connection.status === "connected"
              ? connection.scopes.length > 0
                ? "Scopes OK"
                : "Scopes missing"
              : "Disconnected";

          return (
            <article
              key={provider}
              className="rounded-lg border border-border bg-primary px-3 py-2.5"
            >
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0">
                  <div className="text-sm font-medium text-primary">{PROVIDER_LABELS[provider]}</div>
                  <div className="text-xs text-tertiary">
                    {connection.connectedAccountId
                      ? `Connected as ${connection.connectedAccountId}`
                      : "No account connected"}
                  </div>
                </div>
                <span
                  className={cn(
                    "text-[10px] px-1.5 py-0.5 rounded uppercase tracking-wide",
                    connection.status === "connected" && "bg-semantic-success-muted text-semantic-success",
                    connection.status === "error" && "bg-semantic-error-muted text-semantic-error",
                    connection.status === "authorizing" && "bg-semantic-warning-muted text-semantic-warning",
                    connection.status === "disconnected" && "bg-tertiary text-tertiary",
                  )}
                >
                  {connection.status}
                </span>
              </div>

              <div className="mt-2 text-[11px] text-secondary">
                <div>Scope health: {scopeHealth}</div>
                <div>
                  Last sync: {sync.lastSyncedAt ? new Date(sync.lastSyncedAt).toLocaleString() : "Never"}
                </div>
                {connection.lastError && <div className="text-semantic-error mt-1">{connection.lastError}</div>}
                {sync.lastError && <div className="text-semantic-error mt-1">{sync.lastError}</div>}
              </div>

              <div className="mt-2 flex items-center gap-1.5">
                {connection.status !== "connected" ? (
                  <button
                    onClick={() => void handleConnect(provider)}
                    disabled={isBusy}
                    className="px-2 py-1 rounded-md text-xs bg-accent-primary text-bg-primary hover:bg-accent-hover disabled:opacity-60"
                  >
                    {pending[provider] === "connect" ? "Connecting..." : "Connect"}
                  </button>
                ) : (
                  <button
                    onClick={() =>
                      void runPendingAction(provider, "disconnect", async () => {
                        await disconnectProvider(provider);
                      })
                    }
                    disabled={isBusy}
                    className="px-2 py-1 rounded-md text-xs bg-tertiary text-secondary hover:bg-hover hover:text-primary disabled:opacity-60"
                  >
                    {pending[provider] === "disconnect" ? "Disconnecting..." : "Disconnect"}
                  </button>
                )}

                <button
                  onClick={() =>
                    void runPendingAction(provider, "refresh", async () => {
                      await refreshProvider(provider);
                    })
                  }
                  disabled={isBusy || !canRefresh}
                  className="px-2 py-1 rounded-md text-xs bg-tertiary text-secondary hover:bg-hover hover:text-primary disabled:opacity-60 inline-flex items-center gap-1"
                >
                  {isBusy ? (
                    <LoaderCircle className="w-3 h-3 animate-spin" />
                  ) : (
                    <RefreshCcw className="w-3 h-3" />
                  )}
                  Refresh
                </button>
              </div>

              {connection.status === "authorizing" && pendingOAuth && (
                <div className="mt-2.5 space-y-1.5">
                  <p className="text-[11px] text-tertiary">
                    Paste callback URL or auth code to complete OAuth.
                  </p>
                  <input
                    value={callbackInputByProvider[provider]}
                    onChange={(e) => {
                      const value = e.currentTarget.value;
                      setCallbackInputByProvider((state) => ({
                        ...state,
                        [provider]: value,
                      }));
                    }}
                    placeholder={pendingOAuth.callbackScheme}
                    className="w-full px-2 py-1.5 rounded-md bg-secondary border border-border text-xs text-primary"
                  />
                  <button
                    onClick={() => void handleComplete(provider)}
                    disabled={isBusy || callbackInputByProvider[provider].trim().length === 0}
                    className="px-2 py-1 rounded-md text-xs bg-accent-primary text-bg-primary hover:bg-accent-hover disabled:opacity-60"
                  >
                    Complete
                  </button>
                </div>
              )}
            </article>
          );
        })}
      </div>
    </section>
  );
}
