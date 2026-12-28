import { HeaderPath, type HeaderPathItem } from "@cloudiful/ui";
import { useTranslation } from "react-i18next";
import { Link, useLocation } from "react-router";

import { SEGMENT_LABEL_KEYS } from "./app-nav";

/**
 * Decodes one raw URL path segment for display. A malformed percent escape is
 * shown as it appears instead of throwing, so an odd URL cannot break the
 * shell.
 */
export function decodePathSegment(segment: string): string {
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}

/**
 * Splits the raw pathname so an encoded slash stays inside one segment, then
 * keeps each original encoded segment for link construction. Decoding the whole
 * pathname first would turn `stock%2Falpha` into two labels and link to a group
 * that does not exist.
 */
export function breadcrumbTrail(
  pathname: string,
): Array<{ segment: string; href: string }> {
  const segments = pathname.split("/").filter(Boolean);

  return segments.map((segment, index) => ({
    segment,
    href: `/${segments.slice(0, index + 1).join("/")}`,
  }));
}

/** Section roots that have no index route; their label stays plain text. */
const NON_NAVIGABLE_SEGMENTS = new Set(["documents"]);

export function AppBreadcrumbs() {
  const { t } = useTranslation();
  const location = useLocation();
  const trail = breadcrumbTrail(location.pathname);
  const items: HeaderPathItem[] = [
    { key: "/", label: t("app.title"), href: "/" },
    ...trail.map<HeaderPathItem>(({ segment, href }, index) => {
      const labelKey = SEGMENT_LABEL_KEYS[segment];
      const isLast = index === trail.length - 1;
      const label = labelKey ? t(labelKey) : decodePathSegment(segment);

      if (isLast || NON_NAVIGABLE_SEGMENTS.has(segment)) {
        return { key: href, label };
      }
      return { key: href, label, href };
    }),
  ];

  return (
    <HeaderPath
      label={t("app.breadcrumbs")}
      items={items}
      renderLink={(item, children, { href, ...anchorProps }) => (
        <Link {...anchorProps} to={href}>
          {children}
        </Link>
      )}
    />
  );
}
