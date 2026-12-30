import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuPortal, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal, DropdownMenuTrigger, MenuTriggerButton, RowContextMenuTrigger } from "@cloudiful/ui/menu";
import { useTable, type CellContext, type ColumnDef } from "@tanstack/react-table";
import { createContext, useCallback, useContext, useRef, type ReactNode } from "react";
import { ListChecks } from "lucide-react";
import { useTranslation } from "react-i18next";

import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { StatusBadge, type StatusTone } from "@/components/common/status-badge";
import { TableColumnHeader, type ColumnSortDirection } from "@/components/common/table-column-header";
import { Badge, Button } from "@cloudiful/ui/controls";
import { Checkbox } from "@/components/ui/checkbox";
import type { SortDirection, TaskKind, TaskResponse, TaskSortBy, TaskStatus } from "@/services/api";
import { formatTimestamp } from "@/lib/format";
import { cn } from "@/lib/utils";

import { QueueExpandedRow } from "./queue-expanded-row";
import { QueueProgress } from "./queue-progress";
import { QueueTimingCell, TimingNow } from "./queue-timing";
import { QueueHeaderFilter, type QueueFilterOption } from "./queue-filters";
import {
  ACTIVE_STATUSES, QUEUE_DEPENDENCY_VALUES, QUEUE_STAGE_FILTER_VALUES, QUEUE_WAITING_REASON_VALUES,
  TASK_KIND_VALUES, canPauseTask, canResumeTask, failureStageLabel, isPauseRequested,
  isRecoverableTask, isSourceRerunnableTask, libraryDependencyLabel,
  taskElapsedTicks, taskFileName, taskStageLabel,
  taskSubject, PROCESSING_STATUS_FILTERS,
} from "./queue-helpers";
import type { QueueScope } from "./queue-updates";
import { useElapsedNow } from "./use-elapsed";
import { useRetryBlocked } from "./use-task-items";

const TIME_SORT_FIELDS: readonly TaskSortBy[] = ["created_at", "updated_at"];
const QueueActionsContext = createContext<(task: TaskResponse) => ReactNode>(() => null);

function RetryMenuItem({ task, children }: { task: TaskResponse; children: ReactNode }) {
  return useRetryBlocked(task) ? null : children;
}

function QueueActionsCell({ row }: CellContext<typeof dataTableFeatures, TaskResponse, unknown>) {
  return useContext(QueueActionsContext)(row.original);
}
const progressCell: ColumnDef<typeof dataTableFeatures, TaskResponse>["cell"] = ({ row }) => <QueueProgress task={row.original} />;

export interface QueueTableProps {
  items: TaskResponse[];
  loading: boolean;
  failed: boolean;
  scope: QueueScope;
  progressTaskId: string | null;
  focusedId?: string;
  isActing: (task: TaskResponse) => boolean;
  isSelected: (taskId: string) => boolean;
  selectionDisabled: boolean;
  filtersDisabled: boolean;
  onToggleSelect: (task: TaskResponse) => void;
  onTogglePageSelection: () => void;
  onProgressChange: (taskId: string | null) => void;
  onSort: (field: TaskSortBy | null, direction: SortDirection | null) => void;
  onStatusFilter: (status: TaskStatus | null) => void;
  onKindFilter: (kind: TaskKind | null) => void;
  onStageFilter: (stage: string | null) => void;
  onWaitingReasonFilter: (reason: string | null, group?: string | null) => void;
  onDependencyFilter: (dependency: string | null) => void;
  onRecover: (task: TaskResponse) => void;
  onRerun: (task: TaskResponse) => void;
  onCancel: (task: TaskResponse) => void;
  onTrash: (task: TaskResponse) => void;
  onRestore: (task: TaskResponse) => void;
  onDelete: (task: TaskResponse) => void;
}

