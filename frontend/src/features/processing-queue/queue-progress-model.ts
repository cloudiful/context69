import type { Translate } from "@/lib/i18n";
import type { TaskKind, TaskResponse } from "@/services/api";

import { itemProgressView, taskEffectiveStage } from "./queue-helpers";

export type ProgressNode = "input" | "parse" | "index" | "finalize" | "delete" | "sync" | "translate";

export type ProgressNodeState = "completed" | "current" | "future";

export interface ProgressNodeView {
  node: ProgressNode;
  state: ProgressNodeState;
  completedAt: string | null;
}

const PATHS: Record<TaskKind, readonly ProgressNode[]> = {
  file_batch: ["input", "parse", "index", "finalize"],
  url_batch: ["input", "parse", "index", "finalize"],
  text_batch: ["parse", "index", "finalize"],
  image_batch: ["input", "index", "finalize"],
  delete_batch: ["delete", "finalize"],
  source_sync: ["sync", "finalize"],
  translation: ["translate", "finalize"],
  vector_rebuild: ["index", "finalize"],
  git_index: ["index", "finalize"],
};

const STAGE_NODES: Readonly<Record<string, ProgressNode>> = {
  download: "input", storage: "input", parsing: "parse", docling: "parse",
  chunking: "index", embedding: "index", indexing: "index",
  finalize: "finalize", finalizing: "finalize", delete: "delete", sync: "sync",
};

const COMPLETION_NODES: Readonly<Record<string, ProgressNode>> = {
  storage: "input", parsing: "parse", docling: "parse", indexing: "index", finalizing: "finalize",
};

const REMOTE_STATUSES = new Set(["pending", "started", "success", "partial_success", "failure", "skipped", "cancelled"]);

export function remoteProgressLabel(t: Translate, status: string): string {
  return REMOTE_STATUSES.has(status) ? t(`processingQueue.pipeline.remote.${status}`) : t("processingQueue.pipeline.remoteUnknown", { status });
}

function completionsByNode(history: TaskResponse["focus_stage_history"]): Map<ProgressNode, string> {
  const completed = new Map<ProgressNode, string>();
  for (const entry of history ?? []) {
    if (!entry || typeof entry.stage !== "string" || typeof entry.completed_at !== "string") {
      continue;
    }
    const node = COMPLETION_NODES[entry.stage];
    const at = Date.parse(entry.completed_at);
    if (!node || Number.isNaN(at)) {
      continue;
    }
    const previous = completed.get(node);
    if (!previous || at > Date.parse(previous)) {
      completed.set(node, entry.completed_at);
    }
  }
  return completed;
}

export function queueProgressModel(t: Translate, task: TaskResponse) {
  const stage = taskEffectiveStage(task);
  const nodes = PATHS[task.kind];
  const node = stage === "translation"
    ? task.kind === "translation" ? "translate" : ["file_batch", "url_batch", "text_batch"].includes(task.kind) ? "finalize" : null
    : stage ? STAGE_NODES[stage] ?? null : null;
  const focus = itemProgressView(t, task.focus_progress);
  const matchingFocus = focus && focus.stage === stage ? focus : null;
  const current = task.status === "succeeded" || !node ? -1 : nodes.indexOf(node);
  const completed = completionsByNode(task.focus_stage_history);
  const nodeViews: ProgressNodeView[] = nodes.map((candidate, index) => {
    const completedAt = completed.get(candidate) ?? null;
    if (index === current) {
      return { node: candidate, state: "current", completedAt: null };
    }
    return completedAt
      ? { node: candidate, state: "completed", completedAt }
      : { node: candidate, state: "future", completedAt: null };
  });
  return {
    stage,
    nodes,
    current,
    focus: matchingFocus,
    focusMismatch: Boolean(focus && !matchingFocus),
    nodeViews,
  };
}
