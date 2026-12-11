import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuPortal, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal, DropdownMenuTrigger, MenuTriggerButton, RowContextMenuTrigger } from "@cloudiful/ui/menu";
import { useTable, type CellContext, type ColumnDef } from "@tanstack/react-table";
import { createContext, useContext, useMemo, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { StatusBadge } from "@/components/common/status-badge";
import { useResolvedTheme } from "@/hooks/use-preferences";
import type { GitProviderConnection } from "@/services/api";

import { gitTableFeatures, renderTable } from "./table";

const ConnectionActionsContext = createContext<(connection: GitProviderConnection) => ReactNode>(() => null);

function ConnectionActionsCell({ row }: CellContext<typeof gitTableFeatures, GitProviderConnection, unknown>) {
  return useContext(ConnectionActionsContext)(row.original);
}

export function ConnectionsTable({
  connections,
  canManage,
  busyKey,
  onToggle,
}: {
  connections: GitProviderConnection[];
  canManage: boolean;
  busyKey: string | null;
  onToggle: (connection: GitProviderConnection) => void;
}) {
  const { t } = useTranslation();
  const theme = useResolvedTheme();

  function menuItems(connection: GitProviderConnection, context: boolean) {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    return <Item disabled={busyKey === connection.connection_key} onSelect={() => onToggle(connection)}>{connection.disabled ? t("groups.gitSources.enable") : t("groups.gitSources.disable")}</Item>;
  }

  function renderActions(connection: GitProviderConnection) {
    return canManage ? <DropdownMenu>
      <DropdownMenuTrigger asChild><MenuTriggerButton data-theme={theme} aria-label={`${t("common.actions")}: ${connection.display_name}`} onClick={(event) => event.stopPropagation()} /></DropdownMenuTrigger>
      <DropdownMenuPortal><DropdownMenuContent data-theme={theme} align="end" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(connection, false)}</DropdownMenuContent></DropdownMenuPortal>
    </DropdownMenu> : null;
  }

  const columns = useMemo<ColumnDef<typeof gitTableFeatures, GitProviderConnection>[]>(() => [
    {
      accessorKey: "display_name",
      header: t("groups.gitSources.connectionName"),
      cell: ({ row }) => (
        <div className="grid gap-0.5">
          <span className="text-sm font-medium">{row.original.display_name}</span>
          <span className="font-mono text-xs text-muted-foreground">{row.original.connection_key}</span>
        </div>
      ),
    },
    {
      accessorKey: "provider",
      header: t("groups.gitSources.provider"),
      cell: ({ row }) => <span className="text-sm capitalize">{row.original.provider}</span>,
    },
    {
      accessorKey: "mode",
      header: t("groups.gitSources.connectionMode"),
      cell: ({ row }) => <span className="text-sm">{row.original.mode}</span>,
    },
    {
      accessorKey: "base_url",
      header: t("groups.gitSources.connectionBaseUrl"),
      cell: ({ row }) => <span className="font-mono text-xs">{row.original.base_url}</span>,
    },
    {
      id: "credentials",
      header: t("groups.gitSources.connectionCredentials"),
      cell: ({ row }) => (
        <span className="text-xs">
          {row.original.has_read_credential
            ? t("groups.gitSources.readCredentialPresent")
            : t("groups.gitSources.readCredentialAbsent")}
          {" · "}
          {row.original.has_webhook_secret
            ? t("groups.gitSources.webhookSecretPresent")
            : t("groups.gitSources.webhookSecretAbsent")}
        </span>
      ),
    },
    {
      id: "state",
      header: t("groups.gitSources.state"),
      cell: ({ row }) => (
        <StatusBadge tone={row.original.disabled ? "neutral" : "success"}>
          {row.original.disabled ? t("groups.gitSources.connectionDisabled") : t("groups.gitSources.connectionEnabled")}
        </StatusBadge>
      ),
    },
    {
      id: "actions",
      header: "",
      cell: ConnectionActionsCell,
    },
  ], [busyKey, canManage, onToggle, t]);

  const table = useTable({
    features: gitTableFeatures,
    data: connections,
    columns,
    getRowId: (connection) => connection.connection_key,
  });

  return <ConnectionActionsContext value={renderActions}><div className="min-w-0" data-testid="git-connections-table">{renderTable(table, t("groups.gitSources.emptyConnections"), "git-connection-row", {
    headerProps: (header) => ({ className: header.column.id === "actions" ? "w-10" : undefined }),
    wrapRow: ({ original: connection }, rowElement) => canManage ? <ContextMenu key={connection.connection_key}>
      <RowContextMenuTrigger>{rowElement}</RowContextMenuTrigger>
      <ContextMenuPortal><ContextMenuContent data-theme={theme} onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(connection, true)}</ContextMenuContent></ContextMenuPortal>
    </ContextMenu> : rowElement,
  })}</div></ConnectionActionsContext>;
}
