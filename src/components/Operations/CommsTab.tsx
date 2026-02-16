import type { WorkItem, WorkItemAction } from "../../types/integrations";
import { WorkItemList } from "./WorkItemList";

interface CommsTabProps {
  items: WorkItem[];
  onAction: (action: WorkItemAction) => Promise<void>;
}

export function CommsTab({ items, onAction }: CommsTabProps) {
  return (
    <WorkItemList
      items={items}
      onAction={onAction}
      emptyMessage="No Slack messages or mentions were synced."
    />
  );
}
