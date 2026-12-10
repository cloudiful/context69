import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuPortal, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuPortal, DropdownMenuTrigger, MenuTriggerButton, RowContextMenuTrigger } from "@cloudiful/ui/menu";
import { useTable, type CellContext, type ColumnDef } from "@tanstack/react-table";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { TablePagination } from "@/components/common/table-pagination";
import { FormField } from "@/components/common/form-field";
import { StatusBadge, type StatusTone } from "@/components/common/status-badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { dataTableFeatures, renderTable } from "@/components/common/data-table";
import { useResolvedTheme } from "@/hooks/use-preferences";
import { apiClient } from "@/services/api";
import type { CreateMetadataIndexRequest, MetadataIndexResponse } from "@/services/api";

type MetadataDataType = CreateMetadataIndexRequest["data_type"];
type MetadataValueKind = CreateMetadataIndexRequest["value_kind"];

const DATA_TYPES: MetadataDataType[] = ["keyword", "integer", "float", "boolean", "datetime"];
const VALUE_KINDS: MetadataValueKind[] = ["scalar", "array"];
const PAGE_SIZE = 50;
const MAX_POLLS = 20;
const MetadataActionsContext = createContext<(row: MetadataIndexResponse) => ReactNode>(() => null);

function MetadataActionsCell({ row }: CellContext<typeof dataTableFeatures, MetadataIndexResponse, unknown>) {
  return useContext(MetadataActionsContext)(row.original);
}

function statusTone(status: MetadataIndexResponse["status"]): StatusTone {
  switch (status) {
    case "building":
      return "active";
    case "ready":
      return "success";
    case "failed":
      return "failure";
    case "deleting":
      return "warning";
    default:
      return "neutral";
  }
}