function statusTone(status: TaskStatus): StatusTone {
  switch (status) {
    case "queued": return "info";
    case "running": return "active";
    case "waiting": return "warning";
    case "succeeded": return "success";
    case "failed": return "failure";
    case "cancelled": return "neutral";
    default: return "neutral";
  }
}

/** One labeled primary action per display state, decided by task status. */
function primaryAction(task: TaskResponse): "cancel" | "retry" | "resume" | "trash" | null {
  if (ACTIVE_STATUSES.includes(task.status)) return "cancel";
  if (task.status === "failed") return "retry";
  if (task.status === "cancelled") return "resume";
  if (task.status === "succeeded") return "trash";
  return null;
}

export function QueueTable({ items, loading, failed, scope, progressTaskId, focusedId, isActing, isSelected, selectionDisabled,
  filtersDisabled, onToggleSelect, onTogglePageSelection, onProgressChange, onSort, onStatusFilter,
  onKindFilter, onStageFilter, onWaitingReasonFilter, onDependencyFilter, onRecover, onRerun,
  onCancel, onTrash, onRestore, onDelete }: QueueTableProps) {
  const { t } = useTranslation();

  const trigger = useRef<HTMLButtonElement>(null);
  const progressTask = items.find((task) => task.task_id === progressTaskId);
  const progressButton = useCallback(({ row: { original: task } }: CellContext<typeof dataTableFeatures, TaskResponse, unknown>) => (
    <Button type="button" variant="ghost" className="size-9 p-0" aria-haspopup="dialog"
      title={t("processingQueue.batchProgress")}
      aria-label={t("processingQueue.viewBatchProgress", { name: taskSubject(task) ?? task.task_id })}
      onClick={(event) => {
        trigger.current = event.currentTarget;
        onProgressChange(task.task_id);
      }}>
      <ListChecks aria-hidden="true" />
    </Button>
  ), [onProgressChange, t]);

  function menuItems(task: TaskResponse, context: boolean) {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    const acting = isActing(task);
    const action = primaryAction(task);
    return scope.view === "trash" ? <>
      <Item disabled={acting} onSelect={() => onRestore(task)}>{t("processingQueue.restore")}</Item>
      <Item data-variant="destructive" disabled={acting} onSelect={() => onDelete(task)}>{t("processingQueue.deletePermanently")}</Item>
    </> : <>
      {action === "retry" && isRecoverableTask(task) && focusedId !== task.task_id ? (
        <RetryMenuItem task={task}>
          <Item disabled={acting} onSelect={() => onRecover(task)}>{t("processingQueue.retryTaskScope")}</Item>
        </RetryMenuItem>
      ) : null}
      {action === "resume" && isRecoverableTask(task) ? <Item disabled={acting} onSelect={() => onRecover(task)}>{t("processingQueue.continue")}</Item> : null}
      {canPauseTask(task) ? <Item disabled={acting} onSelect={() => onRecover(task)}>{t("processingQueue.pauseTask")}</Item> : null}
      {canResumeTask(task) ? <Item disabled={acting} onSelect={() => onRecover(task)}>{t("processingQueue.resumePaused")}</Item> : null}
      {action === "cancel" ? <Item disabled={acting} onSelect={() => onCancel(task)}>{t("processingQueue.cancel")}</Item> : null}
      {isSourceRerunnableTask(task) ? <Item disabled={acting} onSelect={() => onRerun(task)}>{t("processingQueue.rerun")}</Item> : null}
      {action === "trash" || task.status === "failed" || task.status === "cancelled" ? <Item data-variant="destructive" disabled={acting} onSelect={() => onTrash(task)}>{t("processingQueue.trash")}</Item> : null}
    </>;
  }

  function renderActions(task: TaskResponse) {
    return <DropdownMenu>
      <DropdownMenuTrigger asChild><MenuTriggerButton data-theme="dark" aria-label={`${t("common.actions")}: ${taskSubject(task) ?? task.task_id}`} onClick={(event) => event.stopPropagation()} /></DropdownMenuTrigger>
      <DropdownMenuPortal>
        <DropdownMenuContent data-theme="dark" align="end" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(task, false)}</DropdownMenuContent>
      </DropdownMenuPortal>
    </DropdownMenu>;
  }

  const completed = scope.view === "completed";
  const trash = scope.view === "trash";
  const allOption = (label: string): QueueFilterOption => ({ label, value: null });
  const options = (labels: readonly string[], prefix: string): QueueFilterOption[] => labels.map((value) => ({ label: t(`${prefix}.${value}`), value }));
  // "Dependency unavailable" is one filter with a nested dependency submenu:
  // selecting a child narrows both the reason and the library dependency.
  const waitingOptions: QueueFilterOption[] = [
    allOption(t("processingQueue.allWaitingReasons")),
    { label: t("processingQueue.waitingReasons.dependency"), value: "dependency", children: [allOption(t("processingQueue.allDependencies")), ...options(QUEUE_DEPENDENCY_VALUES, "processingQueue.dependencies")] },
    ...QUEUE_WAITING_REASON_VALUES.filter((value) => value !== "dependency").map((value) => ({ label: t(`processingQueue.waitingReasons.${value}`), value })),
  ];

  function cycleSort(field: TaskSortBy) {
    const current = scope.sort;
    const preferred: SortDirection = TIME_SORT_FIELDS.includes(field) ? "desc" : "asc";
    if (current.field !== field) onSort(field, preferred);
    else if (current.direction === preferred) onSort(field, preferred === "desc" ? "asc" : "desc");
    else onSort(null, null);
  }

  type FilterSpec = {
    label: string;
    options: QueueFilterOption[];
    selected: string | null;
    active?: boolean;
    onSelect: (value: string | null, group?: string | null) => void;
  };

  function sortState(field: TaskSortBy): ColumnSortDirection {
    return scope.sort.field === field ? scope.sort.direction : "none";
  }
  function sortAriaLabel(field: TaskSortBy, label: string): string {
    const state = sortState(field);
    const stateLabel = state === "asc" ? t("processingQueue.sortedAscending") : state === "desc" ? t("processingQueue.sortedDescending") : t("processingQueue.notSorted");
    return `${t("processingQueue.sortBy", { column: label })}, ${stateLabel}`;
  }
  function filterControl(filter: FilterSpec) {
    return <QueueHeaderFilter label={filter.label} options={filter.options} selected={filter.selected} active={filter.active ?? filter.selected !== null} disabled={filtersDisabled} onSelect={filter.onSelect} />;
  }
  function sortableHead(field: TaskSortBy, label: string, filter?: FilterSpec) {
    const state = sortState(field);
    return <TableColumnHeader label={label} sort={{ direction: state, onSort: () => cycleSort(field), ariaLabel: sortAriaLabel(field, label) }} filter={filter ? filterControl(filter) : undefined} />;
  }
  const plainHead = (label: string) => <TableColumnHeader label={label} />;
  const emptyLabel = completed ? t("processingQueue.tabs.noCompletedTasks") : trash ? t("processingQueue.tabs.noTrashedTasks") : t("processingQueue.noTasks");
  const elapsedNow = useElapsedNow(items.some(taskElapsedTicks));
  const selectedOnPage = items.filter((task) => isSelected(task.task_id)).length;
  const pageSelected = items.length > 0 && selectedOnPage === items.length;
  const pagePartiallySelected = selectedOnPage > 0 && !pageSelected;
  const columns: ColumnDef<typeof dataTableFeatures, TaskResponse>[] = [
    {
      id: "selection",
      header: () => <Checkbox aria-label={t("processingQueue.selectPage")} checked={pagePartiallySelected ? "indeterminate" : pageSelected} disabled={selectionDisabled || items.length === 0} onCheckedChange={() => onTogglePageSelection()} />,
      cell: ({ row: { original: task } }) => <Checkbox aria-label={t("processingQueue.selectTaskNamed", { name: taskSubject(task) ?? t("processingQueue.unnamedTask") })} checked={isSelected(task.task_id)} disabled={selectionDisabled} onCheckedChange={() => onToggleSelect(task)} />,
    },
    {
      id: "batchProgress",
      header: "",
      cell: progressButton,
    },
    {
      id: "task",
      header: () => plainHead(t("processingQueue.task")),
      cell: ({ row: { original: task } }) => {
        const subject = taskSubject(task);
        const fileName = taskFileName(task);
        return <div className="min-w-0" data-testid="queue-task"><span className="block max-w-64 truncate" title={subject ?? undefined}>{subject ?? t("processingQueue.unnamedTask")}</span>{fileName && fileName !== subject ? <span className="block max-w-64 truncate text-xs text-muted-foreground" title={fileName}>{fileName}</span> : null}</div>;
      },
    },
    {
      id: "kind",
      header: () => sortableHead("kind", t("processingQueue.type"), { label: t("processingQueue.filterBy", { column: t("processingQueue.type") }), options: [allOption(t("processingQueue.allKinds")), ...options(TASK_KIND_VALUES, "processingQueue.kinds")], selected: scope.kind, onSelect: (value) => onKindFilter(value as TaskKind | null) }),
      cell: ({ row }) => <Badge>{t(`processingQueue.kinds.${row.original.kind}`)}</Badge>,
    },
    { id: "group_path", header: () => sortableHead("group_path", t("processingQueue.group")), cell: ({ row }) => <span className="block max-w-48 truncate" title={row.original.group_path ?? undefined}>{row.original.group_path || "--"}</span> },
  ];
  if (!trash) columns.push({
    id: "status",
    header: () => sortableHead("status", t("processingQueue.status"), scope.view === "processing" ? { label: t("processingQueue.filterBy", { column: t("processingQueue.status") }), options: [allOption(t("processingQueue.allStatuses")), ...options(PROCESSING_STATUS_FILTERS, "processingQueue.statuses")], selected: scope.status, onSelect: (value) => onStatusFilter(value as TaskStatus | null) } : undefined),
    cell: ({ row: { original: task } }) => <div className="flex flex-wrap items-center gap-1"><StatusBadge tone={statusTone(task.status)}>{t(`processingQueue.statuses.${task.status}`)}</StatusBadge>{isPauseRequested(task) ? <Badge>{t(`processingQueue.pauseStates.${task.pause_state ?? "paused"}`)}</Badge> : null}</div>,
  });
  if (completed) columns.push({
    id: "dependency",
    header: () => <TableColumnHeader label={t("processingQueue.dependency")} filter={filterControl({ label: t("processingQueue.filterBy", { column: t("processingQueue.dependency") }), options: [allOption(t("processingQueue.allDependencies")), ...options(QUEUE_DEPENDENCY_VALUES, "processingQueue.dependencies")], selected: scope.dependencyKey, onSelect: onDependencyFilter })} />,
    cell: ({ row }) => <span className="block max-w-48 truncate text-muted-foreground" title={row.original.dependency_key ?? undefined}>{libraryDependencyLabel(t, row.original.dependency_key ?? null)}</span>,
  });
  else columns.push(
    {
      id: "stage",
      header: () => sortableHead("stage", t("processingQueue.stage"), { label: t("processingQueue.filterBy", { column: t("processingQueue.stage") }), options: [allOption(t("processingQueue.allStages")), ...options(QUEUE_STAGE_FILTER_VALUES, "processingQueue.stages")], selected: scope.stage, onSelect: onStageFilter }),
      cell: ({ row }) => <span className="whitespace-nowrap text-muted-foreground">{taskStageLabel(t, row.original)}</span>,
    },
    {
      id: "progress",
      header: () => <TableColumnHeader label={t("processingQueue.progress")} filter={filterControl({ label: t("processingQueue.filterBy", { column: t("processingQueue.waitingReasonFilter") }), options: waitingOptions, selected: scope.waitingReason, active: scope.waitingReason !== null || scope.dependencyKey !== null, onSelect: (value, group) => {
        if (group != null) { onWaitingReasonFilter(group, value); return; }
        onWaitingReasonFilter(value);
        if (value !== "dependency") onDependencyFilter(null);
      } })} />,
      cell: progressCell,
    },
  );
  columns.push(
    { id: "error", header: () => plainHead(t("processingQueue.error")), cell: ({ row: { original: task } }) => {
      const errorStage = failureStageLabel(t, task.failure_stage);
      return <span className="block max-w-80 truncate text-muted-foreground" title={task.error_summary ?? undefined} data-testid="queue-error">{task.error_summary ? <>{errorStage}{errorStage ? " " : ""}{task.error_summary}</> : "--"}</span>;
    } },
    { id: "created_at", header: () => sortableHead("created_at", t("processingQueue.createdAt")), cell: ({ row }) => <span className="whitespace-nowrap text-muted-foreground">{formatTimestamp(row.original.created_at)}</span> },
    { id: "updated_at", header: () => sortableHead("updated_at", t("processingQueue.updatedAt")), cell: ({ row }) => <span className="whitespace-nowrap text-muted-foreground">{formatTimestamp(row.original.updated_at)}</span> },
  );
  if (completed) columns.push({ id: "completedAt", header: () => plainHead(t("processingQueue.completedAt")), cell: ({ row }) => <span className="whitespace-nowrap text-muted-foreground">{row.original.finished_at ? formatTimestamp(row.original.finished_at) : "--"}</span> });
  columns.push(
    { id: "elapsed", header: () => plainHead(t("processingQueue.elapsed")), cell: QueueTimingCell },
    { id: "actions", header: "", cell: QueueActionsCell },
  );
  const table = useTable({ features: dataTableFeatures, data: items, columns, getRowId: (task) => task.task_id });
  return <TimingNow value={elapsedNow}><QueueActionsContext value={renderActions}><div className="@container min-w-0 bg-card" data-testid="processing-queue-table">{renderTable(table, failed ? null : emptyLabel, "queue-task-row", {
    label: t("processingQueue.task"), busy: loading,
    tableProps: { className: "min-w-[88rem]" },
    renderHeader: (header) => {
      const content = header.column.columnDef.header;
      return typeof content === "function" ? content(header.getContext()) : content;
    },
    headerProps: (header) => {
      const field = header.column.id as TaskSortBy;
      const sortable = ["kind", "group_path", "status", "stage", "created_at", "updated_at"].includes(field);
      const state = sortable ? sortState(field) : "none";
      return { className: cn("whitespace-nowrap bg-muted", ["selection", "batchProgress", "actions"].includes(header.column.id) && "w-10", header.column.id === "error" && "min-w-24"), "aria-sort": sortable ? state === "asc" ? "ascending" : state === "desc" ? "descending" : "none" : undefined, title: header.column.id === "elapsed" ? t("processingQueue.elapsedHint") : undefined };
    },
    wrapRow: ({ original: task }, rowElement) => <ContextMenu key={task.task_id}>
      <RowContextMenuTrigger>{rowElement}</RowContextMenuTrigger>
      <ContextMenuPortal>
        <ContextMenuContent data-theme="dark" onClick={(event) => event.stopPropagation()}>{menuItems(task, true)}</ContextMenuContent>
      </ContextMenuPortal>
    </ContextMenu>,
  })}</div></QueueActionsContext>
    {progressTask ? <QueueExpandedRow key={progressTask.task_id} task={progressTask} active={ACTIVE_STATUSES.includes(progressTask.status)}
      isActing={isActing(progressTask)} onRetry={focusedId === progressTask.task_id ? undefined : onRecover}
      dialog={{ onClose: () => onProgressChange(null), restoreFocus: () => trigger.current?.focus({ preventScroll: true }) }} /> : null}
  </TimingNow>;
}
