import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuPortal, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal, DropdownMenuTrigger, MenuTriggerButton, RowContextMenuTrigger } from "@cloudiful/ui/menu";
import { useTable, type CellContext, type ColumnDef } from "@tanstack/react-table";
import { createContext, useContext, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { TablePagination } from "@/components/common/table-pagination";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useResolvedTheme } from "@/hooks/use-preferences";
import type { GroupMemberResponse, MemberSortBy } from "@/services/api";

import { membershipRoleLabel } from "./group-labels";
import { roleBadgeVariant } from "./permissions";
import { useGroupWorkspaceContext } from "./group-workspace";

const COLUMNS: Array<{ field: MemberSortBy; labelKey: string }> = [
  { field: "login_name", labelKey: "adminUsers.loginName" },
  { field: "display_name", labelKey: "adminUsers.displayName" },
  { field: "role", labelKey: "members.role" },
];
const MemberActionsContext = createContext<(member: GroupMemberResponse) => ReactNode>(() => null);

function MemberActionsCell({ row }: CellContext<typeof dataTableFeatures, GroupMemberResponse, unknown>) {
  return useContext(MemberActionsContext)(row.original);
}

export function GroupMembersPage() {
  const { t } = useTranslation();
  const state = useGroupWorkspaceContext();
  const theme = useResolvedTheme();

  function menuItems(member: GroupMemberResponse, context: boolean) {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    return <>
      <Item onSelect={() => state.openEditMember(member)}>{t("common.edit")}</Item>
      <Item data-variant="destructive" onSelect={() => state.requestRemoveMember(member)}>{t("common.delete")}</Item>
    </>;
  }

  function renderActions(member: GroupMemberResponse) {
    return <DropdownMenu>
      <DropdownMenuTrigger asChild><MenuTriggerButton data-theme={theme} aria-label={`${t("common.actions")}: ${member.login_name}`} onClick={(event) => event.stopPropagation()} /></DropdownMenuTrigger>
      <DropdownMenuPortal><DropdownMenuContent data-theme={theme} align="end" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(member, false)}</DropdownMenuContent></DropdownMenuPortal>
    </DropdownMenu>;
  }

  const columns: ColumnDef<typeof dataTableFeatures, GroupMemberResponse>[] = COLUMNS.map((column) => ({
    id: column.field,
    header: () => <button type="button" className="inline-flex items-center gap-1" onClick={() => state.setMemberSort(column.field, state.memberSort?.field === column.field && state.memberSort.direction === "asc" ? "desc" : "asc")}>
      {t(column.labelKey)}{state.memberSort?.field === column.field ? (state.memberSort.direction === "asc" ? " ↑" : " ↓") : ""}
    </button>,
    cell: ({ row: { original: member } }) => column.field === "role" ? <Badge variant={roleBadgeVariant(member.role)}>{membershipRoleLabel(t, member.role)}</Badge>
      : <span className={column.field === "login_name" ? "font-mono text-xs" : "text-sm"}>{column.field === "login_name" ? member.login_name : member.display_name}</span>,
  }));
  if (state.canManage) columns.push({ id: "actions", header: "", cell: MemberActionsCell });
  const table = useTable({ features: dataTableFeatures, data: state.members, columns, getRowId: (member) => member.login_name });

  return (
    <div className="grid min-w-0 gap-2" data-testid="group-members">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="text-base font-semibold">{t("groups.membersTitle")}</h2>
          <Input className="w-56" value={state.memberSearch} aria-label={t("members.searchUserPlaceholder")} placeholder={t("members.searchUserPlaceholder")} data-testid="members-search" onChange={(event) => state.setMemberSearch(event.target.value)} />
        </div>
        {state.canManage ? <Button type="button" size="sm" data-testid="members-add" onClick={state.openCreateMember}>{t("members.add")}</Button> : null}
      </div>
      {state.membersError ? <div role="alert" className="flex flex-wrap items-center gap-2 rounded-md border border-destructive/40 p-3 text-sm">
        <span>{t("groups.membersLoadFailed")}</span>
        <Button size="sm" variant="outline" disabled={state.membersFetching} onClick={state.retryMembers}>{t("common.retry")}</Button>
      </div> : null}
      <MemberActionsContext value={renderActions}>{renderTable(table, state.membersLoading && state.members.length === 0 ? t("common.loading") : state.membersError ? "" : t(state.memberSearch.trim() ? "members.noMatches" : "members.empty"), "members-row", {
        label: t("groups.membersTitle"),
        busy: state.membersLoading,
        tableProps: { "data-testid": "members-table" },
        headerProps: (header) => ({ className: header.column.id === "actions" ? "w-10" : undefined }),
        wrapRow: ({ original: member }, rowElement) => state.canManage ? <ContextMenu key={member.login_name}>
          <RowContextMenuTrigger>{rowElement}</RowContextMenuTrigger>
          <ContextMenuPortal><ContextMenuContent data-theme={theme} onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(member, true)}</ContextMenuContent></ContextMenuPortal>
        </ContextMenu> : rowElement,
      })}</MemberActionsContext>
      {state.memberPage ? <TablePagination pagination={state.memberPage} onPage={state.setMemberPage} onPageSize={state.setPageSize} /> : null}
    </div>
  );
}
