import { useId } from "react";
import { ArrowDownToLine, Ban, CheckCircle2, Circle, Clock3, FileText, Languages, ListFilter, Pause, RefreshCw, Search, Trash2, XCircle } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { formatTimestamp } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { TaskResponse } from "@/services/api";

import { failureStageLabel, isPauseRequested, itemProgressView, libraryDependencyLabel, progressCountText, taskStageLabel } from "./queue-helpers";
import { queueProgressModel, remoteProgressLabel, type ProgressNode, type ProgressNodeView } from "./queue-progress-model";

const NODE_ICONS = {
  input: ArrowDownToLine, parse: FileText, index: Search,
  finalize: ListFilter, delete: Trash2, sync: RefreshCw, translate: Languages,
};

export function QueueProgress({ task }: { task: TaskResponse }) {
  const { t } = useTranslation();
  const titleId = useId();
  const model = queueProgressModel(t, task);
  const paused = isPauseRequested(task);
  const waiting = task.status === "waiting";
  const dependency = waiting && (!task.waiting_reason || task.waiting_reason === "dependency") ? task.dependency_key : null;
  const stateLabel = paused ? t(`processingQueue.pauseStates.${task.pause_state}`) : t(`processingQueue.statuses.${task.status}`);
  const stageLabel = model.stage === "embedding" ? t("processingQueue.pipeline.embedding") : taskStageLabel(t, task);
  const remote = model.stage === "docling" ? model.focus?.remoteStatus : null;
  const inspectLabel = t("processingQueue.pipeline.inspect", { stage: stageLabel, status: stateLabel });
  const fileName = task.file_name ?? task.document_title;
  const showCount = task.progress.total > 0;
  const countLabel = t("processingQueue.filesProgress", { succeeded: task.progress.succeeded, total: task.progress.total });
  const problemCounts = (["failed", "cancelled"] as const)
    .filter((status) => task.progress[status] > 0)
    .map((status) => ({ status, count: task.progress[status] }));
  const nodeLabel = (node: ProgressNode) => t(`processingQueue.pipeline.nodes.${node}`);
  const indexProgress = itemProgressView(t, task.focus_progress);
  const indexCounts = [
    progressCountText(t, indexProgress?.chunks ?? null, "chunks"),
    progressCountText(t, indexProgress?.batches ?? null, "batches"),
  ].filter((text): text is string => Boolean(text)).join(" · ");
  const currentTone = task.status === "failed" ? "border-destructive text-destructive ring-2 ring-destructive/15"
    : waiting || paused || task.status === "cancelled" ? "border-foreground/50 text-foreground ring-2 ring-foreground/10"
      : "border-primary text-primary ring-2 ring-primary/15";

  function nodeIcon(view: ProgressNodeView) {
    const Icon = NODE_ICONS[view.node];
    if (view.state === "completed") {
      return <span className="flex size-6 shrink-0 items-center justify-center rounded-full border border-muted-foreground/40 bg-background text-muted-foreground">
        <CheckCircle2 className="size-3.5" aria-hidden="true" />
      </span>;
    }
    const current = view.state === "current";
    const StateIcon = current && paused ? Pause : current && waiting ? Clock3
      : current && task.status === "failed" ? XCircle : current && task.status === "cancelled" ? Ban : Icon;
    return <span className={cn("flex size-6 shrink-0 items-center justify-center rounded-full border bg-background text-muted-foreground", current && currentTone)}>
      <StateIcon className="size-3.5" aria-hidden="true" />
    </span>;
  }

  return <Popover>
    <PopoverTrigger asChild>
      <Button type="button" variant="ghost" className="h-9 w-auto flex-nowrap gap-0 px-2" data-testid="queue-progress" aria-label={inspectLabel} title={inspectLabel} onClick={(event) => event.stopPropagation()}>
        <span className="flex shrink-0 flex-nowrap items-center" aria-hidden="true">{model.nodeViews.map((view, index) => <span key={view.node} className="flex shrink-0 items-center">{index > 0 ? <span className="h-px w-3 bg-border" /> : null}{nodeIcon(view)}</span>)}</span>
      </Button>
    </PopoverTrigger>
    <PopoverContent align="start" collisionPadding={12} aria-labelledby={titleId} className="max-h-[min(42rem,var(--radix-popover-content-available-height))] w-[23rem] max-w-[calc(100vw-1.5rem)] overflow-y-auto p-4 motion-reduce:data-open:animate-none motion-reduce:data-closed:animate-none" onClick={(event) => event.stopPropagation()}>
      <h2 id={titleId} className="sr-only">{t("processingQueue.pipeline.title")}</h2>
      <div className="flex items-baseline gap-2">
        {fileName ? <span className="min-w-0 flex-1 truncate text-sm font-medium" title={fileName}>{fileName}</span> : <span className="min-w-0 flex-1" />}
        {showCount ? <span className="shrink-0 tabular-nums text-xs text-muted-foreground" aria-label={countLabel}>{t("processingQueue.filesProgressCompact", { succeeded: task.progress.succeeded, total: task.progress.total })}</span> : null}
      </div>
      <ol className="mt-1">
        {model.nodeViews.map((view, index) => <li key={view.node} className="relative flex items-center gap-2 py-1.5" aria-current={view.state === "current" ? "step" : undefined}>
          {index < model.nodeViews.length - 1 ? <span className="absolute top-8 bottom-[-0.25rem] left-3 w-px bg-border" aria-hidden="true" /> : null}
          {nodeIcon(view)}
          <div className="min-w-0 flex-1">
            <span className={cn("text-sm", view.state === "completed" && "text-muted-foreground")}>{nodeLabel(view.node)}</span>
            {view.node === "index" && indexCounts && view.state !== "future" ? <p className="text-xs text-muted-foreground">{indexCounts}</p> : null}
            {view.state === "current" && view.node === "parse" && remote ? <p className="break-words text-xs text-muted-foreground">{remoteProgressLabel(t, remote)}</p> : null}
          </div>
          {view.state === "completed" && view.completedAt ? <time dateTime={view.completedAt} className="ml-auto shrink-0 tabular-nums text-xs text-muted-foreground">{formatTimestamp(view.completedAt)}</time> : null}
          {view.state === "current" ? <span className="ml-auto flex shrink-0 items-center gap-1 text-xs font-medium"><Circle className="size-2 fill-current" aria-hidden="true" />{t("processingQueue.pipeline.current")}</span> : null}
        </li>)}
      </ol>
      {model.current < 0 && task.status !== "succeeded" ? <p className="text-xs text-muted-foreground">{t("processingQueue.pipeline.unlocated")}</p> : null}
      {problemCounts.length ? <p className="flex flex-wrap gap-x-3 gap-y-1 text-xs" data-testid="queue-failure-counts">
        {problemCounts.map(({ status, count }) => <span key={status} className={cn(status === "failed" && "text-destructive")}>{t(`processingQueue.statuses.${status}`)} {count}</span>)}
      </p> : null}
      {(waiting && task.waiting_reason) || dependency || (paused && task.pause_state === "paused" && task.paused_at) || task.error_summary ? <dl className="mt-2 space-y-2 border-t pt-3 text-xs">
        {waiting && task.waiting_reason ? <div><dt className="text-muted-foreground">{t("processingQueue.waitingReasonFilter")}</dt><dd className="break-words">{["dependency", "backoff", "docling"].includes(task.waiting_reason) ? t(`processingQueue.waitingReasons.${task.waiting_reason}`) : task.waiting_reason}</dd></div> : null}
        {dependency ? <div><dt className="text-muted-foreground">{t("processingQueue.dependency")}</dt><dd className="break-words">{libraryDependencyLabel(t, dependency)}</dd></div> : null}
        {paused && task.pause_state === "paused" && task.paused_at ? <div><dt className="text-muted-foreground">{t("processingQueue.pipeline.pausedAt")}</dt><dd>{formatTimestamp(task.paused_at)}</dd></div> : null}
        {task.error_summary ? <div><dt className="text-muted-foreground">{t("processingQueue.error")}</dt><dd className="break-words text-destructive [overflow-wrap:anywhere]">{failureStageLabel(t, task.failure_stage)} {task.error_summary}</dd></div> : null}
      </dl> : null}
    </PopoverContent>
  </Popover>;
}
