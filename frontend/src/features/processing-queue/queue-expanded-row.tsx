import { Button } from "@cloudiful/ui/controls";
import { ChevronDown, ChevronRight, ChevronUp, RotateCcw, X } from "lucide-react";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { cn } from "@/lib/utils";
import type { TaskItemResponse, TaskItemStatus, TaskResponse } from "@/services/api";

import { QueueDiagnosePanel } from "./queue-diagnose-panel";
import { QueueItemDetails, QueueItemStatus, itemTitle } from "./queue-item-details";
import { failureStageLabel } from "./queue-helpers";
import { QueueTimingCell } from "./queue-timing";
import { taskItemStatusLabel, useTaskItems, useRetryBlocked } from "./use-task-items";

const SUMMARY_SIZE = 5;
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
    <li data-testid="task-item-row" className="relative grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 py-1.5 hover:bg-muted/50 @2xl:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)_auto]">
      <button type="button" aria-haspopup="dialog" aria-label={t("processingQueue.itemDetails", { title })}
        className="min-w-0 cursor-pointer text-left outline-none after:absolute after:inset-0 focus-visible:after:ring-2 focus-visible:after:ring-ring focus-visible:after:ring-inset"
        onClick={(event) => onOpen(event.currentTarget)}>
        <span className="line-clamp-2 font-medium wrap-anywhere @2xl:line-clamp-1">{title}</span>
        {file && file !== title ? <span className="block truncate text-xs text-muted-foreground">{file}</span> : null}
      </button>
      <div className="flex flex-col items-end gap-1"><QueueItemStatus item={item} /></div>
      {detail ? <span title={detail} className={cn("truncate text-xs", item.error_message ? "text-destructive" : "text-muted-foreground")}>{detail}</span> : null}
      <div className="col-end-[-1] flex items-center justify-end gap-1 text-xs [&_button]:relative">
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
}: {
  task: TaskResponse;
  active: boolean;
  isActing: boolean;
  onRetry?: (task: TaskResponse) => void;
}) {
  const { t } = useTranslation();
  const [diagnoseOpen, setDiagnoseOpen] = useState(false);
  const [showAll, setShowAll] = useState(false);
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
  const visible = showAll ? items.items : items.items.slice(0, SUMMARY_SIZE);
  const expandable = items.hasMore || items.items.length > SUMMARY_SIZE;

  function filter(status: TaskItemStatus | null) {
    setShowAll(false);
    items.setStatusFilter(status);
  }

  return (
    <div className="@container space-y-2 p-3 text-sm whitespace-normal">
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
      <div ref={filters} role="group" aria-label={t("processingQueue.itemStatusFilter")} className="flex flex-wrap items-center gap-1 tabular-nums">
        <Button variant="ghost" aria-pressed={!items.statusFilter} onClick={() => filter(null)}>{t("processingQueue.allItemStatuses")}</Button>
        {states.map(({ status, color }) => (
          <Button key={status} variant="ghost" className="gap-1.5 px-2" aria-pressed={items.statusFilter === status} onClick={() => filter(status)}>
            <span className={cn("size-2 rounded-full", color)} />
            {status === "succeeded" ? t("processingQueue.successfulItems") : taskItemStatusLabel(t, status)} {progress[status]}
          </Button>
        ))}
        {items.statusFilter ? <Button variant="ghost" onClick={() => filter(null)}><X aria-hidden="true" />{t("processingQueue.clearItemFilter")}</Button> : null}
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
      {!visible.length && !items.error ? <p role="status" className="text-xs text-muted-foreground">{t(items.loading ? "common.loading" : "processingQueue.noItems")}</p> : null}
      {expandable ? (
        <div className="flex flex-wrap items-center justify-between gap-1">
          <span className="text-xs text-muted-foreground" data-testid="task-items-count">{t("processingQueue.itemsCount", { shown: visible.length, total })}</span>
          <Button variant="ghost" aria-expanded={showAll} onClick={() => setShowAll(!showAll)}>
            {showAll ? <ChevronUp aria-hidden="true" /> : <ChevronDown aria-hidden="true" />}
            {showAll ? t("processingQueue.showSummary") : t("processingQueue.showAllItems", { total })}
          </Button>
        </div>
      ) : null}
      <ul key={items.statusFilter ?? "all"} className={cn("divide-y", showAll && expandable && "max-h-[55dvh] overflow-y-auto")}>
        {visible.map((item) => <ItemSummary key={item.item_id} item={item} onOpen={(button) => {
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
      {showAll && items.hasMore ? (
        <Button variant="outline" data-testid="task-items-load-more" onClick={items.loadMore} disabled={items.loadingMore}>
          {t("processingQueue.loadMoreItems")}
        </Button>
      ) : null}
    </div>
  );
}
