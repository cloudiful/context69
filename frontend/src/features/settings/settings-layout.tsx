import { Loader2 } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Outlet, useBlocker, useLocation, useNavigate } from "react-router";

import { ConfirmDialog } from "@/components/common/confirm-dialog";
import { Button as LinkButton } from "@/components/ui/button";
import { Badge, Button } from "@cloudiful/ui/controls";
import { SettingsLayout as SharedSettingsLayout } from "@cloudiful/ui/form";
import { useAuthSession } from "@/hooks/use-auth";
import { cn } from "@/lib/utils";

import { SettingsProvider, useSettings } from "./settings-context";
import { visibleSettingsSections } from "./settings-nav";

/** Shared settings frame: section navigation, shared Save, and the leave guard. */
export function SettingsLayout() {
  return (
    <SettingsProvider>
      <SettingsLayoutContent />
    </SettingsProvider>
  );
}

function SettingsLayoutContent() {
  const { t } = useTranslation();
  const { user } = useAuthSession();
  const location = useLocation();
  const navigate = useNavigate();
  const { page } = useSettings();
  const [leaveOpen, setLeaveOpen] = useState(false);

  const sections = visibleSettingsSections(user?.is_admin === true);
  const blocker = useBlocker(({ currentLocation, nextLocation }) => (
    page.hasChanges && currentLocation.pathname !== nextLocation.pathname
  ));

  // A selected tokenizer preset that this process has not prepared blocks the
  // save: the deployment would chunk with a tokenizer it cannot use yet. The
  // owner derives that decision; the runtime section shows the state and retry.
  useEffect(() => {
    if (blocker.state === "blocked") {
      setLeaveOpen(true);
    }
  }, [blocker.state]);

  return (
    <section
      data-testid="settings-page-scroll"
      className="grid min-w-0 content-start gap-2 pb-16"
    >
      <SharedSettingsLayout navigation={
        <nav aria-label={t("nav.settings")}>
          <ul className="flex gap-0.5 @3xl:grid">
            {sections.map((section) => {
              const active = location.pathname === section.path;
              return (
                <li key={section.key}>
                  <LinkButton
                    asChild
                    variant="ghost"
                    className={cn("w-full justify-start", active && "bg-muted font-medium")}
                  >
                    <a
                      href={section.path}
                      aria-current={active ? "page" : undefined}
                      onClick={(event) => {
                        event.preventDefault();
                        navigate(section.path);
                      }}
                    >
                      {t(section.labelKey)}
                    </a>
                  </LinkButton>
                </li>
              );
            })}
          </ul>
        </nav>
      }>
        <div className="grid min-w-0 content-start gap-3">
          {/*
            The navigation already names the settings page and the active
            section, so the page keeps only a screen-reader heading and the
            save-state badges here.
          */}
          <h1 className="sr-only">{t("nav.settings")}</h1>
          {page.hasChanges || page.saveMessage ? (
            <div className="flex flex-wrap items-center justify-end gap-1.5">
              {page.hasChanges ? (
                <Badge>{t("settings.status.pending")}</Badge>
              ) : null}
              {page.saveMessage ? <Badge>{page.saveMessage}</Badge> : null}
            </div>
          ) : null}

          <Outlet />
        </div>
      </SharedSettingsLayout>

      <div className="fixed inset-x-0 bottom-0 z-30 flex justify-end border-t bg-background/95 px-4 py-2 backdrop-blur">
        <Button
          type="button"
          data-testid="settings-save"
          className="min-w-28"
          disabled={page.saving || !page.hasChanges || page.tokenizerSaveBlocked}
          aria-busy={page.saving}
          onClick={() => void page.saveSettings()}
        >
          {page.saving ? <Loader2 aria-hidden="true" className="animate-spin" /> : null}
          {page.saving ? t("common.loading") : t("common.save")}
        </Button>
      </div>

      <ConfirmDialog
        open={leaveOpen}
        title={t("settings.status.pending")}
        message={t("settings.unsavedChanges")}
        acceptLabel={t("settings.leavePage")}
        onAccept={() => {
          setLeaveOpen(false);
          blocker.proceed?.();
        }}
        onCancel={() => {
          setLeaveOpen(false);
          blocker.reset?.();
        }}
      />

      {/*
        The compatibility prompt belongs to the shared Save, not to the runtime
        section: a save can start from any section, and cancelling must hold
        back every group in that save plan.
      */}
      <ConfirmDialog
        open={page.compatibilityOpen}
        title={t("settings.runtime.compatibilityTitle")}
        message={t("settings.runtime.compatibilityConfirm")}
        acceptLabel={t("settings.runtime.compatibilityAccept")}
        onAccept={page.confirmCompatibility}
        onCancel={page.cancelCompatibility}
      />
    </section>
  );
}
