import { useId } from "react";
import { ArrowDownToLine, Ban, CheckCircle2, Circle, Clock3, FileText, Languages, Layers, ListFilter, Pause, RefreshCw, Search, Trash2, XCircle } from "lucide-react";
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
  const terminal = ["succeeded", "failed", "cancelled"].includes(task.status);
  const waiting = task.status === "waiting";
  const dependency = waiting && (!task.waiting_reason || task.waiting_reason === "dependency") ? task.dependency_key : null;
  const stateLabel = paused ? t(`processingQueue.pauseStates.${task.pause_state}`) : t(`processingQueue.statuses.${task.status}`);
  const stageLabel = model.stage === "embedding" ? t("processingQueue.pipeline.embedding") : taskStageLabel(t, task);
  const remote = model.stage === "docling" ? model.focus?.remoteStatus : null;
  const currentLabel = remote ? remoteProgressLabel(t, remote) : stageLabel;
  const heading = model.completed ? stateLabel : currentLabel;
  const inspectLabel = t("processingQueue.pipeline.inspect", { stage: currentLabel, status: stateLabel });
  const counts = [progressCountText(t, model.focus?.chunks ?? null, "chunks"), progressCountText(t, model.focus?.batches ?? null, "batches")].filter(Boolean);
  const statuses = ["running", "waiting", "queued", "failed", "cancelled"] as const;
  const aggregate = statuses.filter((status) => task.progress[status] > 0 && (!terminal || status === "failed" || status === "cancelled"));
  const nodeLabel = (node: ProgressNode) => t(`processingQueue.pipeline.nodes.${node}`);
  const currentTone = task.status === "failed" ? "border-destructive text-destructive ring-2 ring-destructive/15"
    : waiting || paused || task.status === "cancelled" ? "border-foreground/50 text-foreground ring-2 ring-foreground/10"
      : "border-primary text-primary ring-2 ring-primary/15";

  function nodeIcon(node: ProgressNode, index: number) {
    const Icon = NODE_ICONS[node];
    const current = index === model.current && !model.completed;
    const completed = model.completed && index === model.nodes.length - 1;
    const StateIcon = completed ? CheckCircle2 : current && paused ? Pause : current && waiting ? Clock3
      : current && task.status === "failed" ? XCircle : current && task.status === "cancelled" ? Ban : Icon;
    return <span className={cn("flex size-6 shrink-0 items-center justify-center rounded-full border bg-background text-muted-foreground", current && currentTone, completed && "border-primary text-primary")}>
      <StateIcon className="size-3.5" aria-hidden="true" />
    </span>;
  }

  return <Popover>
    <PopoverTrigger asChild>
      <Button type="button" variant="ghost" className="h-9 w-auto flex-nowrap gap-0 px-2" data-testid="queue-progress" aria-label={inspectLabel} title={inspectLabel} onClick={(event) => event.stopPropagation()}>
        <span className="flex shrink-0 flex-nowrap items-center" aria-hidden="true">{model.nodes.map((node, index) => <span key={node} className="flex shrink-0 items-center">{index > 0 ? <span className="h-px w-3 bg-border" /> : null}{nodeIcon(node, index)}</span>)}</span>
      </Button>
    </PopoverTrigger>
    <PopoverContent align="start" collisionPadding={12} aria-labelledby={titleId} className="max-h-[min(42rem,var(--radix-popover-content-available-height))] w-[23rem] max-w-[calc(100vw-1.5rem)] overflow-y-auto p-4 motion-reduce:data-open:animate-none motion-reduce:data-closed:animate-none" onClick={(event) => event.stopPropagation()}>
      <div className="flex items-start justify-between gap-3">
        <h2 id={titleId} className="min-w-0 break-words font-semibold">{heading}</h2>
        {!model.completed ? <span className={cn("shrink-0 rounded border px-1.5 py-0.5 text-xs", task.status === "failed" && "text-destructive")}>{stateLabel}</span> : null}
      </div>
      <section className="space-y-2">
        <div className="space-y-1">
          <h3 className="text-xs font-medium text-muted-foreground">{t("processingQueue.pipeline.currentFile")}</h3>
          {task.file_name ? <p className="break-words text-xs [overflow-wrap:anywhere]">{task.file_name}</p> : null}
        </div>
        <ol>
          {model.nodes.map((node, index) => {
            const current = index === model.current && !model.completed;
            return <li key={node} className="relative flex items-center gap-2 py-1.5" aria-current={current ? "step" : undefined}>
              {index < model.nodes.length - 1 ? <span className="absolute top-8 bottom-[-0.25rem] left-3 w-px bg-border" aria-hidden="true" /> : null}
              {nodeIcon(node, index)}<span className="text-sm">{nodeLabel(node)}</span>
              {current ? <span className="ml-auto flex shrink-0 items-center gap-1 text-xs font-medium"><Circle className="size-2 fill-current" aria-hidden="true" />{t("processingQueue.pipeline.current")}</span> : null}
            </li>;
          })}
        </ol>
        <p className="text-xs text-muted-foreground">{t("processingQueue.pipeline.sequenceHint")}</p>
        {model.current < 0 && !model.completed ? <p className="break-words text-xs text-muted-foreground">{t("processingQueue.pipeline.unlocated")}{model.stage ? ` (${model.stage})` : ""}</p> : null}
        {model.focusMismatch ? <p className="text-xs text-muted-foreground">{t("processingQueue.pipeline.focusMismatch")}</p> : null}
        {remote && ["success", "partial_success"].includes(remote) && !terminal ? <p className="text-xs text-muted-foreground">{t("processingQueue.pipeline.conversionNotComplete")}</p> : null}
        {counts.length ? <p className="text-xs" data-testid="queue-focus-progress">{counts.join(" · ")}</p> : null}
        {!terminal && !paused && model.focus?.lastProgressAt ? <p className="text-xs text-muted-foreground">{t("processingQueue.itemProgress.lastProgressAt")}: {formatTimestamp(model.focus.lastProgressAt)}</p> : null}
      </section>
      {task.progress.total > 0 || aggregate.length ? <section className="space-y-1 border-t pt-3">
        <h3 className="text-xs font-medium text-muted-foreground">{t("processingQueue.pipeline.allFiles")}</h3>
        <div className="flex flex-wrap gap-x-3 gap-y-1 text-xs">
          {task.progress.total > 0 ? <span>{t("processingQueue.filesProgress", { succeeded: task.progress.succeeded, total: task.progress.total })}</span> : null}
          {aggregate.map((status) => <span key={status} className={cn(status === "failed" && "text-destructive")}>{t(`processingQueue.statuses.${status}`)} {task.progress[status]}</span>)}
        </div>
      </section> : null}
      {(waiting && task.waiting_reason) || dependency || (paused && task.pause_state === "paused" && task.paused_at) || task.error_summary ? <dl className="space-y-2 border-t pt-3 text-xs">
        {waiting && task.waiting_reason ? <div><dt className="text-muted-foreground">{t("processingQueue.waitingReasonFilter")}</dt><dd className="break-words">{["dependency", "backoff", "docling"].includes(task.waiting_reason) ? t(`processingQueue.waitingReasons.${task.waiting_reason}`) : task.waiting_reason}</dd></div> : null}
        {dependency ? <div><dt className="text-muted-foreground">{t("processingQueue.dependency")}</dt><dd className="break-words">{libraryDependencyLabel(t, dependency)}</dd></div> : null}
        {paused && task.pause_state === "paused" && task.paused_at ? <div><dt className="text-muted-foreground">{t("processingQueue.pipeline.pausedAt")}</dt><dd>{formatTimestamp(task.paused_at)}</dd></div> : null}
        {task.error_summary ? <div><dt className="text-muted-foreground">{t("processingQueue.error")}</dt><dd className="break-words text-destructive [overflow-wrap:anywhere]">{failureStageLabel(t, task.failure_stage)} {task.error_summary}</dd></div> : null}
      </dl> : null}
    </PopoverContent>
  </Popover>;
}
