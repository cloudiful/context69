import { ErrorState, LoadingState } from "@cloudiful/ui/feedback";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { Button } from "@cloudiful/ui/controls";

import { useSettings } from "./settings-context";
import { errorMessage } from "./settings-error";

/**
 * Holds a section's fields until the shared settings load has produced drafts,
 * so no section renders default values as if they were the stored settings.
 */
export function SettingsGate({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const { page } = useSettings();

  if (page.loadError) {
    return (
      <ErrorState density="compact" title={t("settings.loadFailed")}
        action={<Button variant="outline" onClick={page.reload}>{t("common.retry")}</Button>}>
        {errorMessage(page.loadError, t("settings.loadFailed"))}
      </ErrorState>
    );
  }

  if (page.loading) {
    return <LoadingState density="compact">{t("settings.loadingMessage")}</LoadingState>;
  }

  return <>{children}</>;
}
