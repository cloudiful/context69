import type { Translate } from "@/lib/i18n";
import type { TaskKind, TaskResponse } from "@/services/api";

import { itemProgressView, taskEffectiveStage } from "./queue-helpers";

export type ProgressNode = "input" | "parse" | "chunks" | "index" | "finalize" | "delete" | "sync" | "translate";

const PATHS: Record<TaskKind, readonly ProgressNode[]> = {
  file_batch: ["input", "parse", "chunks", "index", "finalize"],
  url_batch: ["input", "parse", "chunks", "index", "finalize"],
  text_batch: ["parse", "chunks", "index", "finalize"],
  image_batch: ["input", "index", "finalize"],
  delete_batch: ["delete", "finalize"],
  source_sync: ["sync", "finalize"],
  translation: ["translate", "finalize"],
  vector_rebuild: ["index", "finalize"],
  git_index: ["index", "finalize"],
};

const STAGE_NODES: Readonly<Record<string, ProgressNode>> = {
  download: "input", storage: "input", parsing: "parse", docling: "parse",
  chunking: "chunks", embedding: "chunks", indexing: "index",
  finalize: "finalize", finalizing: "finalize", delete: "delete", sync: "sync",
};

const REMOTE_STATUSES = new Set(["pending", "started", "success", "partial_success", "failure", "skipped", "cancelled"]);

export function remoteProgressLabel(t: Translate, status: string): string {
  return REMOTE_STATUSES.has(status) ? t(`processingQueue.pipeline.remote.${status}`) : t("processingQueue.pipeline.remoteUnknown", { status });
}

export function queueProgressModel(t: Translate, task: TaskResponse) {
  const stage = taskEffectiveStage(task);
  const nodes = PATHS[task.kind];
  const node = stage === "translation"
    ? task.kind === "translation" ? "translate" : ["file_batch", "url_batch", "text_batch"].includes(task.kind) ? "finalize" : null
    : stage ? STAGE_NODES[stage] ?? null : null;
  const current = node ? nodes.indexOf(node) : -1;
  const focus = itemProgressView(t, task.focus_progress);
  const matchingFocus = focus && focus.stage === stage ? focus : null;
  return {
    stage,
    nodes,
    current,
    focus: matchingFocus,
    focusMismatch: Boolean(focus && !matchingFocus),
    completed: task.status === "succeeded",
  };
}
