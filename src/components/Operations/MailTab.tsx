import type { WorkItem, WorkItemAction } from "../../types/integrations";
import { WorkItemList } from "./WorkItemList";

interface MailTabProps {
  items: WorkItem[];
  onAction: (action: WorkItemAction) => Promise<void>;
}

export function MailTab({ items, onAction }: MailTabProps) {
  return (
    <WorkItemList
      items={items}
      onAction={onAction}
      emptyMessage="No mail items available."
    />
  );
}
