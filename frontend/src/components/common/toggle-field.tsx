import { Switch } from "@cloudiful/ui/controls";
import { cn } from "@/lib/utils";

import { FormField, type FieldLayout } from "./form-field";

export function ToggleField({
  id,
  label,
  checked,
  onCheckedChange,
  helper,
  testId,
  disabled,
  className,
  layout = "stacked",
}: {
  id: string;
  label: string;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  helper?: string;
  testId?: string;
  disabled?: boolean;
  className?: string;
  layout?: FieldLayout;
}) {
  const control = (
    <Switch
      id={id}
      data-testid={testId}
      checked={checked}
      disabled={disabled}
      onChange={(event) => onCheckedChange(event.currentTarget.checked)}
    />
  );
  const labelText = (
    <label htmlFor={id} className="text-sm leading-tight">
      {label}
    </label>
  );
  const helperText = helper ? <p className="text-xs text-muted-foreground">{helper}</p> : null;

  if (layout === "row") {
    return (
      <FormField layout="row" className={className} label={label} htmlFor={id} helper={helper}>{control}</FormField>
    );
  }

  return (
    <div className={cn("flex items-start gap-2", className)}>
      {control}
      <div className="grid gap-0.5">
        {labelText}
        {helperText}
      </div>
    </div>
  );
}
