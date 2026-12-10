import { useId } from "react";
import { ArrowDownToLine, CheckCircle2, ChevronRight, Circle, FileText, Languages, Layers, ListFilter, Pause, RefreshCw, Search, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { formatTimestamp } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { TaskResponse } from "@/services/api";

import { failureStageLabel, isPauseRequested, libraryDependencyLabel, progressCountText, taskStageLabel } from "./queue-helpers";
import { queueProgressModel, remoteProgressLabel, type ProgressNode } from "./queue-progress-model";

const NODE_ICONS = {
  input: ArrowDownToLine, parse: FileText, chunks: Layers, index: Search,
  finalize: ListFilter, delete: Trash2, sync: RefreshCw, translate: Languages,
};

export function QueueProgress({ task }: { task: TaskResponse }) {
  const { t } = useTranslation();
  const titleId = useId();
  const model = queueProgressModel(t, task);
  const paused = isPauseRequested(task);
  const stateLabel = paused ? t(`processingQueue.pauseStates.${task.pause_state}`) : t(`processingQueue.statuses.${task.status}`);
  const stageLabel = model.stage === "embedding" ? t("processingQueue.pipeline.embedding") : taskStageLabel(t, task);
  const remote = model.focus?.remoteStatus;
  const currentLabel = remote && model.stage === "docling" ? remoteProgressLabel(t, remote) : stageLabel;
  const counts = [progressCountText(t, model.focus?.chunks ?? null, "chunks"), progressCountText(t, model.focus?.batches ?? null, "batches")].filter(Boolean);
  const statuses = ["running", "waiting", "queued", "failed", "cancelled"] as const;
  const aggregate = statuses.filter((status) => task.progress[status] > 0);
  const nodeLabel = (node: ProgressNode) => t(`processingQueue.pipeline.nodes.${node}`);

  function nodeIcon(node: ProgressNode, index: number) {
    const Icon = NODE_ICONS[node];
    const current = index === model.current && !model.completed;
    return <span className={cn("flex size-6 shrink-0 items-center justify-center rounded-full border bg-background text-muted-foreground", current && "border-primary text-primary ring-2 ring-primary/15")}>
      {current && paused ? <Pause className="size-3.5" aria-hidden="true" /> : <Icon className="size-3.5" aria-hidden="true" />}
    </span>;
  }

  return <Popover>
    <PopoverTrigger asChild>
      <Button type="button" variant="ghost" className="h-auto w-64 flex-col items-start gap-1.5 px-2 py-2 text-left font-normal" data-testid="queue-progress" aria-label={t("processingQueue.pipeline.inspect", { stage: currentLabel, status: stateLabel })} onClick={(event) => event.stopPropagation()}>
        <span className="flex w-full items-center justify-between gap-2 text-xs">
          <span className="font-mono">{t("processingQueue.filesProgress", { succeeded: task.progress.succeeded, total: task.progress.total })}</span>
          <ChevronRight className="size-3.5 text-muted-foreground" aria-hidden="true" />
        </span>
        {aggregate.length ? <span className="flex flex-wrap gap-x-2 gap-y-0.5 text-xs text-muted-foreground">{aggregate.map((status) => <span key={status} className={cn(status === "failed" && "text-destructive")}>{t(`processingQueue.statuses.${status}`)} {task.progress[status]}</span>)}</span> : null}
        <span className="flex items-center" aria-hidden="true">{model.nodes.map((node, index) => <span key={node} className="flex items-center">{index > 0 ? <span className="h-px w-3 bg-border" /> : null}{nodeIcon(node, index)}</span>)}</span>
        <span className="block w-full truncate text-xs text-muted-foreground">{model.completed ? <CheckCircle2 className="mr-1 inline size-3.5" aria-hidden="true" /> : null}{t("processingQueue.pipeline.currentFile")}: {currentLabel} · {stateLabel}</span>
      </Button>
    </PopoverTrigger>
    <PopoverContent align="start" collisionPadding={12} aria-labelledby={titleId} className="max-h-[min(42rem,var(--radix-popover-content-available-height))] w-[23rem] max-w-[calc(100vw-1.5rem)] overflow-y-auto p-4 motion-reduce:data-open:animate-none motion-reduce:data-closed:animate-none" onClick={(event) => event.stopPropagation()}>
      <h2 id={titleId} className="font-semibold">{t("processingQueue.pipeline.title")}</h2>
      <section className="space-y-1 border-b pb-3">
        <h3 className="text-xs font-medium text-muted-foreground">{t("processingQueue.pipeline.allFiles")}</h3>
        <div className="flex flex-wrap gap-x-3 gap-y-1 text-xs">
          <span>{t("processingQueue.filesProgress", { succeeded: task.progress.succeeded, total: task.progress.total })}</span>
          {statuses.map((status) => <span key={status}>{t(`processingQueue.statuses.${status}`)} {task.progress[status]}</span>)}
        </div>
      </section>
      <section className="space-y-2">
        <div className="flex flex-wrap items-baseline justify-between gap-1"><h3 className="font-medium">{t("processingQueue.pipeline.currentFile")}</h3><span className="text-xs text-muted-foreground">{stateLabel}</span></div>
        {task.file_name ? <p className="break-all text-xs">{task.file_name}</p> : null}
        <p className="text-xs text-muted-foreground">{t("processingQueue.pipeline.sequenceHint")}</p>
        <ol className="space-y-0">
          {model.nodes.map((node, index) => {
            const current = index === model.current && !model.completed;
            return <li key={node} className="relative flex items-center gap-2 py-1.5" aria-current={current ? "step" : undefined}>
              {index < model.nodes.length - 1 ? <span className="absolute top-8 bottom-[-0.25rem] left-3 w-px bg-border" aria-hidden="true" /> : null}
              {nodeIcon(node, index)}<span className="text-sm">{nodeLabel(node)}</span>
              {current ? <span className="ml-auto flex items-center gap-1 text-xs font-medium text-primary"><Circle className="size-2 fill-current" aria-hidden="true" />{t("processingQueue.pipeline.current")}</span> : null}
            </li>;
          })}
        </ol>
        <dl className="space-y-2 border-t pt-3 text-xs">
          <div><dt className="text-muted-foreground">{t("processingQueue.stage")}</dt><dd className="break-words font-medium">{stageLabel}{model.current < 0 && model.stage ? ` (${model.stage})` : ""}</dd></div>
          {model.current < 0 ? <p className="text-muted-foreground">{t("processingQueue.pipeline.unlocated")}</p> : null}
          {model.focusMismatch ? <p className="text-muted-foreground">{t("processingQueue.pipeline.focusMismatch")}</p> : null}
          {remote ? <div><dt className="text-muted-foreground">{t("processingQueue.pipeline.converter")}</dt><dd className="break-words">{remoteProgressLabel(t, remote)}</dd>{["success", "partial_success"].includes(remote) && !model.completed ? <dd className="mt-1 text-muted-foreground">{t("processingQueue.pipeline.conversionNotComplete")}</dd> : null}</div> : null}
          {counts.length ? <div data-testid="queue-focus-progress"><dt className="text-muted-foreground">{t("processingQueue.pipeline.currentCounts")}</dt><dd>{counts.join(" · ")}</dd></div> : null}
          {model.focus?.lastProgressAt ? <div><dt className="text-muted-foreground">{t("processingQueue.itemProgress.lastProgressAt")}</dt><dd>{formatTimestamp(model.focus.lastProgressAt)}</dd></div> : null}
          {task.waiting_reason ? <div><dt className="text-muted-foreground">{t("processingQueue.waitingReasonFilter")}</dt><dd className="break-words">{["dependency", "backoff", "docling"].includes(task.waiting_reason) ? t(`processingQueue.waitingReasons.${task.waiting_reason}`) : task.waiting_reason}</dd></div> : null}
          {task.dependency_key ? <div><dt className="text-muted-foreground">{t("processingQueue.dependency")}</dt><dd className="break-words">{libraryDependencyLabel(t, task.dependency_key)}</dd></div> : null}
          {task.paused_at ? <div><dt className="text-muted-foreground">{t("processingQueue.pipeline.pausedAt")}</dt><dd>{formatTimestamp(task.paused_at)}</dd></div> : null}
          {task.error_summary ? <div><dt className="text-muted-foreground">{t("processingQueue.error")}</dt><dd className="break-all text-destructive">{failureStageLabel(t, task.failure_stage)} {task.error_summary}</dd></div> : null}
        </dl>
      </section>
    </PopoverContent>
  </Popover>;
}
