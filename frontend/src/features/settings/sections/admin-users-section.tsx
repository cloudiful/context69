import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuPortal, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal, DropdownMenuTrigger, MenuTriggerButton, RowContextMenuTrigger } from "@cloudiful/ui/menu";
import { useTable, type CellContext, type ColumnDef } from "@tanstack/react-table";
import { ArrowDown, ArrowUp, Search } from "lucide-react";
import { createContext, useContext, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { ConfirmDialog } from "@/components/common/confirm-dialog";
import { SettingsBlock, SettingsSection } from "@/components/common/settings-section";
import { TablePagination } from "@/components/common/table-pagination";
import { TextField } from "@/components/common/text-field";
import { ToggleField } from "@/components/common/toggle-field";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group";
import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { useResolvedTheme } from "@/hooks/use-preferences";
import { SettingsGate } from "@/features/settings/settings-gate";
import { useSettings } from "@/features/settings/settings-context";
import { formatTimestamp } from "@/lib/format";
import type { AdminUserResponse, AdminUserSortBy } from "@/services/api";

type SortField = Extract<AdminUserSortBy, "login_name" | "display_name" | "created_at">;
const UserActionsContext = createContext<(user: AdminUserResponse) => ReactNode>(() => null);

function UserActionsCell({ row }: CellContext<typeof dataTableFeatures, AdminUserResponse, unknown>) {
  return useContext(UserActionsContext)(row.original);
}

export function AdminUsersSection() {
  const { t } = useTranslation();
  const { adminUsers } = useSettings();
  const theme = useResolvedTheme();

  const [createOpen, setCreateOpen] = useState(false);
  const [createForm, setCreateForm] = useState({ login_name: "", display_name: "", password: "", is_admin: false });
  const [editing, setEditing] = useState<AdminUserResponse | null>(null);
  const [editForm, setEditForm] = useState({ display_name: "", is_admin: false });
  const [resetting, setResetting] = useState<AdminUserResponse | null>(null);
  const [resetPassword, setResetPassword] = useState("");
  const [statusTarget, setStatusTarget] = useState<{ user: AdminUserResponse; enable: boolean } | null>(null);

  function toggleSort(field: SortField) {
    const current = adminUsers.sort;
    if (current?.field !== field) {
      adminUsers.changeSort({ field, direction: "asc" });
      return;
    }
    adminUsers.changeSort({ field, direction: current.direction === "asc" ? "desc" : "asc" });
  }

  function sortIcon(field: SortField) {
    if (adminUsers.sort?.field !== field) {
      return null;
    }
    return adminUsers.sort.direction === "asc"
      ? <ArrowUp aria-hidden="true" className="size-3" />
      : <ArrowDown aria-hidden="true" className="size-3" />;
  }

  function menuItems(user: AdminUserResponse, context: boolean) {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    return <>
      <Item onSelect={() => { setEditing(user); setEditForm({ display_name: user.display_name, is_admin: user.is_admin }); }}>{t("common.edit")}</Item>
      <Item onSelect={() => { setResetting(user); setResetPassword(""); }}>{t("adminUsers.resetPasswordAction")}</Item>
      <Item data-variant={user.disabled_at ? undefined : "destructive"} onSelect={() => setStatusTarget({ user, enable: !!user.disabled_at })}>{user.disabled_at ? t("adminUsers.enableUser") : t("adminUsers.disableUser")}</Item>
    </>;
  }

  function renderActions(user: AdminUserResponse) {
    return <DropdownMenu>
      <DropdownMenuTrigger asChild><MenuTriggerButton data-theme={theme} aria-label={`${t("common.actions")}: ${user.login_name}`} onClick={(event) => event.stopPropagation()} /></DropdownMenuTrigger>
      <DropdownMenuPortal><DropdownMenuContent data-theme={theme} align="end" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(user, false)}</DropdownMenuContent></DropdownMenuPortal>
    </DropdownMenu>;
  }

  const columns: ColumnDef<typeof dataTableFeatures, AdminUserResponse>[] = [
    { id: "login_name", header: () => <SortableHead label={t("adminUsers.loginName")} onClick={() => toggleSort("login_name")} icon={sortIcon("login_name")} />, cell: ({ row }) => <span className="font-medium">{row.original.login_name}</span> },
    { id: "display_name", header: () => <SortableHead label={t("adminUsers.displayName")} onClick={() => toggleSort("display_name")} icon={sortIcon("display_name")} />, cell: ({ row }) => row.original.display_name },
    { id: "is_admin", header: t("adminUsers.isAdmin"), cell: ({ row }) => <Badge variant={row.original.is_admin ? "outline" : "secondary"}>{row.original.is_admin ? t("common.yes") : t("common.no")}</Badge> },
    { id: "status", header: t("adminUsers.status"), cell: ({ row }) => <Badge variant={row.original.disabled_at ? "secondary" : "outline"} className="whitespace-nowrap">{row.original.disabled_at ? t("adminUsers.disabled") : t("adminUsers.active")}</Badge> },
    { id: "created_at", header: () => <SortableHead label={t("adminUsers.createdAt")} onClick={() => toggleSort("created_at")} icon={sortIcon("created_at")} />, cell: ({ row }) => <span className="whitespace-nowrap">{formatTimestamp(row.original.created_at)}</span> },
    { id: "actions", header: "", cell: UserActionsCell },
  ];
  const table = useTable({ features: dataTableFeatures, data: adminUsers.users, columns, getRowId: (user) => user.login_name });

  return (
    <SettingsSection title={t("adminUsers.title")}>
      <SettingsGate>
      <SettingsBlock id="settings-admin-users" compact>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <InputGroup className="w-56">
            <InputGroupAddon>
              <Search aria-hidden="true" />
            </InputGroupAddon>
            <InputGroupInput
              value={adminUsers.query}
              placeholder={t("adminUsers.loginName")}
              aria-label={t("adminUsers.loginName")}
              onChange={(event) => adminUsers.setQuery(event.target.value)}
            />
          </InputGroup>
          <Button type="button" size="sm" disabled={adminUsers.createBusy} onClick={() => setCreateOpen(true)}>
            {t("adminUsers.create")}
          </Button>
        </div>

        {adminUsers.loadError ? (
          <div role="alert" className="flex flex-wrap items-center gap-2 rounded-md border border-destructive/40 p-3 text-sm">
            <span>{adminUsers.loadError}</span>
            <Button size="sm" variant="outline" disabled={adminUsers.loading} onClick={adminUsers.retry}>
              {t("common.retry")}
            </Button>
          </div>
        ) : null}

        <UserActionsContext value={renderActions}>{renderTable(table, adminUsers.loadError ? "" : adminUsers.loading ? t("common.loading") : t(adminUsers.query.trim() ? "adminUsers.noMatches" : "adminUsers.empty"), "admin-user-row", {
          label: t("adminUsers.title"),
          busy: adminUsers.loading,
          headerProps: (header) => ({ className: header.column.id === "actions" ? "w-10" : undefined }),
          wrapRow: ({ original: user }, rowElement) => <ContextMenu key={user.login_name}>
            <RowContextMenuTrigger>{rowElement}</RowContextMenuTrigger>
            <ContextMenuPortal><ContextMenuContent data-theme={theme} onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(user, true)}</ContextMenuContent></ContextMenuPortal>
          </ContextMenu>,
        })}</UserActionsContext>
        <TablePagination
          pagination={adminUsers.pagination}
          onPage={adminUsers.changePage}
          onPageSize={adminUsers.changePageSize}
        />
      </SettingsBlock>
      </SettingsGate>

      <Dialog open={createOpen} onOpenChange={setCreateOpen}>
        <DialogContent className="w-[30rem] max-w-[96vw]">
          <DialogHeader>
            <DialogTitle>{t("adminUsers.create")}</DialogTitle>
          </DialogHeader>
          <div className="grid gap-3">
            <TextField
              id="admin-user-create-login-name"
              label={t("adminUsers.loginName")}
              value={createForm.login_name}
              onChange={(value) => setCreateForm((form) => ({ ...form, login_name: value }))}
            />
            <TextField
              id="admin-user-create-display-name"
              label={t("adminUsers.displayName")}
              value={createForm.display_name}
              onChange={(value) => setCreateForm((form) => ({ ...form, display_name: value }))}
            />
            <TextField
              id="admin-user-create-password"
              type="password"
              autoComplete="new-password"
              label={t("adminUsers.password")}
              value={createForm.password}
              onChange={(value) => setCreateForm((form) => ({ ...form, password: value }))}
            />
            <ToggleField
              id="admin-user-create-is-admin"
              label={t("adminUsers.isAdmin")}
              checked={createForm.is_admin}
              onCheckedChange={(checked) => setCreateForm((form) => ({ ...form, is_admin: checked }))}
            />
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setCreateOpen(false)}>
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              disabled={adminUsers.createBusy
                || !createForm.login_name.trim()
                || !createForm.display_name.trim()
                || !createForm.password.trim()}
              onClick={() => {
                adminUsers.createUser({
                  login_name: createForm.login_name.trim(),
                  display_name: createForm.display_name.trim(),
                  password: createForm.password,
                  is_admin: createForm.is_admin,
                });
                setCreateForm({ login_name: "", display_name: "", password: "", is_admin: false });
                setCreateOpen(false);
              }}
            >
              {t("adminUsers.create")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={editing !== null} onOpenChange={(open) => {
        if (!open) {
          setEditing(null);
        }
      }}>
        <DialogContent className="w-[28rem] max-w-[96vw]">
          <DialogHeader>
            <DialogTitle>{t("common.edit")}</DialogTitle>
          </DialogHeader>
          <div className="grid gap-3">
            <TextField
              id="admin-user-edit-display-name"
              label={t("adminUsers.displayName")}
              value={editForm.display_name}
              onChange={(value) => setEditForm((form) => ({ ...form, display_name: value }))}
            />
            <ToggleField
              id="admin-user-edit-is-admin"
              label={t("adminUsers.isAdmin")}
              checked={editForm.is_admin}
              onCheckedChange={(checked) => setEditForm((form) => ({ ...form, is_admin: checked }))}
            />
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setEditing(null)}>
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              disabled={adminUsers.busy || !editForm.display_name.trim()}
              onClick={() => {
                if (editing) {
                  adminUsers.updateUser({
                    login_name: editing.login_name,
                    display_name: editForm.display_name.trim(),
                    is_admin: editForm.is_admin,
                  });
                }
                setEditing(null);
              }}
            >
              {t("common.save")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={resetting !== null} onOpenChange={(open) => {
        if (!open) {
          setResetting(null);
        }
      }}>
        <DialogContent className="w-[28rem] max-w-[96vw]">
          <DialogHeader>
            <DialogTitle>{t("adminUsers.resetPasswordAction")}</DialogTitle>
          </DialogHeader>
          <TextField
            id="admin-user-reset-password"
            type="password"
            autoComplete="new-password"
            label={t("adminUsers.resetPassword")}
            value={resetPassword}
            onChange={setResetPassword}
          />
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setResetting(null)}>
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              disabled={adminUsers.busy || !resetPassword.trim()}
              onClick={() => {
                if (resetting) {
                  adminUsers.resetPassword({ login_name: resetting.login_name, password: resetPassword });
                }
                setResetting(null);
              }}
            >
              {t("adminUsers.resetPasswordAction")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={statusTarget !== null}
        title={statusTarget?.enable ? t("adminUsers.enableUser") : t("adminUsers.disableUser")}
        message={statusTarget?.enable
          ? t("adminUsers.enableConfirm", { loginName: statusTarget.user.login_name })
          : statusTarget
            ? t("adminUsers.disableConfirm", { loginName: statusTarget.user.login_name })
            : ""}
        acceptLabel={statusTarget?.enable ? t("adminUsers.enableUser") : t("adminUsers.disableUser")}
        onAccept={() => {
          const target = statusTarget;
          setStatusTarget(null);
          if (target) {
            if (target.enable) {
              adminUsers.enableUser(target.user.login_name);
            } else {
              adminUsers.disableUser(target.user.login_name);
            }
          }
        }}
        onCancel={() => setStatusTarget(null)}
      />
    </SettingsSection>
  );
}

function SortableHead({
  label,
  onClick,
  icon,
}: {
  label: string;
  onClick: () => void;
  icon: ReactNode;
}) {
  return (
    <button type="button" className="inline-flex items-center gap-1" onClick={onClick}>
      {label}
      {icon}
    </button>
  );
}
