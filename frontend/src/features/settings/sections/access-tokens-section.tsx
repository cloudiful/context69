import { Alert } from "@cloudiful/ui/feedback";
import { Dialog as SharedDialog } from "@cloudiful/ui/overlay";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuPortal, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal, DropdownMenuTrigger, MenuTriggerButton, RowContextMenuTrigger } from "@cloudiful/ui/menu";
import { useTable, type CellContext, type ColumnDef } from "@tanstack/react-table";
import { Info, Plus } from "lucide-react";
import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { ConfirmDialog } from "@/components/common/confirm-dialog";
import { Tabs, TabsList, TabsTrigger, TabsContent } from "@cloudiful/ui/tabs";
import { OAuthApplications } from "@/features/auth/oauth";
import { FormField } from "@/components/common/form-field";
import { TablePagination } from "@/components/common/table-pagination";
import { Badge, Button, Textarea } from "@cloudiful/ui/controls";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { SettingsBlock, SettingsSection } from "@/components/common/settings-section";
import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@cloudiful/ui/tooltip";
import { SettingsGate } from "@/features/settings/settings-gate";
import { useSettings } from "@/features/settings/settings-context";
import {
  DEFAULT_EXPIRY_DAYS,
  PERSONAL_ACCESS_TOKEN_EXPIRY_DAYS,
} from "@/features/settings/use-personal-access-tokens";
import { useAuthSession } from "@/hooks/use-auth";
import { formatDate, formatTimestamp } from "@/lib/format";
import { UTC_TIME_ZONE } from "@/lib/time-zone";
import type { PersonalAccessTokenResponse } from "@/services/api";

import { PersonalAccessTokenDialog, type PersonalAccessTokenFormValue } from "./personal-access-token-dialog";
import { resolveGroupLabels, useGroupLabelCache } from "./personal-access-token-group-labels";

const TokenActionsContext = createContext<(token: PersonalAccessTokenResponse) => ReactNode>(() => null);

function TokenActionsCell({ row }: CellContext<typeof dataTableFeatures, PersonalAccessTokenResponse, unknown>) {
  return useContext(TokenActionsContext)(row.original);
}

function statusOf(token: PersonalAccessTokenResponse) {
  if (token.revoked_at) {
    return { labelKey: "settings.personalAccessTokens.statusRevoked", tone: "danger" as const };
  }
  if (new Date(token.expires_at).getTime() <= Date.now()) {
    return { labelKey: "settings.personalAccessTokens.statusExpired", tone: "neutral" as const };
  }
  return { labelKey: "settings.personalAccessTokens.statusActive", tone: "success" as const };
}

export function AccessTokensSection() {
  const { t } = useTranslation();
  return <Tabs defaultValue="tokens" className="grid min-w-0 gap-3">
    <TabsList aria-label={t("settings.sections.accessTokens")}>
      <TabsTrigger value="tokens">{t("settings.personalAccessTokens.title")}</TabsTrigger>
      <TabsTrigger value="apps">{t("settings.oauth.apps")}</TabsTrigger>
    </TabsList>
    <TabsContent value="tokens" className="min-w-0"><Tokens /></TabsContent>
    <TabsContent value="apps" className="min-w-0"><OAuthApplications /></TabsContent>
  </Tabs>;
}

