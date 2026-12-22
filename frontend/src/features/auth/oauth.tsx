import { Button, Checkbox } from "@cloudiful/ui/controls";
import { Dialog } from "@cloudiful/ui/overlay";
import { useForm } from "@tanstack/react-form";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useTable, type ColumnDef } from "@tanstack/react-table";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";

import { ConfirmDialog } from "@/components/common/confirm-dialog";
import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { SettingsSection } from "@/components/common/settings-section";
import { PersonalAccessTokenGroupPicker } from "@/features/settings/sections/personal-access-token-group-picker";
import type { components } from "@/generated/openapi";
import { useAuthSession } from "@/hooks/use-auth";
import { useIsMobile } from "@/hooks/use-mobile";
import { formatTimestamp } from "@/lib/format";
import { apiClient } from "@/services/api";

type Grant = components["schemas"]["OAuthGrant"];
type Action = components["schemas"]["OAuthAction"];
const scopeKey = (name: string) => `settings.oauth.${name.replace(":", "_")}`;

function useGrants(requestId?: string) {
  return useQuery({
    queryKey: ["oauth-grants", requestId],
    queryFn: ({ signal }) => apiClient.listOAuthGrants(requestId, signal),
    staleTime: 0,
    gcTime: 0,
  });
}

function GrantEditor({ grant, close }: { grant: Grant; close?: () => void }) {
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
      scopes: grant.scopes.filter((s) => edit || (s !== "library:reprocess" && s !== "sources:read")),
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
  return (
    <div className="grid min-w-0 gap-4 text-sm">
      <div className="grid gap-1 [overflow-wrap:anywhere]">
        <strong>
          <bdi>{grant.client_name}</bdi>
        </strong>
        <span className="text-muted-foreground" dir="ltr">
          {grant.client_id}
        </span>
        <span>
          {t("settings.oauth.callback")}: <bdi dir="ltr">{new URL(grant.redirect_uri).href}</bdi>
        </span>
        <span className="text-muted-foreground">
          {t(edit ? "settings.oauth.narrow" : "settings.oauth.warning")}
        </span>
      </div>
      <form.Subscribe selector={(state) => state.values}>
        {({ scopes, all, ids }) => (
          <>
            <fieldset className="grid min-w-0 gap-2">
              <legend className="mb-2 font-medium">{t("settings.personalAccessTokens.scopes")}</legend>
              {grant.scopes.map((name) => (
                <label key={name} className="flex items-center gap-2">
                  <Checkbox
                    checked={scopes.includes(name)}
                    disabled={!all && name === "sources:read"}
                    onChange={(event) =>
                      form.setFieldValue(
                        "scopes",
                        event.currentTarget.checked ? [...scopes, name] : scopes.filter((s) => s !== name),
                      )
                    }
                  />
                  <span className={name === "library:reprocess" ? "text-destructive" : undefined}>
                    {t(scopeKey(name))}
                  </span>
                </label>
              ))}
            </fieldset>
            {!grant.group_ids && (
              <label className="flex items-center gap-2">
                <Checkbox
                  checked={all}
                  onChange={(event) => {
                    form.setFieldValue("all", event.currentTarget.checked);
                    if (!event.currentTarget.checked)
                      form.setFieldValue(
                        "scopes",
                        scopes.filter((s) => s !== "sources:read"),
                      );
                  }}
                />
                {t("settings.personalAccessTokens.summaryAllGroups")}
              </label>
            )}
            {!all && (
              <PersonalAccessTokenGroupPicker
                selectedIds={ids}
                allowedIds={grant.group_ids ?? null}
                onSelectedIdsChange={(next) => form.setFieldValue("ids", next)}
              />
            )}
            {mutation.isError && (
              <p role="alert" className="text-destructive">
                {t("settings.oauth.failed")}
              </p>
            )}
            <div className="flex justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                disabled={mutation.isPending}
                onClick={() => (close ? close() : mutation.mutate({ action: "deny", id: grant.id }))}
              >
                {t(edit ? "common.cancel" : "settings.oauth.deny")}
              </Button>
              <Button
                type="button"
                disabled={mutation.isPending || !scopes.length || (!all && !ids.length)}
                onClick={() => void form.handleSubmit()}
              >
                {t(edit ? "settings.personalAccessTokens.saveAction" : "settings.oauth.allow")}
              </Button>
            </div>
          </>
        )}
      </form.Subscribe>
    </div>
  );
}

