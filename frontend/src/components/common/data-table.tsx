import { DataTableView, type DataTableViewProps } from "@cloudiful/ui/table";
import {
  columnVisibilityFeature,
  rowSelectionFeature,
  tableFeatures,
  type ReactTable,
  type RowData,
} from "@tanstack/react-table";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { useResolvedTheme } from "@/hooks/use-preferences";

export const dataTableFeatures = tableFeatures({
  columnVisibilityFeature,
  rowSelectionFeature,
});

type TableOptions<TData extends RowData> = Omit<
  DataTableViewProps<typeof dataTableFeatures, TData>,
  "table" | "emptyContent" | "label" | "theme"
> & { label?: string };

function SharedTable<TData extends RowData>({
  table,
  emptyLabel,
  rowTestId,
  options,
}: {
  table: ReactTable<typeof dataTableFeatures, TData>;
  emptyLabel: ReactNode;
  rowTestId: string;
  options: TableOptions<TData>;
}) {
  const { t } = useTranslation();
  const theme = useResolvedTheme();
  return (
    <DataTableView
      density="compact"
      rowProps={(row) => ({ "data-testid": rowTestId, "data-selected": row.getIsSelected() })}
      {...options}
      table={table}
      label={options.label ?? t(rowTestId === "git-connection-row" ? "groups.gitSources.connectionsTitle"
        : rowTestId === "git-source-row" ? "groups.gitSources.sourcesTitle"
          : rowTestId === "git-file-row" ? "groups.gitSources.files" : "processingQueue.task")}
      emptyContent={emptyLabel}
      theme={theme}
    />
  );
}

export function renderTable<TData extends RowData>(
  table: ReactTable<typeof dataTableFeatures, TData>,
  emptyLabel: ReactNode,
  rowTestId: string,
  options: TableOptions<TData> = {},
) {
  return <SharedTable table={table} emptyLabel={emptyLabel} rowTestId={rowTestId} options={options} />;
}
