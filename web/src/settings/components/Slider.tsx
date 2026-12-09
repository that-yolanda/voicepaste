import { type ComponentPropsWithoutRef, useRef, useState } from "react";

interface SliderProps
  extends Pick<ComponentPropsWithoutRef<"input">, "aria-label" | "aria-describedby"> {
  /** Discrete stops, left to right. */
  steps: readonly { value: string; label: string }[];
  value: string;
  /**
   * Called once a stop is committed: on release after a drag, after a keyboard
   * change, or on blur while a drag is still pending. Moving the thumb during a
   * drag only previews — every commit is a full config save.
   */
  onChange: (value: string) => void;
  disabled?: boolean;
}

export function Slider({ steps, value, onChange, disabled = false, ...props }: SliderProps) {
  const last = steps.length - 1;
  const committed = Math.max(
    0,
    steps.findIndex((step) => step.value === value),
  );
  // Index under the thumb while a drag is in progress; null when idle.
  const drag = useRef<number | null>(null);
  const [preview, setPreview] = useState<number | null>(null);
  const current = preview ?? committed;

  const commit = () => {
    const held = drag.current;
    drag.current = null;
    setPreview(null);
    if (held !== null && held !== committed) onChange(steps[held].value);
  };

  const fill = last > 0 ? (current / last) * 100 : 100;
  return (
    <div
      className={`flex w-full items-center gap-3 ${disabled ? "opacity-50 pointer-events-none" : ""}`}
    >
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <input
          type="range"
          min={0}
          max={last}
          step={1}
          value={current}
          disabled={disabled}
          aria-valuetext={steps[current].label}
          className="h-1.5 w-full cursor-pointer appearance-none rounded-full focus:outline-none focus:ring-1 focus:ring-accent-dim [&::-webkit-slider-thumb]:size-3.5 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:bg-accent [&::-webkit-slider-thumb]:shadow"
          style={{
            background: `linear-gradient(to right, var(--color-accent) ${fill}%, var(--color-fill-track) ${fill}%)`,
          }}
          onPointerDown={() => {
            drag.current = current;
          }}
          onChange={(event) => {
            const next = Number(event.target.value);
            if (drag.current !== null) {
              drag.current = next;
              setPreview(next);
            } else if (next !== committed) {
              onChange(steps[next].value);
            }
          }}
          onPointerUp={commit}
          onPointerCancel={commit}
          onBlur={commit}
          {...props}
        />
        <div className="flex justify-between" aria-hidden="true">
          {steps.map((step) => (
            <span key={step.value} className="size-1 rounded-full bg-fill-track" />
          ))}
        </div>
      </div>
      <span className="min-w-8 shrink-0 text-right text-sm text-text-dim">
        {steps[current].label}
      </span>
    </div>
  );
}
