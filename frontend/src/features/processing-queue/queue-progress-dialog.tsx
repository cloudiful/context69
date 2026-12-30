import { Dialog } from "@cloudiful/ui/overlay";
import { useTranslation } from "react-i18next";

import type { TaskResponse } from "@/services/api";

import { taskSubject } from "./queue-helpers";

export function QueueProgressDialog({ task, children, onClose, restoreFocus }: {
  task: TaskResponse;
  children: React.ReactNode;
  onClose: () => void;
  restoreFocus: () => void;
}) {
  const { t } = useTranslation();
  const subject = taskSubject(task);
  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose(); }}
      onCloseAutoFocus={(event) => { event.preventDefault(); restoreFocus(); }}
      className="w-[60rem]" closeLabel={t("common.close")}
      title={t("processingQueue.batchProgress")}
      description={<span className="flex flex-wrap items-baseline gap-x-3">
        {subject && subject !== task.task_id ? <span className="line-clamp-2" title={subject}>{subject}</span> : null}
        <code className="text-xs">{task.task_id}</code>
      </span>}>
      {children}
    </Dialog>
  );
}
