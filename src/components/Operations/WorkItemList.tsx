import { Clock3, ExternalLink } from "lucide-react";
import { useMemo } from "react";
import type { WorkItem, WorkItemAction } from "../../types/integrations";
import { cn } from "../../utils/cn";

interface WorkItemListProps {
  items: WorkItem[];
  emptyMessage: string;
  onAction: (action: WorkItemAction) => Promise<void>;
}

const URGENCY_WEIGHT: Record<WorkItem["urgency"], number> = {
  critical: 0,
  high: 1,
  medium: 2,
  low: 3,
};

function getSortTime(item: WorkItem): number {
  const source = item.dueAt ?? item.startAt;
  return source ? Date.parse(source) : Number.POSITIVE_INFINITY;
}

export function WorkItemList({ items, emptyMessage, onAction }: WorkItemListProps) {
  const sortedItems = useMemo(
    () =>
      [...items].sort((a, b) => {
        const urgencyDelta = URGENCY_WEIGHT[a.urgency] - URGENCY_WEIGHT[b.urgency];
        if (urgencyDelta !== 0) return urgencyDelta;
        return getSortTime(a) - getSortTime(b);
      }),
    [items]
  );

  if (sortedItems.length === 0) {
    return (
      <div className="h-full flex items-center justify-center rounded-lg border border-dashed border-border p-8 text-sm text-tertiary">
        {emptyMessage}
      </div>
    );
  }

  return (
    <div className="h-full overflow-y-auto space-y-2 pr-1">
      {sortedItems.map((item) => (
        <article
          key={item.id}
          className="rounded-lg border border-border bg-secondary px-3 py-2.5 space-y-2"
        >
          <div className="flex items-start gap-2">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <h4 className="text-sm font-medium text-primary truncate">{item.title}</h4>
                <span className="text-[10px] px-1.5 py-0.5 rounded bg-tertiary text-tertiary uppercase tracking-wide">
                  {item.provider}
                </span>
                <span
                  className={cn(
                    "text-[10px] px-1.5 py-0.5 rounded uppercase tracking-wide",
                    item.urgency === "critical" && "bg-semantic-error-muted text-semantic-error",
                    item.urgency === "high" && "bg-semantic-warning-muted text-semantic-warning",
                    item.urgency === "medium" && "bg-hover text-secondary",
                    item.urgency === "low" && "bg-tertiary text-tertiary",
                  )}
                >
                  {item.urgency}
                </span>
              </div>
              {item.summary && <p className="mt-1 text-xs text-secondary line-clamp-2">{item.summary}</p>}
            </div>
            {item.actionUrl && (
              <a
                href={item.actionUrl}
                target="_blank"
                rel="noopener noreferrer"
                className="p-1 text-tertiary hover:text-primary hover:bg-hover rounded"
                aria-label="Open source item"
              >
                <ExternalLink className="w-3.5 h-3.5" />
              </a>
            )}
          </div>

          {(item.startAt || item.dueAt) && (
            <div className="flex items-center gap-1 text-[11px] text-tertiary">
              <Clock3 className="w-3 h-3" />
              <span>
                {item.dueAt ? `Due ${new Date(item.dueAt).toLocaleString()}` : `Starts ${new Date(item.startAt as string).toLocaleString()}`}
              </span>
            </div>
          )}

          {item.actions.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {item.actions.map((action) => (
                <button
                  key={action.id}
                  onClick={() => void onAction(action)}
                  className="px-2 py-1 rounded-md text-xs bg-tertiary text-secondary hover:text-primary hover:bg-hover transition-colors"
                >
                  {action.label}
                </button>
              ))}
            </div>
          )}
        </article>
      ))}
    </div>
  );
}
