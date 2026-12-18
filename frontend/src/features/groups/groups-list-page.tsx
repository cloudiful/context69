import { ErrorState } from "@cloudiful/ui/feedback";
import { ListLayout } from "@cloudiful/ui/table";
import { useTable, type ColumnDef } from "@tanstack/react-table";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, ChevronUp, Search, Users } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { toast } from "sonner";

import { TablePagination } from "@/components/common/table-pagination";
import { Badge, Button, Input } from "@cloudiful/ui/controls";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { formatTimestamp } from "@/lib/format";
import { apiClient } from "@/services/api";
import type { GroupKind, GroupResponse, GroupSortBy, Visibility } from "@/services/api";

import { GroupEntityDialog } from "./group-dialogs";
import { visibilityLabel } from "@/lib/visibility-label";

import { groupKindLabel, membershipRoleLabel } from "./group-labels";
import { groupPathOf, roleBadgeVariant } from "./permissions";

const PAGE_SIZE = 50;

function groupUrl(group: GroupResponse) {
  return `/groups/${encodeURIComponent(groupPathOf(group))}`;
}

export function GroupsListPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();

  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [visibility, setVisibility] = useState<Visibility | null>(null);
  const [kind, setKind] = useState<GroupKind | null>(null);
  const [sort, setSort] = useState<{ field: GroupSortBy; direction: "asc" | "desc" } | null>(null);
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(PAGE_SIZE);
  const [createOpen, setCreateOpen] = useState(false);
  const [createBusy, setCreateBusy] = useState(false);

  useEffect(() => {
    const timer = setTimeout(() => {
      setDebouncedSearch(search.trim());
      setPage(1);
    }, 250);
    return () => clearTimeout(timer);
  }, [search]);

  const groupsQuery = useQuery({
    queryKey: [
      "groups",
      page,
      pageSize,
      debouncedSearch,
      visibility ?? "",
      kind ?? "",
      sort?.field ?? "",
      sort?.direction ?? "",
    ],
    queryFn: ({ signal }) => apiClient.listGroups({
      page,
      page_size: pageSize,
      query: debouncedSearch || undefined,
      visibility: visibility ?? undefined,
      kind: kind ?? undefined,
      sort_by: sort?.field,
      sort_direction: sort?.direction,
    }, { signal }),
    retry: false,
  });

  const groups = groupsQuery.data?.items ?? [];
  const pagination = groupsQuery.data?.pagination ?? null;

  useEffect(() => {
    if (pagination && page > Math.max(1, pagination.total_pages)) {
      setPage(Math.max(1, pagination.total_pages));
    }
  }, [page, pagination]);

  async function createGroup(draft: { key?: string; name: string; visibility: Visibility }) {
    setCreateBusy(true);
    try {
      await apiClient.createGroup({
        group_key: draft.key?.trim() ?? "",
        name: draft.name.trim(),
        visibility: draft.visibility,
        kind: "shared",
      });
      setCreateOpen(false);
      await groupsQuery.refetch();
      toast.success(t("groups.create"), { description: draft.name.trim(), duration: 2500 });
    } catch (error) {
      toast.error(t("common.error"), {
        description: error instanceof Error ? error.message : t("groups.createFailed"),
        duration: 5000,
      });
    } finally {
      setCreateBusy(false);
    }
  }

  function toggleSort(field: GroupSortBy) {
    setSort((current) => {
      if (current?.field !== field) {
        return { field, direction: "asc" };
      }
      return { field, direction: current.direction === "asc" ? "desc" : "asc" };
    });
    setPage(1);
  }

  const sortIcon = (field: GroupSortBy) => {
    if (sort?.field !== field) {
      return null;
    }
    return sort.direction === "asc" ? <ChevronUp aria-hidden="true" /> : <ChevronDown aria-hidden="true" />;
  };

  const columns = useMemo<ColumnDef<typeof dataTableFeatures, GroupResponse>[]>(() => [
    {
      accessorKey: "group_key",
      header: t("groups.groupKey"),
      cell: ({ row }) => <span className="font-mono text-xs whitespace-nowrap">{row.original.group_key}</span>,
    },
    {
      accessorKey: "name",
      header: t("groups.groupName"),
      cell: ({ row }) => (
        <Link
          to={groupUrl(row.original)}
          onClick={(event) => event.stopPropagation()}
          className="inline-flex max-w-80 items-center gap-1.5 font-semibold hover:underline"
          title={row.original.name}
        >
          <Users aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <span className="truncate">{row.original.name}</span>
        </Link>
      ),
    },
    {
      accessorKey: "visibility",
      header: t("groups.visibility"),
      cell: ({ row }) => <Badge>{visibilityLabel(t, row.original.visibility)}</Badge>,
    },
    {
      accessorKey: "kind",
      header: t("groups.kind"),
      cell: ({ row }) => <Badge>{groupKindLabel(t, row.original.kind)}</Badge>,
    },
    {
      accessorKey: "current_role",
      header: t("groups.currentRole"),
      cell: ({ row }) => (
        <Badge tone={roleBadgeVariant(row.original.current_role) === "default" ? "info" : "neutral"}>
          {membershipRoleLabel(t, row.original.current_role)}
        </Badge>
      ),
    },
    {
      accessorKey: "created_at",
      header: t("groups.createdAt"),
      cell: ({ row }) => <span className="whitespace-nowrap text-muted-foreground">{formatTimestamp(row.original.created_at)}</span>,
    },
  ], [t]);
  const table = useTable({ features: dataTableFeatures, data: groups, columns, getRowId: (group) => String(group.group_id) });
  const error = groupsQuery.error;

  const toolbar = (
    <div className="grid min-w-0 gap-3">
      <h1 className="text-lg font-semibold">{t("nav.groups")}</h1>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <div className="relative w-64 max-w-full">
            <Search
              aria-hidden="true"
              className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
            />
            <Input
              className="pl-8"
              value={search}
              aria-label={t("groups.groupName")}
              placeholder={t("groups.groupName")}
              data-testid="groups-search"
              onChange={(event) => setSearch(event.target.value)}
            />
          </div>
          <Select
            value={visibility ?? "__all__"}
            onValueChange={(next) => {
              setVisibility(next === "__all__" ? null : next as Visibility);
              setPage(1);
            }}
          >
            <SelectTrigger className="w-40" aria-label={t("groups.visibility")}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__all__">{t("groups.allVisibilities")}</SelectItem>
              <SelectItem value="private">{t("groups.visibilityOptions.private")}</SelectItem>
              <SelectItem value="public">{t("groups.visibilityOptions.public")}</SelectItem>
            </SelectContent>
          </Select>
          <Select
            value={kind ?? "__all__"}
            onValueChange={(next) => {
              setKind(next === "__all__" ? null : next as GroupKind);
              setPage(1);
            }}
          >
            <SelectTrigger className="w-40" aria-label={t("groups.kind")}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__all__">{t("groups.allKinds")}</SelectItem>
              <SelectItem value="shared">{t("groups.kindOptions.shared")}</SelectItem>
              <SelectItem value="personal">{t("groups.kindOptions.personal")}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <Button type="button" data-testid="groups-create" onClick={() => setCreateOpen(true)}>
          {t("groups.create")}
        </Button>
      </div>

      {error ? (
        <ErrorState density="compact" action={<Button type="button" variant="outline" onClick={() => void groupsQuery.refetch()}>
            {t("common.retry")}
          </Button>}>{error instanceof Error ? error.message : t("groups.loadFailed")}</ErrorState>
      ) : null}
    </div>
  );

  const pager = pagination ? (
    <TablePagination
      pagination={pagination}
      summary={pagination.total ? t("processingQueue.itemsCount", { shown: groups.length, total: pagination.total }) : undefined}
      onPage={setPage}
      onPageSize={(size) => {
        setPageSize(size);
        setPage(1);
      }}
    />
  ) : null;

  return (
    <div className="h-full min-w-0" data-testid="groups-list">
      <ListLayout toolbar={toolbar} pagination={pager}>
        <div key={`${page}:${pageSize}`} className="h-full min-w-0">
          {renderTable(table, error ? null : <span data-testid="groups-empty">{t("groups.emptyMessage")}</span>, "groups-row", {
            label: t("groups.groupType"),
            renderHeader: (header) => {
              const field = header.column.id;
              const label = <table.FlexRender header={header} />;
              if (field !== "group_key" && field !== "name" && field !== "created_at") return label;
              return (
                <button type="button" className="inline-flex items-center gap-1" onClick={() => toggleSort(field)}>
                  {label} {sortIcon(field)}
                </button>
              );
            },
            fill: true,
            className: "[container-type:size]!",
            busy: groupsQuery.isFetching,
            tableProps: { "data-testid": "groups-table" },
            rowProps: (row) => ({
              "data-testid": "groups-row",
              className: "cursor-pointer",
              onClick: () => navigate(groupUrl(row.original)),
            }),
          })}
        </div>
      </ListLayout>

      <GroupEntityDialog
        open={createOpen}
        title={t("groups.create")}
        busy={createBusy}
        submitLabel={t("groups.create")}
        showKey
        onOpenChange={setCreateOpen}
        onSubmit={(draft) => void createGroup(draft)}
      />
    </div>
  );
}
