import type { WorkItem, WorkItemAction } from "../../types/integrations";
import { WorkItemList } from "./WorkItemList";

interface CalendarTabProps {
  items: WorkItem[];
  onAction: (action: WorkItemAction) => Promise<void>;
}

export function CalendarTab({ items, onAction }: CalendarTabProps) {
  return (
    <WorkItemList
      items={items}
      onAction={onAction}
      emptyMessage="No calendar events were synced yet."
    />
  );
}