export function OAuthConsentPage() {
  const [params] = useSearchParams();
  const { user } = useAuthSession();
  const { t } = useTranslation();
  const id = params.get("request_id") ?? "";
  const query = useGrants(id);
  const grant = query.data?.items[0];
  return (
    <main className="mx-auto grid max-w-xl gap-4 p-4 sm:py-12">
      <h1 className="text-xl font-semibold">
        {t("settings.oauth.consent")} · {user?.login_name}
      </h1>
      {query.isPending ? (
        t("common.loading")
      ) : grant &&
        grant.id === id &&
        !grant.approved_at &&
        user?.user_id === query.data?.user_id &&
        window.self === window.top ? (
        <GrantEditor key={id} grant={grant} />
      ) : (
        <p role="alert">{t("settings.oauth.expired")}</p>
      )}
    </main>
  );
}

export function OAuthApplications() {
  const { t } = useTranslation();
  const mobile = useIsMobile();
  const query = useGrants();
  const [editing, setEditing] = useState<Grant>();
  const [revoke, setRevoke] = useState<Grant | "all">();
  const mutation = useMutation({
    mutationFn: (action: Action) => apiClient.manageOAuthGrant(action),
    onSettled: () => {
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
  const actions = (g: Grant) => (
    <div className="flex gap-2">
      <Button variant="outline" onClick={() => setEditing(g)}>
        {t("settings.oauth.edit")}
      </Button>
      <Button variant="ghost" onClick={() => setRevoke(g)}>
        {t("settings.personalAccessTokens.revokeAction")}
      </Button>
    </div>
  );
  const columns: ColumnDef<typeof dataTableFeatures, Grant>[] = [
    {
      id: "client",
      header: t("settings.oauth.apps"),
      cell: ({ row: { original: g } }) => (
        <div className="grid min-w-36 max-w-64 whitespace-normal [overflow-wrap:anywhere]">
          <bdi>{g.client_name}</bdi>
          <span className="text-xs text-muted-foreground">{new URL(g.redirect_uri).host}</span>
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
              {actions(g)}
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
    <SettingsSection
      title={t("settings.oauth.apps")}
      actions={
        query.data?.items.length ? (
          <Button variant="outline" onClick={() => setRevoke("all")}>
            {t("settings.oauth.revokeAll")}
          </Button>
        ) : null
      }
    >
      {(query.isError || mutation.isError) && <p role="alert">{t("settings.oauth.failed")}</p>}
      {query.isPending
        ? t("common.loading")
        : query.data &&
          (query.data.enabled
            ? renderTable(table, t("settings.oauth.empty"), "oauth-app", { label: t("settings.oauth.apps") })
            : t("settings.oauth.disabled"))}
      {editing && (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open) close();
          }}
          title={t("settings.oauth.edit")}
          closeLabel={t("common.close")}
        >
          <GrantEditor grant={editing} close={close} />
        </Dialog>
      )}
      <ConfirmDialog
        open={!!revoke}
        title={
          revoke === "all"
            ? t("settings.oauth.revokeAll")
            : `${t("settings.personalAccessTokens.revokeAction")} · ${revoke?.client_name ?? ""}`
        }
        message={t("settings.oauth.confirm")}
        onCancel={() => setRevoke(undefined)}
        onAccept={() => {
          if (revoke && !mutation.isPending)
            mutation.mutate(
              revoke === "all" ? { action: "revoke_all" } : { action: "revoke", id: revoke.id },
            );
        }}
      />
    </SettingsSection>
  );
}
