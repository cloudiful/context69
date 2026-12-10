import { TablePagination as SharedTablePagination } from "@cloudiful/ui/table";
import { useTranslation } from "react-i18next";

import { useResolvedTheme } from "@/hooks/use-preferences";
import type { Pagination } from "@/services/api";

const DEFAULT_PAGE_SIZE_OPTIONS = [25, 50, 100];

export function TablePagination({
  pagination,
  onPage,
  onPageSize,
  pageSizeOptions = DEFAULT_PAGE_SIZE_OPTIONS,
}: {
  pagination: Pagination;
  onPage: (page: number) => void;
  onPageSize: (pageSize: number) => void;
  pageSizeOptions?: readonly number[];
}) {
  const { t } = useTranslation();
  const theme = useResolvedTheme();

  return (
    <SharedTablePagination
      pageIndex={pagination.page - 1}
      pageCount={Math.max(1, pagination.total_pages)}
      pageSize={pagination.page_size}
      pageSizeOptions={pageSizeOptions}
      onPageChange={(index) => onPage(index + 1)}
      onPageSizeChange={onPageSize}
      theme={theme}
      density="compact"
      label={t("common.pageOf", { page: pagination.page, totalPages: Math.max(1, pagination.total_pages) })}
      labels={{
        previous: t("common.previous"),
        next: t("common.next"),
        pageSize: t("common.itemsPerPage"),
        page: (page, totalPages) => t("common.pageOf", { page, totalPages }),
        goToPage: (page) => t("common.pageOf", { page, totalPages: Math.max(1, pagination.total_pages) }),
      }}
    />
  );
}
