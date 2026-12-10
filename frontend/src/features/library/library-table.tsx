import { useTable, type ColumnDef } from "@tanstack/react-table";
import { ChevronDown, ChevronRight, FileText, MoreHorizontal, RefreshCcw, RefreshCw, Unlink, Users } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { StatusBadge, type StatusTone } from "@/components/common/status-badge";
import { TablePagination } from "@/components/common/table-pagination";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { formatBytes, formatTimestamp } from "@/lib/format";
import { cn } from "@/lib/utils";
import { visibilityLabel } from "@/lib/visibility-label";
import type { GroupPageResponse, GroupResponse, LibraryResourceSortBy, Pagination } from "@/services/api";

import { canMutateEntry, libraryStatusLabel, type ExplorerEntry, type GroupExplorerEntry, type LibraryBrowserEntry } from "./library-model";

const TYPE_KEYS: Record<LibraryBrowserEntry["kind"], string> = {
  group: "groups.groupType",
  folder: "library.folderType",
  file: "library.fileType",
};

function statusTone(status: string): StatusTone {
  if (status === "succeeded") return "success";
  if (status === "failed") return "failure";
  return "neutral";
}

export interface LibraryTableProps {
  groupPath: string;
  groupEntries: GroupExplorerEntry[];
  childPage: GroupPageResponse | null;
  entries: ExplorerEntry[];
  loading: boolean;
  error: unknown;
  pagination: Pagination | null;
  selectedFolderId: string | null;
  expandedKeys: Record<string, boolean>;
  selectedKeys: Set<string>;
  unavailableFileIds: string[];
  retryingFileIds: string[];
  reprocessingFileIds: string[];
  releasingFileIds: string[];
  sortBy: LibraryResourceSortBy;
  sortDirection: "asc" | "desc";
  resourceQuery: string;
  statusFilter: string | null;
  /** A child-group search is active, so an empty table means no child matched. */
  childSearchActive?: boolean;
  childrenUnavailable?: boolean;
  onToggleSelect: (key: string) => void;
  onToggleFolder: (id: string | null) => void;
  onOpenEntry: (entry: ExplorerEntry) => void;
  onPreviewEntry: (entry: ExplorerEntry) => void;
  onEditSource: (entry: ExplorerEntry) => void;
  onMoveEntry: (entry: ExplorerEntry) => void;
  onDeleteEntry: (entry: ExplorerEntry) => void;
  onSyncSource: (folderId: string | null) => void;
  onReleaseSource: (fileId: string, filename: string) => void;
  onRetryFile: (fileId: string) => void;
  onReprocessFile: (fileId: string) => void;
  onRefresh: () => void;
  onSort: (field: LibraryResourceSortBy, direction: "asc" | "desc") => void;
  onPage: (page: number) => void;
  onPageSize: (size: number) => void;
  onOpenGroup: (group: GroupResponse) => void;
  onEditGroup: (group: GroupResponse) => void;
  onMoveGroup: (group: GroupResponse) => void;
  onDeleteGroup: (group: GroupResponse) => void;
  onChildPage: (page: number) => void;
  onChildPageSize: (size: number) => void;
  canRetryFile: (entry: ExplorerEntry) => boolean;
  canRelease: (entry: ExplorerEntry) => boolean;
  canReprocess: (entry: ExplorerEntry) => boolean;
}

interface ContextMenuState {
  x: number;
  y: number;
  entry: ExplorerEntry;
}