function Tokens() {
  const { t } = useTranslation();
  const { tokens } = useSettings();
  const { user } = useAuthSession();
  const userKey = user ? String(user.user_id) : "anonymous";
  const groupLabels = useGroupLabelCache(userKey);
  const [editor, setEditor] = useState<{ mode: "create" } | { mode: "edit"; token: PersonalAccessTokenResponse } | null>(null);
  const [rotateTarget, setRotateTarget] = useState<PersonalAccessTokenResponse | null>(null);
  const [revokeTarget, setRevokeTarget] = useState<PersonalAccessTokenResponse | null>(null);

  const restrictedGroupIds = useMemo(() => {
    const ids = new Set<number>();
    for (const token of tokens.items) {
      if (token.group_scope.mode === "groups") {
        for (const id of token.group_scope.group_ids) {
          ids.add(id);
        }
      }
    }
    return [...ids].sort((left, right) => left - right);
  }, [tokens.items]);
  const restrictedGroupKey = restrictedGroupIds.join(",");

  useEffect(() => {
    if (restrictedGroupIds.length === 0) {
      return;
    }
    let cancelled = false;
    const handle = setTimeout(() => {
      void resolveGroupLabels(userKey, restrictedGroupIds, () => cancelled);
    }, 0);
    return () => {
      cancelled = true;
      clearTimeout(handle);
    };
  }, [restrictedGroupKey, userKey]);

  function groupRangeSummary(ids: number[]): string {
    const names = ids.map((id) => (
      groupLabels.get(id)?.name ?? t("settings.personalAccessTokens.groupFallback", { id })
    ));
    if (names.length <= 2) {
      return names.join(", ");
    }
    return `${names.slice(0, 2).join(", ")} +${names.length - 2}`;
  }

  const triggers = useRef(new Map<string, HTMLButtonElement>());
  const addButton = useRef<HTMLButtonElement>(null);
  const returnToken = useRef<string | null>(null);

  function restoreFocus(event: Event) {
    event.preventDefault();
    if (document.activeElement !== document.body) return;
    const trigger = returnToken.current ? triggers.current.get(returnToken.current) : null;
    if (trigger?.isConnected && !trigger.disabled) {
      trigger.focus();
    } else if (addButton.current?.isConnected && !addButton.current.disabled) {
      addButton.current.focus();
    }
  }

  function openCreate() {
    returnToken.current = null;
    tokens.clearActionError();
    setEditor({ mode: "create" });
  }

  function openEdit(token: PersonalAccessTokenResponse) {
    returnToken.current = token.token_id;
    tokens.clearActionError();
    setEditor({ mode: "edit", token });
  }

  function openRotate(token: PersonalAccessTokenResponse) {
    returnToken.current = token.token_id;
    tokens.clearActionError();
    setRotateTarget(token);
  }

  function closeEditor() {
    if (tokens.busyAction === "create" || tokens.busyAction === "update") {
      return;
    }
    setEditor(null);
    tokens.clearActionError();
  }

  function closeRotate() {
    if (tokens.busyAction === "rotate") {
      return;
    }
    setRotateTarget(null);
    tokens.clearActionError();
  }

  async function submit(value: PersonalAccessTokenFormValue) {
    const editing = editor?.mode === "edit" ? editor.token : null;
    const ok = editing
      ? await tokens.update(editing.token_id, {
        name: value.name,
        scopes: value.scopes,
        group_scope: value.groupScope,
      })
      : await tokens.create({
        name: value.name,
        scopes: value.scopes,
        group_scope: value.groupScope,
        expires_in_days: value.expiresInDays,
      });
    if (ok) {
      setEditor(null);
      tokens.clearActionError();
    }
  }

  function menuItems(token: PersonalAccessTokenResponse, context: boolean) {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    return <>
      <Item disabled={tokens.busyAction !== null} onSelect={() => openEdit(token)}>{t("settings.personalAccessTokens.editAction")}</Item>
      <Item disabled={tokens.busyAction !== null} onSelect={() => openRotate(token)}>{t("settings.personalAccessTokens.rotateAction")}</Item>
      <Item data-variant="destructive" disabled={tokens.busyAction !== null || token.revoked_at != null} onSelect={() => setRevokeTarget(token)}>{t("settings.personalAccessTokens.revokeAction")}</Item>
    </>;
  }

  function renderActions(token: PersonalAccessTokenResponse) {
    return <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <MenuTriggerButton
          ref={(button) => {
            if (button) triggers.current.set(token.token_id, button);
            else triggers.current.delete(token.token_id);
          }}
          data-theme="dark"
          aria-label={`${t("common.actions")}: ${token.name}`}
          onClick={(event) => event.stopPropagation()}
        />
      </DropdownMenuTrigger>
      <DropdownMenuPortal><DropdownMenuContent data-theme="dark" align="end" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(token, false)}</DropdownMenuContent></DropdownMenuPortal>
    </DropdownMenu>;
  }

  const columns: ColumnDef<typeof dataTableFeatures, PersonalAccessTokenResponse>[] = [
    { id: "name", header: t("settings.personalAccessTokens.name"), cell: ({ row: { original: token } }) => <div className="grid gap-0.5"><span className="font-medium">{token.name}</span><span className="font-mono text-xs text-muted-foreground">{token.display_prefix}…</span></div> },
    { id: "scopes", header: t("settings.personalAccessTokens.scopes"), cell: ({ row }) => <div className="flex max-w-48 flex-wrap gap-1">{row.original.scopes.map((scope) => <Badge key={scope}>{t(`settings.personalAccessTokens.scopeLabel.${scope}`)}</Badge>)}</div> },
    { id: "groups", header: t("settings.personalAccessTokens.groupRange"), cell: ({ row: { original: token } }) => {
      const groupIds = token.group_scope.mode === "groups" ? token.group_scope.group_ids : [];
      return token.group_scope.mode === "all" ? <span className="text-sm">{t("settings.personalAccessTokens.groupRangeAll")}</span> : <Tooltip>
        <TooltipTrigger asChild><button type="button" className="max-w-56 rounded text-left text-sm underline decoration-dotted underline-offset-2 focus-visible:ring-2 focus-visible:ring-ring"><span className="line-clamp-2">{groupRangeSummary(groupIds)}</span></button></TooltipTrigger>
        <TooltipContent><div className="grid gap-0.5"><span className="font-medium">{t("settings.personalAccessTokens.groupRangeCount", { count: groupIds.length })}</span>{groupIds.map((id) => {
          const label = groupLabels.get(id);
          return <span key={id}>{label ? `${label.name} — ${label.path}` : t("settings.personalAccessTokens.groupFallback", { id })}</span>;
        })}</div></TooltipContent>
      </Tooltip>;
    } },
    { id: "created_at", header: t("settings.personalAccessTokens.createdAt"), cell: ({ row }) => <span className="whitespace-nowrap">{formatTimestamp(row.original.created_at)}</span> },
    { id: "expires_at", header: t("settings.personalAccessTokens.expiresAt"), cell: ({ row }) => <span className="whitespace-nowrap">{formatTimestamp(row.original.expires_at)}</span> },
    { id: "last_used_at", header: t("settings.personalAccessTokens.lastUsedAt"), cell: ({ row: { original: token } }) => !token.last_used_at ? <span className="text-sm text-muted-foreground">{t("settings.personalAccessTokens.neverUsed")}</span> : <div className="flex flex-wrap items-center gap-1 whitespace-nowrap">
      <span>{token.last_used_precision === "exact" ? formatTimestamp(token.last_used_at) : formatDate(token.last_used_at, UTC_TIME_ZONE)}</span>
      {token.last_used_precision === "exact" ? null : <Tooltip><TooltipTrigger asChild><Badge className="cursor-default text-[10px]">{t("settings.personalAccessTokens.lastUsedLegacyDay")}</Badge></TooltipTrigger><TooltipContent>{t("settings.personalAccessTokens.lastUsedLegacyHint")}</TooltipContent></Tooltip>}
    </div> },
    { id: "status", header: t("settings.personalAccessTokens.status"), cell: ({ row }) => {
      const status = statusOf(row.original);
      return <Badge tone={status.tone} className="whitespace-nowrap">{t(status.labelKey)}</Badge>;
    } },
    { id: "actions", header: "", cell: TokenActionsCell },
  ];
  const table = useTable({ features: dataTableFeatures, data: tokens.items, columns, getRowId: (token) => String(token.token_id) });

  const dialogBusy = tokens.busyAction === "create" || tokens.busyAction === "update";

  return (
    <SettingsSection
      title={t("settings.personalAccessTokens.title")}
      actions={(
        <>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button className="size-8 min-h-8 min-w-8 p-0"
                type="button"
                variant="ghost"
                aria-label={t("settings.personalAccessTokens.usageHintLabel")}
              >
                <Info aria-hidden="true" />
              </Button>
            </TooltipTrigger>
            <TooltipContent className="max-w-xs text-xs leading-5">
              {t("settings.personalAccessTokens.usageHint")}
            </TooltipContent>
          </Tooltip>
          <Button ref={addButton} type="button" data-testid="personal-access-token-add" onClick={openCreate}>
            <Plus aria-hidden="true" />
            {t("settings.personalAccessTokens.addAction")}
          </Button>
        </>
      )}
    >
      <SettingsGate>
        <div className="grid gap-3">
          <SettingsBlock compact>
            <TokenActionsContext value={renderActions}>{renderTable(table, t("settings.personalAccessTokens.empty"), "personal-access-token-row", {
              label: t("settings.personalAccessTokens.title"),
              busy: tokens.loading,
              headerProps: (header) => ({ className: header.column.id === "actions" ? "w-10" : undefined }),
              wrapRow: ({ original: token }, rowElement) => <ContextMenu key={token.token_id}>
                <RowContextMenuTrigger>{rowElement}</RowContextMenuTrigger>
                <ContextMenuPortal><ContextMenuContent data-theme="dark" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(token, true)}</ContextMenuContent></ContextMenuPortal>
              </ContextMenu>,
            })}</TokenActionsContext>
            <TablePagination
              pagination={tokens.pagination}
              onPage={tokens.changePage}
              onPageSize={tokens.changePageSize}
            />
          </SettingsBlock>
        </div>
      </SettingsGate>

      <PersonalAccessTokenDialog
        open={editor !== null}
        mode={editor?.mode === "edit" ? "edit" : "create"}
        token={editor?.mode === "edit" ? editor.token : null}
        busy={dialogBusy}
        error={dialogBusy ? null : tokens.actionError}
        onCloseAutoFocus={restoreFocus}
        onOpenChange={(open) => {
          if (!open) {
            closeEditor();
          }
        }}
        onSubmit={(value) => void submit(value)}
      />

      <RotateTokenDialog
        open={rotateTarget !== null}
        token={rotateTarget}
        busy={tokens.busyAction === "rotate"}
        error={tokens.busyAction === "rotate" ? null : tokens.actionError}
        onCloseAutoFocus={restoreFocus}
        onOpenChange={(open) => {
          if (!open) {
            closeRotate();
          }
        }}
        onConfirm={(days) => {
          const target = rotateTarget;
          if (!target) {
            return;
          }
          void (async () => {
            const ok = await tokens.rotate(target.token_id, days);
            if (ok) {
              setRotateTarget(null);
              tokens.clearActionError();
            }
          })();
        }}
      />

      <ConfirmDialog
        open={revokeTarget !== null}
        title={t("settings.personalAccessTokens.revokeAction")}
        message={t("settings.personalAccessTokens.revokeConfirm", { name: revokeTarget?.name ?? "" })}
        acceptLabel={t("settings.personalAccessTokens.revokeAction")}
        onAccept={() => {
          const target = revokeTarget;
          setRevokeTarget(null);
          if (target) {
            void tokens.revoke(target);
          }
        }}
        onCancel={() => setRevokeTarget(null)}
      />

      <SharedDialog onCloseAutoFocus={restoreFocus} open={tokens.reveal !== null} onOpenChange={(open) => {
        if (!open) {
          tokens.dismissReveal();
        }
      }}
        closeLabel={t("common.close")}
        title={t("settings.personalAccessTokens.revealTitle")}
        description={t("settings.personalAccessTokens.revealWarning")}
        footer={<>
            <Button type="button" variant="outline" onClick={() => void tokens.copy()}>
              {t("settings.personalAccessTokens.copyAction")}
            </Button>
            <Button type="button" onClick={tokens.dismissReveal}>
              {t("common.close")}
            </Button>
        </>}
      >
          <Textarea
            data-testid="personal-access-token-secret"
            value={tokens.reveal?.access_token ?? ""}
            readOnly
            rows={3}
            aria-label={t("settings.personalAccessTokens.revealTitle")}
            className="font-mono text-xs"
          />
          </SharedDialog>
    </SettingsSection>
  );
}

