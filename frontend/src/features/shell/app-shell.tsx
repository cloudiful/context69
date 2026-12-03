import { AppShell as SharedAppShell, type NavItem } from "@cloudiful/ui";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, Outlet, useLocation } from "react-router";

import { useIsMobile } from "@/hooks/use-mobile";
import { usePreferences } from "@/hooks/use-preferences";

import { AppBreadcrumbs } from "./app-breadcrumbs";
import { APP_NAV_ITEMS } from "./app-nav";
import { UserMenu } from "./user-menu";

export function AppShell() {
  const { t } = useTranslation();
  const { pathname } = useLocation();
  const { theme, locale } = usePreferences();
  const isMobile = useIsMobile();
  const [collapsed, setCollapsed] = useState(() =>
    document.cookie.split("; ").includes("sidebar_state=false"),
  );
  const [mobileOpen, setMobileOpen] = useState(false);
  const [userMenuOpen, setUserMenuOpen] = useState(false);
  const changeCollapsed = useCallback((next: boolean) => {
    setCollapsed(next);
    document.cookie = `sidebar_state=${!next}; path=/; max-age=${60 * 60 * 24 * 7}`;
  }, []);

  useEffect(() => {
    setMobileOpen(false);
  }, [pathname]);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "b" && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        if (isMobile) {
          if (!userMenuOpen) setMobileOpen((open) => !open);
        } else {
          changeCollapsed(!collapsed);
        }
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [changeCollapsed, collapsed, isMobile, userMenuOpen]);

  const items: NavItem[] = APP_NAV_ITEMS.map((item) => ({
    key: item.to,
    href: item.to,
    match: "prefix",
    label: t(item.labelKey),
    icon: <item.icon aria-hidden="true" />,
  }));

  return (
    <SharedAppShell
      items={items}
      pathname={pathname}
      brand={t("app.title")}
      brandHref="/"
      locale={locale}
      theme={theme}
      collapsed={collapsed}
      onCollapsedChange={changeCollapsed}
      mobileOpen={mobileOpen}
      onMobileOpenChange={setMobileOpen}
      mobileDismissible={!userMenuOpen}
      header={<AppBreadcrumbs />}
      footer={<UserMenu compact={collapsed && !isMobile} onOpenChange={setUserMenuOpen} />}
      contentClassName="flex min-h-0 min-w-0 flex-col overflow-x-hidden"
      renderLink={(item, children, { href, ...anchorProps }) => (
        <Link {...anchorProps} to={href}>{children}</Link>
      )}
    >
      <Outlet />
    </SharedAppShell>
  );
}
