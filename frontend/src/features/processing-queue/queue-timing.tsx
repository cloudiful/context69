import { Button } from "@cloudiful/ui/controls";
import { ChevronDown } from "lucide-react";
import { createContext, useContext } from "react";
import { useTranslation } from "react-i18next";

import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { formatDurationMs, formatElapsedDuration } from "@/lib/format";
import type { TaskItemResponse, TaskResponse } from "@/services/api";

import { taskElapsedDuration } from "./queue-helpers";

export const TimingNow = createContext<number | null>(null);

export function QueueTimingCell({ row }: { row: { original: TaskResponse | TaskItemResponse } }) {
  const now = useContext(TimingNow);
  return <QueueTiming entry={row.original} now={now ?? Date.now()} />;
}

function duration(ms: number) {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${Number((ms / 1000).toFixed(2))}s`;
  return formatDurationMs(ms);
}

export function QueueTiming({ entry, now }: { entry: TaskResponse | TaskItemResponse; now: number }) {
  const { t } = useTranslation();
  const isTask = "task_id" in entry;
  const history = isTask ? entry.progress.total === 1 ? entry.focus_stage_history : null : entry.stage_history;
  const timing = history?.find((stage) => stage.stage === "docling")?.docling_timing;
  const total = isTask ? taskElapsedDuration(entry, now) : formatElapsedDuration(entry.created_at, entry.finished_at, now, {
    unfinished: !["succeeded", "failed", "cancelled"].includes(entry.status),
  });
  if (!timing) {
    return <span className="whitespace-nowrap text-muted-foreground tabular-nums" data-testid="queue-elapsed">
      {t("processingQueue.timing.total")} {total}
    </span>;
  }

  const processing = (ms: number) => timing.processing_estimated
    ? t("processingQueue.timing.estimated", { duration: duration(ms) }) : duration(ms);
  const queue = timing.estimated_queue_ms;
  const created = Date.parse(entry.created_at);
  const started = entry.started_at ? Date.parse(entry.started_at) : NaN;
  const end = entry.finished_at ? Date.parse(entry.finished_at) : now;
  const other = queue == null ? NaN : end - started - timing.processing_ms - queue;
  const rows = [
    [t("processingQueue.timing.conversion"), processing(timing.processing_ms)],
    [t("processingQueue.timing.queue"), queue == null ? "--" : duration(queue)],
    [t("processingQueue.timing.initial"), started >= created ? duration(started - created) : "--"],
    [t("processingQueue.timing.other"), other >= 0 && total !== "--" ? duration(other) : "--"],
    [t("processingQueue.timing.total"), total],
  ];
  if (timing.page_count) {
    rows.push([t("processingQueue.timing.perPage", { pages: timing.page_count }), processing(timing.processing_ms / timing.page_count)]);
  }
  if (timing.default_pipeline) {
    rows.push([t("processingQueue.timing.pipeline"), timing.default_pipeline]);
  }
  if (timing.default_vlm_preset) {
    rows.push([t("processingQueue.timing.preset"), timing.default_vlm_preset]);
  }
  return <Popover modal={!isTask}>
    <PopoverTrigger asChild>
      <Button type="button" variant="ghost" className="h-8 whitespace-nowrap px-2 tabular-nums" data-testid="queue-elapsed" onClick={(event) => event.stopPropagation()}>
        <span className="text-xs text-muted-foreground">Docling</span>
        {processing(timing.processing_ms)}<ChevronDown aria-hidden="true" />
      </Button>
    </PopoverTrigger>
    <PopoverContent align="end" collisionPadding={12} aria-label={t("processingQueue.timing.details")} className="z-[61] max-h-[var(--radix-popover-content-available-height)] w-80 max-w-[calc(100vw-1.5rem)] overflow-y-auto p-4" onClick={(event) => event.stopPropagation()}>
      <h3 className="font-medium">{t("processingQueue.timing.details")}</h3>
      <dl className="space-y-2 text-xs">
        {rows.map(([label, value]) => <div key={label} className="flex justify-between gap-3">
          <dt className="shrink-0 text-muted-foreground">{label}</dt><dd className="text-right tabular-nums [overflow-wrap:anywhere]">{value}</dd>
        </div>)}
      </dl>
    </PopoverContent>
  </Popover>;
}
