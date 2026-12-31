import {
  AuthorizedApps,
  ClientIdentity,
  ConsentPage,
  PermissionList,
  PermissionOption,
} from "@cloudiful/ui/auth";
import { Button } from "@cloudiful/ui/controls";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuPortal,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuPortal,
  DropdownMenuTrigger,
  MenuTriggerButton,
  RowContextMenuTrigger,
} from "@cloudiful/ui/menu";
import { ConfirmDialog, Dialog } from "@cloudiful/ui/overlay";
import { useForm } from "@tanstack/react-form";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useTable, type ColumnDef } from "@tanstack/react-table";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";

import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { PersonalAccessTokenGroupPicker } from "@/features/settings/sections/personal-access-token-group-picker";
import type { components } from "@/generated/openapi";
import { useAuthSession } from "@/hooks/use-auth";
import { useIsMobile } from "@/hooks/use-mobile";
import { formatTimestamp } from "@/lib/format";
import { apiClient } from "@/services/api";

type Grant = components["schemas"]["OAuthGrant"];
type Action = components["schemas"]["OAuthAction"];
const needsAllGroups = (name: string) => name === "sources:read" || name.startsWith("memory:");
const scopeKey = (name: string) => `settings.oauth.${name.replace(":", "_")}`;

function useGrants(requestId?: string) {
  return useQuery({
    queryKey: ["oauth-grants", requestId],
    queryFn: ({ signal }) => apiClient.listOAuthGrants(requestId, signal),
    staleTime: 0,
    gcTime: 0,
  });
}

function GrantEditor({
  grant,
  close,
  restoreFocus,
}: {
  grant: Grant;
  close?: () => void;
  restoreFocus?: (event: Event) => void;
}) {
  const { t } = useTranslation();
  const { user } = useAuthSession();
  const edit = Boolean(close);
  const mutation = useMutation({
    mutationFn: (body: Action) => apiClient.manageOAuthGrant(body),
    onSuccess: ({ redirect }) => {
      if (redirect) window.location.replace(redirect);
      else close?.();
    },
  });
  const form = useForm({
    defaultValues: {
      scopes: grant.scopes.filter((s) => edit || (s !== "library:reprocess" && !needsAllGroups(s))),
      all: edit && !grant.group_ids,
      ids: grant.group_ids ?? [],
    },
    onSubmit: ({ value }) => {
      if (!user || mutation.isPending) return;
      const selected = { id: grant.id, scopes: value.scopes, group_ids: value.all ? null : value.ids };
      mutation.mutate(
        edit
          ? { action: "restrict", ...selected }
          : { action: "approve", ...selected, user_id: user.user_id },
      );
    },
  });
  const client = { name: grant.client_name, host: grant.client_id };
  const redirectUri = new URL(grant.redirect_uri).href;
  const submit = () => void form.handleSubmit();
  const error = mutation.isError ? t("settings.oauth.failed") : null;
  return (
    <form.Subscribe selector={(state) => state.values}>
      {({ scopes, all, ids }) => {
        const invalid = !scopes.length || (!all && !ids.length);
        const fields = (
          <>
            <PermissionList legend={t("settings.personalAccessTokens.scopes")}>
              {grant.scopes.map((name) => (
                <PermissionOption
                  key={name}
                  destructive={name === "library:reprocess" || name === "memory:delete"}
                  checked={scopes.includes(name)}
                  disabled={!all && needsAllGroups(name)}
                  onChange={(event) =>
                    form.setFieldValue(
                      "scopes",
                      event.currentTarget.checked ? [...scopes, name] : scopes.filter((s) => s !== name),
                    )
                  }
                >
                  {t(scopeKey(name))}
                </PermissionOption>
              ))}
            </PermissionList>
            {!grant.group_ids && (
              <PermissionOption
                checked={all}
                onChange={(event) => {
                  form.setFieldValue("all", event.currentTarget.checked);
                  if (!event.currentTarget.checked)
                    form.setFieldValue(
                      "scopes",
                      scopes.filter((s) => !needsAllGroups(s)),
                    );
                }}
              >
                {t("settings.personalAccessTokens.summaryAllGroups")}
              </PermissionOption>
            )}
            {!all && (
              <PersonalAccessTokenGroupPicker
                selectedIds={ids}
                allowedIds={grant.group_ids ?? null}
                onSelectedIdsChange={(next) => form.setFieldValue("ids", next)}
              />
            )}
          </>
        );
        if (close)
          return (
            <Dialog
              open
              onCloseAutoFocus={restoreFocus}
              pending={mutation.isPending}
              onOpenChange={(open) => {
                if (!open && !mutation.isPending) close();
              }}
              title={t("settings.oauth.edit")}
              closeLabel={t("common.close")}
              description={t("settings.oauth.narrow")}
              footer={
                <>
                  <Button variant="outline" disabled={mutation.isPending} onClick={close}>
                    {t("common.cancel")}
                  </Button>
                  <Button disabled={invalid} loading={mutation.isPending} onClick={submit}>
                    {t("settings.personalAccessTokens.saveAction")}
                  </Button>
                </>
              }
            >
              <fieldset disabled={mutation.isPending} className="grid min-w-0 gap-3 text-sm">
                <ClientIdentity {...client}>
                  {t("settings.oauth.callback")}: <bdi dir="ltr">{redirectUri}</bdi>
                </ClientIdentity>
                {fields}
                {error && (
                  <p role="alert" className="text-destructive">
                    {error}
                  </p>
                )}
              </fieldset>
            </Dialog>
          );
        return (
          <ConsentPage
            heading={t("settings.oauth.consent")}
            account={<bdi>{user?.login_name}</bdi>}
            client={client}
            redirectLabel={`${t("settings.oauth.callback")}:`}
            redirectUri={redirectUri}
            notice={t("settings.oauth.warning")}
            error={error}
            approveDisabled={invalid}
            pending={mutation.isPending ? (mutation.variables.action === "deny" ? "deny" : "approve") : null}
            approveLabel={t("settings.oauth.allow")}
            denyLabel={t("settings.oauth.deny")}
            onApprove={submit}
            onDeny={() => mutation.mutate({ action: "deny", id: grant.id })}
          >
            {fields}
          </ConsentPage>
        );
      }}
    </form.Subscribe>
  );
}

