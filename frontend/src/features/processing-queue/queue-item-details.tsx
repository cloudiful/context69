import { CopyButton } from "@cloudiful/ui/feedback";
import { Sheet } from "@cloudiful/ui/overlay";
import { useQuery } from "@tanstack/react-query";
import { ExternalLink } from "lucide-react";
import { useContext } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";

import { StatusBadge, type StatusTone } from "@/components/common/status-badge";
import { libraryPreviewDocumentRefs } from "@/features/library/library-preview-content";
import { formatElapsedDuration, formatTimestamp } from "@/lib/format";
import { apiClient, type TaskItemResponse, type TaskItemStatus } from "@/services/api";

import { failureStageLabel, isActiveStatus } from "./queue-helpers";
import { QueueItemProgress } from "./queue-item-progress";
import { TimingNow } from "./queue-timing";
import { otherTaskStatus, taskItemStatusLabel } from "./use-task-items";

const tones: Record<TaskItemStatus, StatusTone> = {
  queued: "info", running: "active", waiting: "warning", succeeded: "success", failed: "failure", cancelled: "neutral",
};

export function itemTitle(item: TaskItemResponse) {
  return item.document_title?.trim() || item.file_name?.trim() || item.item_id;
}

export function QueueItemStatus({ item }: { item: TaskItemResponse }) {
  const { t } = useTranslation();
  const other = otherTaskStatus(item);
  return <>
    <StatusBadge tone={tones[item.status]}>{taskItemStatusLabel(t, item.status)}</StatusBadge>
    {other ? <span className="max-w-32 text-right text-xs text-muted-foreground">
      {t("processingQueue.otherTaskStatus", { status: taskItemStatusLabel(t, other) })}
    </span> : null}
  </>;
}

function ItemDocuments({ groupPath, fileId }: { groupPath: string; fileId: string }) {
  const { t } = useTranslation();
  const detail = useQuery({
    queryKey: ["library", "file", groupPath, fileId],
    queryFn: ({ signal }) => apiClient.getGroupLibraryFile(groupPath, fileId, { signal }),
    retry: false,
    staleTime: 0,
  });
  if (!detail.isSuccess || detail.fetchStatus !== "idle" || detail.data.file_id !== fileId || detail.data.group_path !== groupPath) return null;
  const documents = libraryPreviewDocumentRefs(detail.data.sections);
  return documents.length ? <div className="grid gap-2">
    {documents.map(({ documentId, title }) => (
      <Link key={documentId} to={`/documents/${documentId}`} target="_blank" rel="noopener noreferrer"
        className="flex items-center gap-2 underline underline-offset-4 focus-visible:ring-2 focus-visible:ring-ring">
        <ExternalLink aria-hidden="true" className="size-4 shrink-0" />
        <span>{t("processingQueue.viewDocument")} · {title || documentId}</span>
      </Link>
    ))}
  </div> : null;
}

function ItemFacts({ item }: { item: TaskItemResponse }) {
  const { t } = useTranslation();
  const now = useContext(TimingNow);
  const elapsed = formatElapsedDuration(item.created_at, item.finished_at, now ?? Date.now(), { unfinished: isActiveStatus(item.status) });
  const stageName = (value: string) => t(`processingQueue.itemStages.${value}`, { defaultValue: failureStageLabel(t, value) || value });
  const stage = item.failure_stage || item.progress?.stage || item.stage;
  const times = [
    [t("processingQueue.createdAt"), item.created_at],
    [t("processingQueue.startedAt"), item.started_at],
    [t("processingQueue.itemProgress.lastProgressAt"), item.progress?.last_progress_at],
    [t("processingQueue.completedAt"), item.finished_at],
  ] as const;
  return <>
    <div className="flex flex-wrap items-center gap-2">
      <QueueItemStatus item={item} />
      {stage ? <span className={item.failure_stage ? "text-destructive" : undefined}>
        {t(item.failure_stage ? "processingQueue.failedStage" : "processingQueue.stage")} · {stageName(stage)}
      </span> : null}
    </div>
    {item.waiting_reason ? <p>{t(`processingQueue.waitingReasons.${item.waiting_reason}`, { defaultValue: item.waiting_reason })}</p> : null}
    {item.next_attempt_at ? <p>{t("processingQueue.diagnose.nextRetry", { time: formatTimestamp(item.next_attempt_at) })}</p> : null}
    {item.progress ? <QueueItemProgress progress={item.progress} /> : null}
    <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 tabular-nums [&_dd]:text-right [&_dt]:text-muted-foreground">
      {elapsed !== "--" ? <><dt>{t("processingQueue.elapsed")}</dt><dd>{elapsed}</dd></> : null}
      <dt>{t("processingQueue.itemProgress.attempts")}</dt><dd>{item.attempt_count}</dd>
      {times.map(([label, time]) => time ? <div className="contents" key={label}>
        <dt>{label}</dt><dd><time dateTime={time}>{formatTimestamp(time)}</time></dd>
      </div> : null)}
    </dl>
    {item.error_message ? <section className="space-y-2">
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-medium text-destructive">{t("processingQueue.error")}</h3>
        <CopyButton value={item.error_message} labels={{
          idle: t("processingQueue.copyError"), copied: t("document.resultCopySuccess"), failed: t("document.resultCopyFailed"),
        }} />
      </div>
      <pre className="whitespace-pre-wrap rounded-md bg-background p-3 text-xs leading-5 wrap-anywhere">{item.error_message}</pre>
    </section> : null}
    {item.stage_history?.length ? <section className="space-y-2">
      <h3 className="font-medium">{t("processingQueue.completedStages")}</h3>
      <ol className="space-y-1">
        {item.stage_history.map(({ stage, completed_at }) => <li key={`${stage}:${completed_at}`} className="flex justify-between gap-2">
          {stageName(stage)}
          <time dateTime={completed_at} className="text-muted-foreground tabular-nums">{formatTimestamp(completed_at)}</time>
        </li>)}
      </ol>
    </section> : null}
  </>;
}

export function QueueItemDetails({ item, groupPath, onClose, restoreFocus }: {
  item?: TaskItemResponse;
  groupPath?: string | null;
  onClose: () => void;
  restoreFocus: () => void;
}) {
  const { t } = useTranslation();
  const title = item && itemTitle(item);
  const file = item?.file_name?.trim();
  return <Sheet open={!!item} onOpenChange={(open) => { if (!open) onClose(); }}
    onCloseAutoFocus={(event) => { event.preventDefault(); restoreFocus(); }}
    className="w-full max-w-full max-h-dvh mr-0 sm:w-[30rem] sm:max-w-full [&>.cfui-frame]:rounded-none"
    title={title} description={file && file !== title ? file : t("processingQueue.itemProgress.file")}
    closeLabel={t("common.close")}>
    {item ? <div className="grid min-w-0 grid-cols-1 gap-4">
      <ItemFacts item={item} />
      {groupPath && item.file_id ? <ItemDocuments key={item.file_id} groupPath={groupPath} fileId={item.file_id} /> : null}
    </div> : null}
  </Sheet>;
}
