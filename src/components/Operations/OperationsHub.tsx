import { invoke } from "@tauri-apps/api/core";
import { RefreshCcw } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useAppStore } from "../../store";
import type { WorkItemAction, WorkItemCategory } from "../../types/integrations";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "../ui/segmented-control";
import { CalendarTab } from "./CalendarTab";
import { CommsTab } from "./CommsTab";
import { ConnectionCenter } from "./ConnectionCenter";
import { InboxTab } from "./InboxTab";
import { MailTab } from "./MailTab";
import { MeetingsTab } from "./MeetingsTab";
import { TasksTab } from "./TasksTab";

const TABS: Array<{ id: WorkItemCategory; label: string }> = [
  { id: "inbox", label: "Inbox" },
  { id: "calendar", label: "Calendar" },
  { id: "mail", label: "Mail" },
  { id: "tasks", label: "Tasks" },
  { id: "comms", label: "Comms" },
  { id: "meetings", label: "Meetings" },
];

export function OperationsHub() {
  const integrations = useAppStore((state) => state.integrations);
  const oauthPendingByProvider = useAppStore((state) => state.oauthPendingByProvider);
  const operationsItems = useAppStore((state) => state.operationsItems);
  const syncStatus = useAppStore((state) => state.syncStatus);
  const connectProvider = useAppStore((state) => state.connectProvider);
  const completeProviderOAuth = useAppStore((state) => state.completeProviderOAuth);
  const disconnectProvider = useAppStore((state) => state.disconnectProvider);
  const refreshProvider = useAppStore((state) => state.refreshProvider);
  const refreshAllProviders = useAppStore((state) => state.refreshAllProviders);
  const refreshOperationsItems = useAppStore((state) => state.refreshOperationsItems);
  const [activeTab, setActiveTab] = useState<WorkItemCategory>("inbox");
  const [isRefreshingAll, setIsRefreshingAll] = useState(false);
  const hydratedRef = useRef(false);

  useEffect(() => {
    if (hydratedRef.current) {
      return;
    }

    hydratedRef.current = true;
    const timer = setTimeout(() => {
      void refreshOperationsItems();
      void refreshAllProviders();
    }, 250);

    return () => {
      clearTimeout(timer);
    };
  }, [refreshAllProviders, refreshOperationsItems]);

  const itemsByCategory = useMemo(() => {
    const grouped: Record<WorkItemCategory, typeof operationsItems> = {
      inbox: [],
      calendar: [],
      mail: [],
      tasks: [],
      comms: [],
      meetings: [],
    };

    for (const item of operationsItems) {
      const category = item.category as WorkItemCategory;
      if (category in grouped) {
        grouped[category].push(item);
      }
    }

    return grouped;
  }, [operationsItems]);

  async function handleAction(action: WorkItemAction) {
    try {
      await invoke("provider_action", {
        provider: action.provider,
        action: action.action,
        payload: action.payload ?? {},
      });
      await refreshProvider(action.provider);
    } catch (e) {
      console.error("Failed to run provider action:", e);
    }
  }

  async function handleRefreshAll() {
    setIsRefreshingAll(true);
    try {
      await refreshAllProviders();
    } finally {
      setIsRefreshingAll(false);
    }
  }

  return (
    <div className="h-full overflow-hidden p-3 md:p-4 flex flex-col gap-3">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-sm font-semibold text-primary">Operations</h2>
          <p className="text-xs text-tertiary">
            Unified inbox and provider workflows across calendar, mail, tasks, comms, and meetings.
          </p>
        </div>
        <button
          onClick={() => void handleRefreshAll()}
          disabled={isRefreshingAll}
          className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-md text-xs bg-tertiary text-secondary hover:bg-hover hover:text-primary disabled:opacity-60"
        >
          <RefreshCcw className={isRefreshingAll ? "w-3.5 h-3.5 animate-spin" : "w-3.5 h-3.5"} />
          Refresh all
        </button>
      </div>

      <ConnectionCenter
        integrations={integrations}
        oauthPendingByProvider={oauthPendingByProvider}
        syncStatus={syncStatus}
        connectProvider={connectProvider}
        completeProviderOAuth={completeProviderOAuth}
        disconnectProvider={disconnectProvider}
        refreshProvider={refreshProvider}
      />

      <Tabs
        value={activeTab}
        onValueChange={(value) => setActiveTab(value as WorkItemCategory)}
        className="flex-1 min-h-0"
      >
        <TabsList className="w-full justify-start overflow-x-auto bg-tertiary">
          {TABS.map((tab) => (
            <TabsTrigger key={tab.id} value={tab.id} className="px-3">
              {tab.label}
            </TabsTrigger>
          ))}
        </TabsList>

        <TabsContent value="inbox" className="h-full pt-2">
          <InboxTab items={itemsByCategory.inbox} onAction={handleAction} />
        </TabsContent>
        <TabsContent value="calendar" className="h-full pt-2">
          <CalendarTab items={itemsByCategory.calendar} onAction={handleAction} />
        </TabsContent>
        <TabsContent value="mail" className="h-full pt-2">
          <MailTab items={itemsByCategory.mail} onAction={handleAction} />
        </TabsContent>
        <TabsContent value="tasks" className="h-full pt-2">
          <TasksTab items={itemsByCategory.tasks} onAction={handleAction} />
        </TabsContent>
        <TabsContent value="comms" className="h-full pt-2">
          <CommsTab items={itemsByCategory.comms} onAction={handleAction} />
        </TabsContent>
        <TabsContent value="meetings" className="h-full pt-2">
          <MeetingsTab items={itemsByCategory.meetings} onAction={handleAction} />
        </TabsContent>
      </Tabs>
    </div>
  );
}
