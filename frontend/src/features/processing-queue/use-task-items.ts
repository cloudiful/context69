import { skipToken, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";

import { apiClient } from "@/services/api";
import type { TaskItemResponse, TaskItemStatus, TaskResponse } from "@/services/api";

import { isActiveStatus } from "./queue-helpers";

/** Item page size for the expanded task panel. */
export const TASK_ITEMS_PAGE_SIZE = 100;
/** Periodic refresh only while the parent task is still active. */
export const TASK_ITEMS_REFRESH_MS = 3_000;

export function itemStatuses(): TaskItemStatus[] {
  return ["queued", "running", "waiting", "succeeded", "failed", "cancelled"];
}

const KNOWN_ITEM_STATUSES: ReadonlySet<string> = new Set(itemStatuses());

export function taskItemStatusLabel(
  t: (key: string) => string,
  status: string,
): string {
  return KNOWN_ITEM_STATUSES.has(status) ? t(`processingQueue.statuses.${status}`) : status;
}

export function otherTaskStatus(item: TaskItemResponse) {
  const status = item.active_file_status;
  return item.status === "failed" && status && isActiveStatus(status) ? status : null;
}

export const taskItemsKey = ["tasks", "items"] as const;

export interface TaskItemsResult {
  items: TaskItemResponse[];
  nextCursor: string | null;
  pageCount: number;
}

const blockedKey = ["tasks", "retry-blocked"] as const;
const noBlocks: readonly string[] = [];

export function setRetryBlocked(client: QueryClient, ids: readonly string[], blocked: boolean) {
  if (!ids.length) return;
  client.setQueryData<readonly string[]>(blockedKey, (current = noBlocks) => {
    const next = new Set(current);
    for (const id of ids) {
      if (blocked) next.add(id);
      else next.delete(id);
    }
    return next.size === current.length ? undefined : [...next];
  });
}

function useBlockedIds() {
  return useQuery<readonly string[]>({ queryKey: blockedKey, queryFn: skipToken }).data ?? noBlocks;
}

export function useRetryBlocked(task: TaskResponse) {
  const ids = useBlockedIds();
  return task.status === "failed" && ids.includes(task.task_id);
}

export function useRetryBlocks(items: TaskResponse[], selected: readonly string[]) {
  const client = useQueryClient();
  const ids = useBlockedIds();
  const relevant = useRef(new Set<string>());
  useEffect(() => {
    relevant.current = new Set(selected);
    for (const task of items) {
      if (task.status === "failed") relevant.current.add(task.task_id);
      else relevant.current.delete(task.task_id);
    }
  }, [items, selected]);
  useEffect(() => {
    if (!ids.length) return;
    const controller = new AbortController();
    const cursors = new Map<string, string>();
    let index = 0;
    let pending = false;
    const timer = setInterval(async () => {
      if (pending || document.visibilityState !== "visible") return;
      const polling = new Set(client.getQueriesData<TaskItemsResult>({ queryKey: taskItemsKey, type: "active" })
        .filter(([, data]) => data && !data.nextCursor && data.items.some(otherTaskStatus))
        .map(([key]) => key[2]));
      const candidates = ids.filter((id) => relevant.current.has(id) && !polling.has(id));
      if (!candidates.length) return;
      pending = true;
      const batch = Array.from({ length: Math.min(4, candidates.length) }, () => candidates[index++ % candidates.length]!);
      const released: string[] = [];
      await Promise.allSettled(batch.map(async (id) => {
        const page = await apiClient.getTaskItems(id, {
          status: "failed", limit: TASK_ITEMS_PAGE_SIZE, cursor: cursors.get(id),
        }, { signal: AbortSignal.any([controller.signal, AbortSignal.timeout(TASK_ITEMS_REFRESH_MS)]) });
        if (page.items.some((item) => !otherTaskStatus(item)) || (!page.items.length && !cursors.has(id))) {
          released.push(id);
        }
        if (page.next_cursor) cursors.set(id, page.next_cursor);
        else cursors.delete(id);
      }));
      if (!controller.signal.aborted) setRetryBlocked(client, released, false);
      pending = false;
    }, TASK_ITEMS_REFRESH_MS);
    return () => {
      clearInterval(timer);
      controller.abort();
    };
  }, [client, ids]);
  return ids;
}

export interface UseTaskItemsOptions {
  taskId: string;
  failedCount: number;
  /** Refreshing applies only while the task can still change. */
  active: boolean;
  /**
   * Revision of the parent task. A change, or the active-to-terminal
   * transition, means the loaded item pages may already be stale.
   */
  parentUpdatedAt?: string;
}

/**
 * Cursor-paged items for one expanded task.
 *
 * The request key carries the task id, the item status filter and how many pages
 * the operator has loaded, so a filter change or a different task cannot apply an
 * older response. `loadMore` extends that extent and keeps the rows already
 * shown, and the periodic refresh reloads exactly the loaded extent instead of
 * collapsing back to page one. A failed refresh keeps the last valid rows and
 * cursor; only an explicit retry clears the failure notice.
 */
export function useTaskItems({ taskId, active, parentUpdatedAt, failedCount }: UseTaskItemsOptions) {
  const [statusFilter, setStatusFilter] = useState<TaskItemStatus | null>(null);
  // Loaded page count is a request extent, not part of the query identity: a
  // failed load-more must keep the rows and cursor already shown, and only a
  // successful fetch may replace them.
  const extentRef = useRef(1);

  // A new task always starts from the first page with no item filter.
  const previousTaskRef = useRef(taskId);
  useEffect(() => {
    if (previousTaskRef.current === taskId) {
      return;
    }
    previousTaskRef.current = taskId;
    extentRef.current = 1;
    setStatusFilter(null);
  }, [taskId]);

  const applyStatusFilter = useCallback((next: TaskItemStatus | null) => {
    setStatusFilter((current) => {
      if (current === next) {
        return current;
      }
      extentRef.current = 1;
      return next;
    });
  }, []);

  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: [...taskItemsKey, taskId, statusFilter ?? "all"],
    queryFn: async ({ signal, queryKey }): Promise<TaskItemsResult> => {
      const loaded = queryClient.getQueryData<TaskItemsResult>(queryKey)?.pageCount ?? 0;
      const extent = Math.max(extentRef.current, loaded);
      let pageCount = 0;
      const collected: TaskItemResponse[] = [];
      let cursor: string | null = null;
      for (let page = 0; page < extent; page += 1) {
        const response = await apiClient.getTaskItems(taskId, {
          limit: TASK_ITEMS_PAGE_SIZE,
          status: statusFilter,
          ...(cursor === null ? {} : { cursor }),
        }, { signal });
        pageCount += 1;
        collected.push(...response.items);
        cursor = response.next_cursor ?? null;
        if (cursor === null) {
          break;
        }
      }
      return { items: collected, nextCursor: cursor, pageCount };
    },
    retry: false,
    refetchInterval: ({ state }) => {
      const changing = state.data?.items.some((item) => isActiveStatus(item.status) || otherTaskStatus(item));
      return active || state.isInvalidated || changing ? TASK_ITEMS_REFRESH_MS : false;
    },
    refetchIntervalInBackground: false,
    staleTime: 0,
  });

  // A parent revision or the final transition asks for one authoritative reload
  // of the loaded extent. React Query would cancel and restart an in-flight
  // request for a plain `refetch`, so a request that is already running absorbs
  // the demand and a single trailing reload runs once it settles.
  const pendingRefresh = useRef(false);
  const refreshInFlight = useRef(false);

  const startRefresh = useCallback(() => {
    pendingRefresh.current = false;
    refreshInFlight.current = true;
    void query.refetch({ cancelRefetch: false }).finally(() => {
      refreshInFlight.current = false;
      // Nothing else observes the flag; the flush effect below picks it up.
    });
  }, [query]);

  const requestRefresh = useCallback(() => {
    if (query.isFetching || refreshInFlight.current) {
      pendingRefresh.current = true;
      return;
    }
    startRefresh();
  }, [query.isFetching, startRefresh]);

  // One parent update is one refresh signal: a changed revision and the
  // active-to-terminal transition arrive together and must not queue twice.
  const previousParent = useRef({ revision: parentUpdatedAt, active });
  useEffect(() => {
    const previous = previousParent.current;
    previousParent.current = { revision: parentUpdatedAt, active };
    if (!previous.active && active && statusFilter === "failed") {
      applyStatusFilter(null);
    } else if (previous.revision !== parentUpdatedAt || previous.active !== active) {
      requestRefresh();
    }
  }, [active, parentUpdatedAt, requestRefresh, statusFilter, applyStatusFilter]);

  useEffect(() => {
    if (pendingRefresh.current && !refreshInFlight.current && !query.isFetching) {
      startRefresh();
    }
  }, [query.isFetching, startRefresh]);

  useEffect(() => {
    if (!query.isFetchedAfterMount || !query.isSuccess || (statusFilter && statusFilter !== "failed")) return;
    const failed = query.data.items.filter((item) => item.status === "failed");
    if (failed.some((item) => !otherTaskStatus(item)) || failedCount === 0) {
      setRetryBlocked(queryClient, [taskId], false);
    } else if (failed.length >= failedCount) {
      setRetryBlocked(queryClient, [taskId], true);
    }
  }, [failedCount, query.data, query.dataUpdatedAt, query.isFetchedAfterMount, query.isSuccess, queryClient, statusFilter, taskId]);

  const items = query.data?.items ?? [];
  const hasMore = (query.data?.nextCursor ?? null) !== null;

  const loadMore = useCallback(() => {
    if (!hasMore || query.isFetching) {
      return;
    }
    extentRef.current = (query.data?.pageCount ?? 1) + 1;
    void query.refetch();
  }, [hasMore, query]);

  return {
    items,
    hasMore,
    statusFilter,
    setStatusFilter: applyStatusFilter,
    loading: query.isLoading,
    loadingMore: query.isFetching && items.length > 0,
    // A refresh failure keeps the last valid list; the notice is informational.
    refreshFailed: query.isError && items.length > 0,
    error: query.isError && items.length === 0 ? query.error : null,
    reload: () => {
      void query.refetch();
    },
    loadMore,
  };
}