export function OAuthConsentPage() {
  const [params] = useSearchParams();
  const { user } = useAuthSession();
  const { t } = useTranslation();
  const id = params.get("request_id") ?? "";
  const query = useGrants(id);
  const grant = query.data?.items[0];
  if (
    grant &&
    grant.id === id &&
    !grant.approved_at &&
    user?.user_id === query.data?.user_id &&
    window.self === window.top
  ) {
    return <GrantEditor key={id} grant={grant} />;
  }
  return (
    <main className="mx-auto grid max-w-xl gap-4 p-4 sm:py-12">
      <h1 className="text-xl font-semibold">
        {t("settings.oauth.consent")} · {user?.login_name}
      </h1>
      {query.isPending ? t("common.loading") : <p role="alert">{t("settings.oauth.expired")}</p>}
    </main>
  );
}

export function OAuthApplications() {
  const { t } = useTranslation();
  const mobile = useIsMobile();
  const query = useGrants();
  const returnTarget = useRef<string | null>(null);
  const restoreFocus = (event: Event) => {
    const target = returnTarget.current && document.getElementById(returnTarget.current);
    if (target) {
      event.preventDefault();
      target.focus();
    }
    returnTarget.current = null;
  };
  const [editing, setEditing] = useState<Grant>();
  const [revoke, setRevoke] = useState<Grant | "all">();
  const mutation = useMutation({
    mutationFn: (action: Action) => apiClient.manageOAuthGrant(action),
    onSuccess: () => {
      setRevoke(undefined);
      void query.refetch();
    },
  });
  const permissions = (g: Grant) => (
    <div className="grid min-w-40 whitespace-normal">
      {g.scopes.map((s) => t(scopeKey(s))).join(", ")}
      <span className="text-xs text-muted-foreground">
        {g.group_ids
          ? t("settings.personalAccessTokens.summaryGroups", { count: g.group_ids.length })
          : t("settings.personalAccessTokens.summaryAllGroups")}
      </span>
    </div>
  );
  const items = (g: Grant, context: boolean) => {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    const select = (action: (grant: Grant) => void) => {
      returnTarget.current = `oauth-actions-${g.id}`;
      action(g);
    };
    return (
      <>
        <Item onSelect={() => select(setEditing)}>{t("settings.oauth.edit")}</Item>
        <Item data-variant="destructive" onSelect={() => select(setRevoke)}>
          {t("settings.personalAccessTokens.revokeAction")}
        </Item>
      </>
    );
  };
  const actions = (g: Grant) => (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <MenuTriggerButton
          id={`oauth-actions-${g.id}`}
          aria-label={`${t("common.actions")}: ${g.client_name}`}
        />
      </DropdownMenuTrigger>
      <DropdownMenuPortal>
        <DropdownMenuContent
          align="end"
          onCloseAutoFocus={(event) => {
            if (returnTarget.current) event.preventDefault();
          }}
          onContextMenu={(event) => event.stopPropagation()}
        >
          {items(g, false)}
        </DropdownMenuContent>
      </DropdownMenuPortal>
    </DropdownMenu>
  );
  const columns: ColumnDef<typeof dataTableFeatures, Grant>[] = [
    {
      id: "client",
      header: t("settings.oauth.apps"),
      cell: ({ row: { original: g } }) => (
        <div className="grid min-w-36 whitespace-normal [overflow-wrap:anywhere]">
          <div className="flex items-start justify-between gap-2">
            <ClientIdentity name={g.client_name} host={new URL(g.redirect_uri).host} />
            {mobile && actions(g)}
          </div>
          {mobile && (
            <div className="mt-2 grid gap-2">
              {permissions(g)}
              <div className="grid text-xs text-muted-foreground">
                <span>
                  {t("settings.oauth.approved")} · {formatTimestamp(g.approved_at)}
                </span>
                <span>
                  {t("settings.personalAccessTokens.lastUsedAt")} · {formatTimestamp(g.last_used_at)}
                </span>
                <span>
                  {t("settings.personalAccessTokens.expiresAt")} · {formatTimestamp(g.expires_at)}
                </span>
              </div>
            </div>
          )}
        </div>
      ),
    },
    {
      id: "permissions",
      header: t("settings.personalAccessTokens.scopes"),
      cell: ({ row }) => permissions(row.original),
    },
    {
      id: "approved",
      header: t("settings.oauth.approved"),
      cell: ({ row }) => formatTimestamp(row.original.approved_at),
    },
    {
      id: "used",
      header: t("settings.personalAccessTokens.lastUsedAt"),
      cell: ({ row }) => formatTimestamp(row.original.last_used_at),
    },
    {
      id: "expires",
      header: t("settings.personalAccessTokens.expiresAt"),
      cell: ({ row }) => formatTimestamp(row.original.expires_at),
    },
    {
      id: "actions",
      header: "",
      cell: ({ row }) => actions(row.original),
    },
  ];
  const table = useTable({
    features: dataTableFeatures,
    data: query.data?.items ?? [],
    columns: mobile ? columns.slice(0, 1) : columns,
    getRowId: (g) => g.id,
  });
  const close = () => {
    setEditing(undefined);
    void query.refetch();
  };
  return (
    <AuthorizedApps
      label={t("settings.oauth.apps")}
      actions={
        query.data?.items.length ? (
          <Button variant="outline" onClick={() => setRevoke("all")}>
            {t("settings.oauth.revokeAll")}
          </Button>
        ) : null
      }
    >
      {query.isError && <p role="alert">{t("settings.oauth.failed")}</p>}
      {query.isPending
        ? t("common.loading")
        : query.data &&
          (query.data.enabled
            ? renderTable(table, t("settings.oauth.empty"), "oauth-app", {
                label: t("settings.oauth.apps"),
                headerProps: ({ column }) => ({ className: column.id === "actions" ? "w-10" : undefined }),
                wrapRow: ({ original }, row) => (
                  <ContextMenu key={original.id} modal={false}>
                    <RowContextMenuTrigger>{row}</RowContextMenuTrigger>
                    <ContextMenuPortal>
                      <ContextMenuContent
                        onCloseAutoFocus={(event) => {
                          if (returnTarget.current) event.preventDefault();
                        }}
                        onContextMenu={(event) => event.stopPropagation()}
                      >
                        {items(original, true)}
                      </ContextMenuContent>
                    </ContextMenuPortal>
                  </ContextMenu>
                ),
              })
            : t("settings.oauth.disabled"))}
      {editing && <GrantEditor key={editing.id} grant={editing} close={close} restoreFocus={restoreFocus} />}
      <ConfirmDialog
        onCloseAutoFocus={restoreFocus}
        open={!!revoke}
        title={
          revoke === "all"
            ? t("settings.oauth.revokeAll")
            : `${t("settings.personalAccessTokens.revokeAction")} · ${revoke?.client_name ?? ""}`
        }
        description={t("settings.oauth.confirm")}
        cancelLabel={t("common.cancel")}
        confirmLabel={t("settings.personalAccessTokens.revokeAction")}
        destructive
        pending={mutation.isPending}
        onOpenChange={(open) => {
          if (!open && !mutation.isPending) {
            mutation.reset();
            setRevoke(undefined);
          }
        }}
        onConfirm={() => {
          if (revoke && !mutation.isPending)
            mutation.mutate(
              revoke === "all" ? { action: "revoke_all" } : { action: "revoke", id: revoke.id },
            );
        }}
      >
        {mutation.isError && <p role="alert">{t("settings.oauth.failed")}</p>}
      </ConfirmDialog>
    </AuthorizedApps>
  );
}