function RotateTokenDialog({
  open,
  token,
  busy,
  error,
  onOpenChange,
  onCloseAutoFocus,
  onConfirm,
}: {
  open: boolean;
  token: PersonalAccessTokenResponse | null;
  busy: boolean;
  error: string | null;
  onOpenChange: (open: boolean) => void;
  onCloseAutoFocus: (event: Event) => void;
  onConfirm: (expiresInDays: number) => void;
}) {
  const { t } = useTranslation();
  const [expiresInDays, setExpiresInDays] = useState<number>(DEFAULT_EXPIRY_DAYS);

  useEffect(() => {
    if (open) {
      setExpiresInDays(DEFAULT_EXPIRY_DAYS);
    }
  }, [open]);

  return (
    <SharedDialog open={open} pending={busy} onOpenChange={onOpenChange}
      onCloseAutoFocus={onCloseAutoFocus}
      closeLabel={t("common.close")}
      title={t("settings.personalAccessTokens.rotateTitle")}
      description={t("settings.personalAccessTokens.rotateDescription", { name: token?.name ?? "" })}
      footer={<>
          <Button type="button" variant="outline" disabled={busy} onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button
            type="button"
            variant="destructive"
            disabled={busy}
            aria-busy={busy}
            onClick={() => onConfirm(expiresInDays)}
          >
            {t("settings.personalAccessTokens.rotateAction")}
          </Button>
      </>}
    >
        <div className="grid gap-2">
          <FormField
            label={t("settings.personalAccessTokens.rotateExpiry")}
            htmlFor="personal-access-token-rotate-expiry"
          >
            <Select
              value={String(expiresInDays)}
              onValueChange={(value) => setExpiresInDays(Number(value))}
            >
              <SelectTrigger
                id="personal-access-token-rotate-expiry"
                aria-label={t("settings.personalAccessTokens.rotateExpiry")}
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {PERSONAL_ACCESS_TOKEN_EXPIRY_DAYS.map((days) => (
                  <SelectItem key={days} value={String(days)}>
                    {t(`settings.personalAccessTokens.expiry${days}Days`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </FormField>
          <p className="text-xs text-muted-foreground">
            {t("settings.personalAccessTokens.rotateRevalidates")}
          </p>
          {error ? <Alert density="compact" tone="danger">{error}</Alert> : null}
        </div>
        </SharedDialog>
  );
}
