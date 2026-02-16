import type { WorkItem, WorkItemAction } from "../../types/integrations";
import { WorkItemList } from "./WorkItemList";

interface TasksTabProps {
  items: WorkItem[];
  onAction: (action: WorkItemAction) => Promise<void>;
}

export function TasksTab({ items, onAction }: TasksTabProps) {
  return (
    <WorkItemList
      items={items}
      onAction={onAction}
      emptyMessage="No task items from Linear or GitHub."
    />
  );
}
