import type { WorkItem, WorkItemAction } from "../../types/integrations";
import { WorkItemList } from "./WorkItemList";

interface MeetingsTabProps {
  items: WorkItem[];
  onAction: (action: WorkItemAction) => Promise<void>;
}

export function MeetingsTab({ items, onAction }: MeetingsTabProps) {
  return (
    <WorkItemList
      items={items}
      onAction={onAction}
      emptyMessage="No meeting artifacts are available yet."
    />
  );
}
