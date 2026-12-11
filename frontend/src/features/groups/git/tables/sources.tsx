import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuPortal, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal, DropdownMenuTrigger, MenuTriggerButton, RowContextMenuTrigger } from "@cloudiful/ui/menu";
import { useTable, type CellContext, type ColumnDef } from "@tanstack/react-table";
import { createContext, useContext, useMemo, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { StatusBadge } from "@/components/common/status-badge";
import { useResolvedTheme } from "@/hooks/use-preferences";
import type { GitRepositorySource } from "@/services/api";
import { formatTimestamp } from "@/lib/format";

import { GitIndexStatusBadge, gitSkipTotal, shortSha } from "../presentation";
import { gitTableFeatures, renderTable } from "./table";

const SourceActionsContext = createContext<(source: GitRepositorySource) => ReactNode>(() => null);

function SourceActionsCell({ row }: CellContext<typeof gitTableFeatures, GitRepositorySource, unknown>) {
  return useContext(SourceActionsContext)(row.original);
}

export function SourcesTable({
  sources,
  canManage,
  busyKey,
  onSelect,
  onSync,
  onRebuild,
  onEdit,
  onToggleEnabled,
  onWebhook,
  onDelete,
}: {
  sources: GitRepositorySource[];
  canManage: boolean;
  busyKey: string | null;
  onSelect: (source: GitRepositorySource) => void;
  onSync: (source: GitRepositorySource) => void;
  onRebuild: (source: GitRepositorySource) => void;
  onEdit: (source: GitRepositorySource) => void;
  onToggleEnabled: (source: GitRepositorySource) => void;
  onWebhook: (source: GitRepositorySource) => void;
  onDelete: (source: GitRepositorySource) => void;
}) {
  const { t } = useTranslation();
  const theme = useResolvedTheme();

  function menuItems(source: GitRepositorySource, context: boolean) {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    const busy = busyKey === source.repository_key;
    return <>
      <Item onSelect={() => onSelect(source)}>{t("groups.gitSources.browse")}</Item>
      {canManage ? <>
        <Item disabled={busy || !source.enabled} onSelect={() => onSync(source)}>{t("groups.gitSources.sync")}</Item>
        <Item disabled={busy} onSelect={() => onRebuild(source)}>{t("groups.gitSources.rebuild")}</Item>
        <Item onSelect={() => onEdit(source)}>{t("common.edit")}</Item>
        <Item onSelect={() => onWebhook(source)}>{t("groups.gitSources.webhook")}</Item>
        <Item disabled={busy} onSelect={() => onToggleEnabled(source)}>{source.enabled ? t("groups.gitSources.disable") : t("groups.gitSources.enable")}</Item>
        <Item data-variant="destructive" disabled={busy} onSelect={() => onDelete(source)}>{t("groups.gitSources.delete")}</Item>
      </> : null}
    </>;
  }

  function renderActions(source: GitRepositorySource) {
    return <DropdownMenu>
      <DropdownMenuTrigger asChild><MenuTriggerButton data-theme={theme} aria-label={`${t("common.actions")}: ${source.owner}/${source.name}`} onClick={(event) => event.stopPropagation()} /></DropdownMenuTrigger>
      <DropdownMenuPortal><DropdownMenuContent data-theme={theme} align="end" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(source, false)}</DropdownMenuContent></DropdownMenuPortal>
    </DropdownMenu>;
  }

  const columns = useMemo<ColumnDef<typeof gitTableFeatures, GitRepositorySource>[]>(() => {
    const base: ColumnDef<typeof gitTableFeatures, GitRepositorySource>[] = [
      {
        id: "repository",
        header: t("groups.gitSources.repository"),
        cell: ({ row }) => (
          <button
            type="button"
            className="grid min-w-48 max-w-72 gap-0.5 text-left"
            onClick={() => onSelect(row.original)}
          >
            <span className="truncate text-sm font-medium">{row.original.owner}/{row.original.name}</span>
            <span className="truncate font-mono text-xs text-muted-foreground">
              {row.original.canonical_url}
            </span>
          </button>
        ),
      },
      {
        accessorKey: "provider",
        header: t("groups.gitSources.provider"),
        cell: ({ row }) => <span className="text-sm capitalize">{row.original.provider}</span>,
      },
      {
        id: "ref",
        header: t("groups.gitSources.ref"),
        cell: ({ row }) => (
          <div className="grid gap-0.5">
            <span className="font-mono text-xs">{row.original.version.ref_name}</span>
            {row.original.version.commit_sha ? (
              <span className="font-mono text-xs text-muted-foreground">
                {t("groups.gitSources.configuredPin")}: {shortSha(row.original.version.commit_sha, 10)}
              </span>
            ) : null}
          </div>
        ),
      },
      {
        id: "state",
        header: t("groups.gitSources.state"),
        cell: ({ row }) => (
          <div className="flex flex-wrap items-center gap-1">
            <GitIndexStatusBadge status={row.original.index_status} />
            {row.original.refresh_pending ? (
              <StatusBadge tone="info">{t("groups.gitSources.refreshPending")}</StatusBadge>
            ) : null}
            {row.original.deletion_pending ? (
              <StatusBadge tone="warning">{t("groups.gitSources.deletionPending")}</StatusBadge>
            ) : null}
            {row.original.last_error_code ? (
              <StatusBadge tone="failure" title={row.original.last_error_code}>
                {row.original.last_error_code}
              </StatusBadge>
            ) : null}
          </div>
        ),
      },
      {
        id: "sha",
        header: t("groups.gitSources.sha"),
        cell: ({ row }) => (
          <div className="grid gap-0.5 whitespace-nowrap font-mono text-xs">
            <span>{t("groups.gitSources.targetSha")}: {shortSha(row.original.checkpoint.target_commit_sha, 10)}</span>
            <span>{t("groups.gitSources.indexedSha")}: {shortSha(row.original.checkpoint.indexed_commit_sha, 10)}</span>
          </div>
        ),
      },
      {
        id: "refresh",
        header: t("groups.gitSources.refresh"),
        cell: ({ row }) => (
          <div className="grid gap-0.5 whitespace-nowrap text-xs">
            <span>
              {row.original.interval_seconds
                ? t("groups.gitSources.intervalEvery", { seconds: row.original.interval_seconds })
                : t("groups.gitSources.manualOnly")}
            </span>
            <span className="text-muted-foreground">
              {row.original.webhook_enabled ? t("groups.gitSources.webhookOn") : t("groups.gitSources.webhookOff")}
            </span>
          </div>
        ),
      },
      {
        id: "skipped",
        header: t("groups.gitSources.skipped"),
        cell: ({ row }) => <span className="text-sm">{gitSkipTotal(row.original)}</span>,
      },
      {
        accessorKey: "updated_at",
        header: t("groups.gitSources.updated"),
        cell: ({ row }) => <span className="whitespace-nowrap text-xs">{formatTimestamp(row.original.updated_at)}</span>,
      },
      {
        id: "actions",
        header: "",
        cell: SourceActionsCell,
      },
    ];
    return base;
  }, [busyKey, canManage, onDelete, onEdit, onRebuild, onSelect, onSync, onToggleEnabled, onWebhook, t]);

  const table = useTable({
    features: gitTableFeatures,
    data: sources,
    columns,
    getRowId: (source) => source.repository_key,
  });

  return <SourceActionsContext value={renderActions}><div className="min-w-0" data-testid="git-sources-table">{renderTable(table, t("groups.gitSources.empty"), "git-source-row", {
    headerProps: (header) => ({ className: header.column.id === "actions" ? "w-10" : undefined }),
    wrapRow: ({ original: source }, rowElement) => <ContextMenu key={source.repository_key}>
      <RowContextMenuTrigger>{rowElement}</RowContextMenuTrigger>
      <ContextMenuPortal><ContextMenuContent data-theme={theme} onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(source, true)}</ContextMenuContent></ContextMenuPortal>
    </ContextMenu>,
  })}</div></SourceActionsContext>;
}