export function MetadataIndexesSection({
  groupPath,
  canManage,
}: {
  groupPath: string;
  canManage: boolean;
}) {
  const { t } = useTranslation();
  const theme = useResolvedTheme();
  const queryClient = useQueryClient();
  const [sourceKey, setSourceKey] = useState("");
  const [activeSourceKey, setActiveSourceKey] = useState("");
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(PAGE_SIZE);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [path, setPath] = useState("");
  const [dataType, setDataType] = useState<MetadataDataType>("keyword");
  const [valueKind, setValueKind] = useState<MetadataValueKind>("scalar");
  const [sortable, setSortable] = useState(false);

  useEffect(() => {
    setSourceKey("");
    setActiveSourceKey("");
    setPage(1);
  }, [groupPath]);

  const indexesQuery = useQuery({
    queryKey: ["metadata-indexes", groupPath, activeSourceKey, page, pageSize],
    queryFn: ({ signal }) => apiClient.listMetadataIndexes(groupPath, activeSourceKey, {
      page,
      pageSize,
    }, { signal }),
    enabled: !!activeSourceKey,
    retry: false,
    refetchInterval: (query) => {
      const data = query.state.data;
      const unsettled = data?.items.some((row) => row.status === "building" || row.status === "deleting");
      return unsettled && query.state.dataUpdateCount <= MAX_POLLS ? 2000 : false;
    },
  });

  const rows = indexesQuery.data?.items ?? [];
  const pagination = indexesQuery.data?.pagination ?? null;

  function invalidate() {
    return queryClient.invalidateQueries({ queryKey: ["metadata-indexes", groupPath] });
  }

  const createMutation = useMutation({
    mutationFn: () => apiClient.createMetadataIndex(groupPath, activeSourceKey, {
      path: path.trim(),
      data_type: dataType,
      value_kind: valueKind,
      sortable,
    }),
    onSuccess: async () => {
      setDialogOpen(false);
      setPath("");
      await invalidate();
    },
    onError: (error) => {
      toast.error(t("common.error"), {
        description: error instanceof Error ? error.message : t("metadataIndexes.loadFailed"),
      });
    },
    retry: false,
  });

  const retryMutation = useMutation({
    mutationFn: (row: MetadataIndexResponse) => apiClient.retryMetadataIndex(groupPath, row.index_id),
    onSuccess: () => invalidate(),
    onError: (error) => {
      toast.error(t("common.error"), {
        description: error instanceof Error ? error.message : t("metadataIndexes.loadFailed"),
      });
    },
    retry: false,
  });

  const deleteMutation = useMutation({
    mutationFn: (row: MetadataIndexResponse) => apiClient.deleteMetadataIndex(groupPath, row.index_id),
    onSuccess: () => invalidate(),
    onError: (error) => {
      toast.error(t("common.error"), {
        description: error instanceof Error ? error.message : t("metadataIndexes.loadFailed"),
      });
    },
    retry: false,
  });

  function menuItems(row: MetadataIndexResponse, context: boolean) {
    const Item = context ? ContextMenuItem : DropdownMenuItem;
    return <>
      {row.status === "failed" ? <Item disabled={retryMutation.isPending} onSelect={() => retryMutation.mutate(row)}>{t("common.retry")}</Item> : null}
      <Item data-variant="destructive" disabled={deleteMutation.isPending} onSelect={() => deleteMutation.mutate(row)}>{t("common.delete")}</Item>
    </>;
  }

  function renderActions(row: MetadataIndexResponse) {
    return <DropdownMenu>
      <DropdownMenuTrigger asChild><MenuTriggerButton data-theme={theme} aria-label={`${t("common.actions")}: ${row.path}`} onClick={(event) => event.stopPropagation()} /></DropdownMenuTrigger>
      <DropdownMenuPortal><DropdownMenuContent data-theme={theme} align="end" onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(row, false)}</DropdownMenuContent></DropdownMenuPortal>
    </DropdownMenu>;
  }

  const columns: ColumnDef<typeof dataTableFeatures, MetadataIndexResponse>[] = [
    { id: "path", header: t("metadataIndexes.path"), cell: ({ row }) => <span className="font-mono text-xs">{row.original.path}</span> },
    { id: "data_type", header: t("metadataIndexes.type"), cell: ({ row }) => <span className="text-sm">{row.original.data_type}</span> },
    { id: "value_kind", header: t("metadataIndexes.kind"), cell: ({ row }) => <span className="text-sm">{row.original.value_kind}</span> },
    { id: "status", header: t("metadataIndexes.status"), cell: ({ row }) => <StatusBadge tone={statusTone(row.original.status)} title={row.original.error_message ?? undefined}>{row.original.status}</StatusBadge> },
  ];
  if (canManage) columns.push({ id: "actions", header: "", cell: MetadataActionsCell });
  const table = useTable({ features: dataTableFeatures, data: rows, columns, getRowId: (row) => row.index_id });

  const canSubmit = activeSourceKey.length > 0 && path.trim().length > 0
    && !(valueKind === "array" && sortable);

  return (
    <section className="grid gap-3 rounded-lg border p-3" data-testid="metadata-indexes">
      <div className="flex flex-wrap items-end gap-2">
        <FormField label={t("metadataIndexes.sourceKey")} htmlFor="metadata-source-key" className="min-w-56 flex-1">
          <Input
            id="metadata-source-key"
            value={sourceKey}
            data-testid="metadata-source-key"
            onChange={(event) => setSourceKey(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                setActiveSourceKey(sourceKey.trim());
                setPage(1);
              }
            }}
          />
        </FormField>
        <Button
          type="button"
          variant="outline"
          disabled={indexesQuery.isFetching || !sourceKey.trim()}
          onClick={() => {
            setActiveSourceKey(sourceKey.trim());
            setPage(1);
          }}
        >
          {t("common.refresh")}
        </Button>
        {canManage ? (
          <Button
            type="button"
            disabled={!activeSourceKey}
            data-testid="metadata-add"
            onClick={() => setDialogOpen(true)}
          >
            {t("metadataIndexes.add")}
          </Button>
        ) : null}
      </div>

      {indexesQuery.error ? (
        <p role="alert" className="text-sm text-destructive">
          {indexesQuery.error instanceof Error ? indexesQuery.error.message : t("metadataIndexes.loadFailed")}
        </p>
      ) : null}

      <MetadataActionsContext value={renderActions}>{renderTable(table, t("metadataIndexes.empty"), "metadata-row", {
        label: t("document.metadata"),
        busy: indexesQuery.isFetching,
        headerProps: (header) => ({ className: header.column.id === "actions" ? "w-10" : undefined }),
        wrapRow: ({ original: row }, rowElement) => canManage ? <ContextMenu key={row.index_id}>
          <RowContextMenuTrigger>{rowElement}</RowContextMenuTrigger>
          <ContextMenuPortal><ContextMenuContent data-theme={theme} onClick={(event) => event.stopPropagation()} onContextMenu={(event) => event.stopPropagation()}>{menuItems(row, true)}</ContextMenuContent></ContextMenuPortal>
        </ContextMenu> : rowElement,
      })}</MetadataActionsContext>

      {pagination ? (
        <TablePagination
          pagination={pagination}
          onPage={setPage}
          onPageSize={(size) => {
            setPageSize(size);
            setPage(1);
          }}
        />
      ) : null}

      <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t("metadataIndexes.add")}</DialogTitle>
            <DialogDescription>{t("metadataIndexes.addDescription", { source: activeSourceKey })}</DialogDescription>
          </DialogHeader>
          <div className="grid gap-3">
            <FormField label={t("metadataIndexes.path")} htmlFor="metadata-path">
              <Input
                id="metadata-path"
                value={path}
                autoFocus
                data-testid="metadata-path"
                onChange={(event) => setPath(event.target.value)}
              />
            </FormField>
            <FormField label={t("metadataIndexes.type")} htmlFor="metadata-type">
              <Select value={dataType} onValueChange={(next) => setDataType(next as MetadataDataType)}>
                <SelectTrigger id="metadata-type" className="w-full"><SelectValue /></SelectTrigger>
                <SelectContent>
                  {DATA_TYPES.map((option) => <SelectItem key={option} value={option}>{option}</SelectItem>)}
                </SelectContent>
              </Select>
            </FormField>
            <FormField label={t("metadataIndexes.kind")} htmlFor="metadata-kind">
              <Select value={valueKind} onValueChange={(next) => setValueKind(next as MetadataValueKind)}>
                <SelectTrigger id="metadata-kind" className="w-full"><SelectValue /></SelectTrigger>
                <SelectContent>
                  {VALUE_KINDS.map((option) => <SelectItem key={option} value={option}>{option}</SelectItem>)}
                </SelectContent>
              </Select>
            </FormField>
            <label className="flex items-center gap-2 text-sm">
              <Checkbox
                checked={sortable}
                disabled={valueKind === "array"}
                onCheckedChange={(checked) => setSortable(checked === true)}
              />
              {t("metadataIndexes.sortable")}
            </label>
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setDialogOpen(false)}>
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              disabled={!canSubmit || createMutation.isPending}
              aria-busy={createMutation.isPending}
              onClick={() => createMutation.mutate()}
            >
              {t("common.create")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}