export function LibraryTable(props: LibraryTableProps) {
  const { t } = useTranslation();
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);

  useEffect(() => {
    if (!contextMenu) return;
    const close = () => setContextMenu(null);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("click", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [contextMenu]);

  const selectableEntries = useMemo(() => props.entries.filter(canMutateEntry), [props.entries]);
  const allSelected = selectableEntries.length > 0 && selectableEntries.every((entry) => props.selectedKeys.has(entry.key));
  const rows = useMemo<LibraryBrowserEntry[]>(() => [...props.groupEntries, ...props.entries], [props.groupEntries, props.entries]);

  function openEntry(entry: ExplorerEntry) {
    if (entry.kind === "folder") props.onOpenEntry(entry);
    else if (entry.isSourceConfigFile) props.onEditSource(entry);
    else props.onPreviewEntry(entry);
  }

  function openMenu(event: React.MouseEvent, entry: ExplorerEntry) {
    event.preventDefault();
    event.stopPropagation();
    setContextMenu({ x: event.clientX, y: event.clientY, entry });
  }

  function sortHeader(field: LibraryResourceSortBy, label: string) {
    return <button type="button" className="inline-flex items-center gap-1" onClick={() => props.onSort(field, props.sortBy === field && props.sortDirection === "asc" ? "desc" : "asc")}>{label}</button>;
  }

  const columns: ColumnDef<typeof dataTableFeatures, LibraryBrowserEntry>[] = [
    {
      id: "selection",
      header: () => <Checkbox aria-label={t("library.selectAll")} checked={allSelected} disabled={selectableEntries.length === 0} onCheckedChange={() => {
        for (const entry of selectableEntries) {
          if (allSelected === props.selectedKeys.has(entry.key)) props.onToggleSelect(entry.key);
        }
      }} />,
      cell: ({ row: { original: entry } }) => entry.kind !== "group" && canMutateEntry(entry)
        ? <Checkbox aria-label={entry.name} checked={props.selectedKeys.has(entry.key)} onCheckedChange={() => props.onToggleSelect(entry.key)} /> : null,
    },
    {
      id: "name",
      header: () => sortHeader("name", t("library.filename")),
      cell: ({ row: { original: entry } }) => entry.kind === "group" ? (
        <button type="button" className="inline-flex min-w-0 max-w-full items-center gap-1.5 text-left" onClick={() => props.onOpenGroup(entry.group)}>
          <Users aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <span className="truncate text-sm font-semibold">{entry.name}</span>
        </button>
      ) : (
        <div className="flex min-w-0 items-start gap-1.5" style={{ paddingLeft: `${entry.depth * 12}px` }}>
          {entry.kind === "folder" ? (
            <Button type="button" variant="ghost" size="icon-sm" aria-label={entry.name} aria-expanded={props.expandedKeys[entry.id ?? "__root__"] === true} onClick={() => props.onToggleFolder(entry.id)}>
              {props.expandedKeys[entry.id ?? "__root__"] ? <ChevronDown aria-hidden="true" /> : <ChevronRight aria-hidden="true" />}
              <span className="sr-only">{entry.name}</span>
            </Button>
          ) : <FileText aria-hidden="true" className="mt-1.5 size-4 shrink-0 text-muted-foreground" />}
          <button type="button" className="min-w-0 flex-1 text-left" onClick={() => openEntry(entry)} onDoubleClick={() => props.onOpenEntry(entry)}>
            <span className="block truncate text-sm font-semibold">{entry.name}</span>
            {entry.kind === "folder" ? <span className="block text-xs text-muted-foreground">{t("library.treeCounts", { folders: entry.childFolderCount, files: entry.fileCount })}</span> : null}
          </button>
        </div>
      ),
    },
    { id: "type", header: t("library.typeLabel"), cell: ({ row }) => <span className="text-sm text-muted-foreground">{t(TYPE_KEYS[row.original.kind])}</span> },
    {
      id: "status",
      header: () => sortHeader("status", t("library.statusLabel")),
      cell: ({ row: { original: entry } }) => entry.kind === "group" ? <Badge variant="secondary">{visibilityLabel(t, entry.visibility)}</Badge>
        : entry.kind === "folder" ? <span className="text-sm text-muted-foreground">{entry.processingCount > 0 ? t("library.folderProcessing", { count: entry.processingCount }) : "-"}</span>
          : (
            <span className="inline-flex items-center gap-1.5">
              <StatusBadge tone={statusTone(entry.ingestStatus)} title={entry.errorMessage ?? undefined}>{libraryStatusLabel(t, entry.ingestStatus)}</StatusBadge>
              {props.unavailableFileIds.includes(entry.id) ? <Unlink aria-hidden="true" className="size-3.5 text-muted-foreground" /> : null}
              {props.canRetryFile(entry) ? <Button type="button" variant="ghost" size="icon-sm" aria-label={t("common.retry")} aria-busy={props.retryingFileIds.includes(entry.id)} onClick={() => props.onRetryFile(entry.id)}><RefreshCw aria-hidden="true" className={cn(props.retryingFileIds.includes(entry.id) && "animate-spin")} /></Button> : null}
              {props.canReprocess(entry) ? <Button type="button" variant="ghost" size="icon-sm" aria-label={t("library.reprocess")} aria-busy={props.reprocessingFileIds.includes(entry.id)} onClick={() => props.onReprocessFile(entry.id)}><RefreshCcw aria-hidden="true" className={cn(props.reprocessingFileIds.includes(entry.id) && "animate-spin")} /></Button> : null}
            </span>
          ),
    },
    { id: "size", header: () => sortHeader("size", t("library.sizeLabel")), cell: ({ row }) => <span className="tabular-nums text-sm text-muted-foreground">{row.original.kind === "file" ? formatBytes(row.original.sizeBytes) : "-"}</span> },
    { id: "updated_at", header: () => sortHeader("updated_at", t("library.updatedColumn")), cell: ({ row }) => <span className="whitespace-nowrap text-sm text-muted-foreground">{row.original.updatedAt ? formatTimestamp(row.original.updatedAt) : "-"}</span> },
    {
      id: "actions",
      header: t("common.actions"),
      cell: ({ row: { original: entry } }) => (
        <DropdownMenu>
          <DropdownMenuTrigger asChild><Button type="button" variant="ghost" size="icon-sm" aria-label={t("common.actions")}><MoreHorizontal aria-hidden="true" /></Button></DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {entry.kind === "group" ? <>
              <DropdownMenuItem onSelect={() => props.onOpenGroup(entry.group)}>{t("common.open")}</DropdownMenuItem>
              <DropdownMenuItem onSelect={() => props.onEditGroup(entry.group)}>{t("common.edit")}</DropdownMenuItem>
              <DropdownMenuItem onSelect={() => props.onMoveGroup(entry.group)}>{t("common.move")}</DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive" onSelect={() => props.onDeleteGroup(entry.group)}>{t("common.delete")}</DropdownMenuItem>
            </> : <>
              <DropdownMenuItem onSelect={() => openEntry(entry)}>{entry.kind === "folder" ? t("common.open") : entry.isSourceConfigFile ? t("library.editSourceConfig") : t("library.preview")}</DropdownMenuItem>
              {entry.kind === "folder" && entry.isSourceFolder ? <DropdownMenuItem onSelect={() => props.onSyncSource(entry.id)}>{t("sources.sync")}</DropdownMenuItem> : null}
              {entry.kind === "file" && props.canReprocess(entry) ? <DropdownMenuItem onSelect={() => props.onReprocessFile(entry.id)}>{t("library.reprocess")}</DropdownMenuItem> : null}
              {entry.kind === "file" && props.canRelease(entry) ? <DropdownMenuItem onSelect={() => props.onReleaseSource(entry.id, entry.name)}>{t("library.releaseSource")}</DropdownMenuItem> : null}
              {canMutateEntry(entry) ? <>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={() => props.onMoveEntry(entry)}>{t("common.move")}</DropdownMenuItem>
                <DropdownMenuItem variant="destructive" onSelect={() => props.onDeleteEntry(entry)}>{t("common.delete")}</DropdownMenuItem>
              </> : null}
            </>}
          </DropdownMenuContent>
        </DropdownMenu>
      ),
    },
  ];
  const table = useTable({ features: dataTableFeatures, data: rows, columns, getRowId: (entry) => entry.key });
  const errorMessage = props.error instanceof Error ? props.error.message : props.error ? t("library.loadFailed") : null;
  const emptyLabel = props.loading ? t("common.loading") : props.childrenUnavailable ? "" : props.resourceQuery || props.statusFilter
    ? t("library.noMatchingResources") : props.childSearchActive ? t("groups.noMatchingChildren") : t("library.emptyFolderMessage");

  return (
    <div className="grid min-w-0 gap-2">
      {contextMenu ? (
        <div role="menu" aria-label={t("common.actions")} className="fixed z-50 grid w-56 gap-0.5 rounded-md border bg-popover p-1 text-popover-foreground shadow-md" style={{ left: contextMenu.x, top: contextMenu.y }}>
          <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm hover:bg-accent" onClick={() => { openEntry(contextMenu.entry); setContextMenu(null); }}>{contextMenu.entry.kind === "file" && contextMenu.entry.isSourceConfigFile ? t("library.editSourceConfig") : contextMenu.entry.kind === "folder" ? t("library.openFolder") : t("library.preview")}</button>
          <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm hover:bg-accent" onClick={() => { props.onRefresh(); setContextMenu(null); }}>{t("sources.refresh")}</button>
          {contextMenu.entry.kind === "folder" && contextMenu.entry.isSourceFolder ? <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm hover:bg-accent" onClick={() => { props.onSyncSource(contextMenu.entry.id); setContextMenu(null); }}>{t("sources.sync")}</button> : null}
          {contextMenu.entry.kind === "file" && props.canRetryFile(contextMenu.entry) ? <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm hover:bg-accent" onClick={() => { props.onRetryFile(contextMenu.entry.id as string); setContextMenu(null); }}>{t("common.retry")}</button> : null}
          {contextMenu.entry.kind === "file" && props.canReprocess(contextMenu.entry) ? <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm hover:bg-accent" onClick={() => { props.onReprocessFile(contextMenu.entry.id as string); setContextMenu(null); }}>{t("library.reprocess")}</button> : null}
          {contextMenu.entry.kind === "file" && props.canRelease(contextMenu.entry) ? <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm hover:bg-accent" onClick={() => { props.onReleaseSource(contextMenu.entry.id as string, contextMenu.entry.name); setContextMenu(null); }}>{t("library.releaseSource")}</button> : null}
          {canMutateEntry(contextMenu.entry) ? <>
            <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm hover:bg-accent" onClick={() => { props.onMoveEntry(contextMenu.entry); setContextMenu(null); }}>{t("common.move")}</button>
            <button type="button" role="menuitem" className="rounded px-2 py-1.5 text-left text-sm text-destructive hover:bg-accent" onClick={() => { props.onDeleteEntry(contextMenu.entry); setContextMenu(null); }}>{t("common.delete")}</button>
          </> : null}
        </div>
      ) : null}
      {errorMessage ? <div role="alert" className="flex flex-wrap items-center gap-2 rounded-md border border-destructive/40 p-3 text-sm"><span>{errorMessage}</span><Button type="button" size="sm" variant="outline" onClick={props.onRefresh}>{t("common.retry")}</Button></div> : null}
      {renderTable(table, <span data-testid={!props.loading && !props.childrenUnavailable ? "library-empty" : undefined}>{emptyLabel}</span>, "library-entry-row", {
        label: t("library.filename"),
        busy: props.loading,
        tableProps: { "data-testid": "library-table", className: "min-w-[48rem] table-fixed" },
        colGroup: <colgroup><col className="w-10" /><col className="w-[34%]" /><col className="w-20" /><col className="w-[22%]" /><col className="w-24" /><col className="w-40" /><col className="w-16" /></colgroup>,
        rowProps: ({ original: entry }) => entry.kind === "group" ? { "data-testid": "library-group-row" } : {
          "data-testid": "library-entry-row", "data-kind": entry.kind, "data-depth": entry.depth,
          "data-selected": props.selectedKeys.has(entry.key) ? "" : undefined,
          "data-folder-current": entry.kind === "folder" && entry.id === props.selectedFolderId ? "" : undefined,
          className: cn(props.selectedKeys.has(entry.key) && "bg-muted/50"),
          onContextMenu: (event) => openMenu(event, entry),
        },
      })}
      {props.pagination ? <TablePagination pagination={props.pagination} onPage={props.onPage} onPageSize={props.onPageSize} /> : null}
      {props.childPage && props.childPage.pagination.total_pages > 1 ? <TablePagination pagination={props.childPage.pagination} onPage={props.onChildPage} onPageSize={props.onChildPageSize} /> : null}
    </div>
  );
}
