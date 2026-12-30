import { Button } from "@cloudiful/ui/controls";
import { EmptyState, LoadingState } from "@cloudiful/ui/feedback";
import { ChevronRight, RotateCcw } from "lucide-react";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { cn } from "@/lib/utils";
import type { TaskItemResponse, TaskResponse } from "@/services/api";

import { QueueDiagnosePanel } from "./queue-diagnose-panel";
import { QueueItemDetails, QueueItemStatus, itemTitle } from "./queue-item-details";
import { failureStageLabel } from "./queue-helpers";
import { QueueProgressDialog } from "./queue-progress-dialog";
import { QueueTimingCell } from "./queue-timing";
import { taskItemStatusLabel, useTaskItems, useRetryBlocked } from "./use-task-items";

const states = [
  { status: "succeeded", color: "bg-status-success-foreground" },
  { status: "failed", color: "bg-status-failure-foreground" },
  { status: "running", color: "bg-status-active-foreground" },
  { status: "waiting", color: "bg-status-warning-foreground" },
  { status: "queued", color: "bg-status-info-border" },
  { status: "cancelled", color: "bg-status-neutral-foreground" },
] as const;

function ItemSummary({ item, onOpen }: { item: TaskItemResponse; onOpen: (trigger: HTMLButtonElement) => void }) {
  const { t } = useTranslation();
  const file = item.file_name?.trim();
  const title = itemTitle(item);
  const detail = item.error_message || (item.waiting_reason
    ? t(`processingQueue.waitingReasons.${item.waiting_reason}`, { defaultValue: item.waiting_reason })
    : failureStageLabel(t, item.failure_stage || item.progress?.stage || item.stage));

  return (
    <li data-testid="task-item-row" className="relative grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 py-1.5 hover:bg-muted/50 @xl:grid-cols-[minmax(0,1fr)_6rem_minmax(0,1fr)_11rem]">
      <button type="button" aria-haspopup="dialog" aria-label={t("processingQueue.itemDetails", { title })}
        className="min-w-0 cursor-pointer text-left outline-none after:absolute after:inset-0 focus-visible:after:ring-2 focus-visible:after:ring-ring focus-visible:after:ring-inset"
        onClick={(event) => onOpen(event.currentTarget)}>
        <span className="line-clamp-2 font-medium wrap-anywhere @xl:line-clamp-1">{title}</span>
        {file && file !== title ? <span className="block truncate text-xs text-muted-foreground">{file}</span> : null}
      </button>
      <div className="flex flex-col items-end gap-1"><QueueItemStatus item={item} /></div>
      {detail ? <span title={detail} className={cn("col-span-full line-clamp-2 text-xs wrap-anywhere @xl:col-span-1", item.error_message ? "text-destructive" : "text-muted-foreground")}>{detail}</span> : null}
      <div className="col-span-full flex min-w-0 items-center justify-end gap-1 text-xs @xl:col-span-1 @xl:col-end-[-1] [&_button]:relative">
        <QueueTimingCell row={{ original: item }} /><ChevronRight aria-hidden="true" className="size-4 text-muted-foreground" />
      </div>
    </li>
  );
}

/**
 * Expanded items for one task: cursor paging keeps the rows already loaded, the
 * status filter re-requests from the first page, and a failed refresh keeps the
 * last valid list visible while saying so. The task-level retry label states the
 * real scope, and the action is offered from the task status only, so a row with
 * `retryable: false` still lets the operator ask the server to decide.
 */
