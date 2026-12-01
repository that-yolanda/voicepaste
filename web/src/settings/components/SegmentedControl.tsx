import type { ReactNode } from "react";

interface SegmentedOption {
  value: string;
  label: ReactNode;
  ariaLabel?: string;
  /** Unavailable, but still hoverable and focusable so `disabledReason` can be read. */
  disabled?: boolean;
  /** Tooltip shown instead of `ariaLabel` while the option is disabled. */
  disabledReason?: string;
}

interface SegmentedControlProps {
  options: SegmentedOption[];
  value: string;
  onChange: (value: string) => void;
  label?: string;
  role?: "tablist";
  align?: "start" | "end";
  className?: string;
}

export function SegmentedControl({
  options,
  value,
  onChange,
  label,
  role,
  align = "end",
  className = "",
}: SegmentedControlProps) {
  return (
    <div
      {...(role === "tablist"
        ? { role: "tablist", "aria-label": label }
        : { role: "group", "aria-label": label })}
      className={`relative inline-flex shrink-0 rounded-lg bg-fill-subtle p-0.5 ${align === "end" ? "ml-auto" : ""} ${className}`}
    >
      {options.map((opt) => {
        const selected = value === opt.value;
        // `aria-disabled` rather than the `disabled` attribute: a natively disabled
        // button ignores hover, so its explanation could never be shown.
        let state = "text-text-dim hover:text-text";
        if (opt.disabled) state = "text-text-muted cursor-not-allowed";
        else if (selected)
          state = "text-accent bg-surface-solid shadow-sm ring-1 ring-inset ring-border";
        return (
          <button
            key={opt.value}
            type="button"
            aria-label={opt.ariaLabel}
            title={opt.disabled ? (opt.disabledReason ?? opt.ariaLabel) : opt.ariaLabel}
            aria-disabled={opt.disabled || undefined}
            {...(role === "tablist"
              ? { role: "tab", "aria-selected": selected }
              : { "aria-pressed": selected })}
            data-selected={selected}
            className={`relative z-1 flex min-w-0 items-center justify-center whitespace-nowrap rounded-md px-3 py-1.5 text-sm font-medium transition-colors focus-visible:outline focus-visible:outline-accent ${state}`}
            onClick={() => {
              if (!opt.disabled) onChange(opt.value);
            }}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}
