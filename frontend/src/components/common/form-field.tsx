import { FormField as SharedField, SettingsFieldRow } from "@cloudiful/ui/form";
import type { ReactNode } from "react";

import { cn } from "@/lib/utils";

export type FieldLayout = "stacked" | "row";

/**
 * Shared settings row grid: a fixed label column and the value column on
 * desktop, collapsing to one stacked column on narrow screens.
 */
export function FormField({
  label,
  htmlFor,
  helper,
  error,
  children,
  className,
  layout = "stacked",
  controlClassName,
}: {
  label: string;
  htmlFor?: string;
  helper?: string;
  error?: string | null;
  children: ReactNode;
  className?: string;
  layout?: FieldLayout;
  controlClassName?: string;
}) {
  if (layout === "row") {
    const row = (
      <SettingsFieldRow label={label} htmlFor={htmlFor} hint={helper || undefined}
        error={error ? <span role="alert">{error}</span> : undefined}>
        <div className={cn("w-full max-w-md", controlClassName)}>{children}</div>
      </SettingsFieldRow>
    );
    return className ? <div className={className}>{row}</div> : row;
  }
  if (htmlFor) {
    const field = (
      <SharedField label={label} htmlFor={htmlFor} layout={layout} hint={helper || undefined}
        error={error ? <span role="alert">{error}</span> : undefined}>
        <div className={cn("w-full", controlClassName)}>{children}</div>
      </SharedField>
    );
    return className ? <div className={className}>{field}</div> : field;
  }
  const helperText = helper ? <p className="text-xs text-muted-foreground">{helper}</p> : null;
  const errorText = error ? (
    <p role="alert" className="text-xs text-destructive">
      {error}
    </p>
  ) : null;

  return (
    <div className={cn("grid gap-1.5", className)}>
      <label htmlFor={htmlFor} className="text-sm font-medium leading-none">
        {label}
      </label>
      {children}
      {helperText}
      {errorText}
    </div>
  );
}