export function QueueExpandedRow({
  task,
  active,
  isActing,
  onRetry,
  dialog,
}: {
  dialog?: { onClose: () => void; restoreFocus: () => void };
  task: TaskResponse;
  active: boolean;
  isActing: boolean;
  onRetry?: (task: TaskResponse) => void;
}) {
  const { t } = useTranslation();
  const [diagnoseOpen, setDiagnoseOpen] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const filters = useRef<HTMLDivElement>(null);
  const { progress } = task;
  const ended = progress.succeeded + progress.failed + progress.cancelled;
  const summary = t("processingQueue.endedItems", { ended, total: progress.total });
  const items = useTaskItems({ taskId: task.task_id, active, parentUpdatedAt: task.updated_at, failedCount: progress.failed });
  const blocked = useRetryBlocked(task);
  const retryAvailable = task.status === "failed" && !task.deleted_at && !blocked;
  const total = items.statusFilter ? progress[items.statusFilter] : progress.total;
  const filter = items.setStatusFilter;

  const content = (
    <div className={cn("@container space-y-2 text-sm whitespace-normal", !dialog && "p-3")}>
      <div className="flex flex-wrap items-center gap-2">
        <strong className="font-medium tabular-nums">{summary}</strong>
        <div className="ml-auto flex flex-wrap items-center gap-1">
          {retryAvailable && onRetry ? (
            <Button variant="outline" disabled={isActing || items.loading} onClick={() => onRetry(task)}>
              <RotateCcw aria-hidden="true" />
              {t("processingQueue.retryTaskScope")}
            </Button>
          ) : null}
          <Button variant="ghost" aria-expanded={diagnoseOpen} onClick={() => setDiagnoseOpen(!diagnoseOpen)}>
            {diagnoseOpen ? t("processingQueue.diagnose.hide") : t("processingQueue.diagnose.action")}
          </Button>
        </div>
      </div>
      <div className="flex h-1.5 overflow-hidden rounded-full bg-muted" aria-hidden="true">
        {progress.total > 0 && states.map(({ status, color }) => (
          <span key={status} className={color} style={{ width: `${100 * progress[status] / progress.total}%` }} />
        ))}
      </div>
      <div ref={filters} role="group" aria-label={t("processingQueue.itemStatusFilter")} className="flex flex-wrap items-center gap-1 tabular-nums @xl:gap-x-0 @xl:[&_button]:px-1 @3xl:gap-x-1 @3xl:[&_button]:px-2">
        <Button variant="ghost" aria-pressed={!items.statusFilter} onClick={() => filter(null)}>{t("processingQueue.allItemStatuses")}</Button>
        {states.map(({ status, color }) => (
          <Button key={status} variant="ghost" className="gap-1.5 px-2" aria-pressed={items.statusFilter === status} onClick={() => filter(status)}>
            <span className={cn("size-2 rounded-full", color)} />
            {status === "succeeded" ? t("processingQueue.successfulItems") : taskItemStatusLabel(t, status)} {progress[status]}
          </Button>
        ))}
      </div>
      {diagnoseOpen ? (
        <div className="space-y-1">
          <p className="text-xs text-muted-foreground">{t("processingQueue.diagnose.explanation")}</p>
          <QueueDiagnosePanel taskId={task.task_id} />
        </div>
      ) : null}
      {items.error || items.refreshFailed ? (
        <div role="alert" className="flex flex-wrap items-center gap-2 text-xs">
          <span className="text-destructive">{t(items.refreshFailed ? "processingQueue.itemProgress.refreshFailed" : "processingQueue.itemsLoadFailed")}</span>
          <Button variant="outline" onClick={items.reload}>{t("processingQueue.retryLoadItems")}</Button>
        </div>
      ) : null}
      {items.loading ? <LoadingState density="compact">{t("common.loading")}</LoadingState>
        : !items.items.length && !items.error ? <EmptyState density="compact">{t("processingQueue.noItems")}</EmptyState> : null}
      <ul key={items.statusFilter ?? "all"} className={cn("divide-y", !dialog && "max-h-[55dvh] overflow-y-auto")}>
        {items.items.map((item) => <ItemSummary key={item.item_id} item={item} onOpen={(button) => {
          trigger.current = button;
          setSelectedId(item.item_id);
        }} />)}
      </ul>
      <QueueItemDetails item={items.items.find((item) => item.item_id === selectedId)} groupPath={task.group_path}
        onClose={() => setSelectedId(null)}
        restoreFocus={() => {
          setSelectedId(null);
          const target = trigger.current?.isConnected ? trigger.current : filters.current?.querySelector<HTMLButtonElement>("[aria-pressed=true]");
          target?.focus({ preventScroll: true });
        }} />
      {items.hasMore ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs text-muted-foreground" data-testid="task-items-count">{t("processingQueue.itemsCount", { shown: items.items.length, total })}</span>
          <Button variant="outline" data-testid="task-items-load-more" onClick={items.loadMore} loading={items.loadingMore}>
            {t("processingQueue.loadMoreItems")}
          </Button>
        </div>
      ) : null}
    </div>
  );

  if (!dialog) return content;
  return <QueueProgressDialog task={task} restoreFocus={dialog.restoreFocus}
    onClose={() => selectedId ? setSelectedId(null) : dialog.onClose()}>
    {content}
  </QueueProgressDialog>;
}
