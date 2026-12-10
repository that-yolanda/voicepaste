import { type ComponentPropsWithoutRef, type CSSProperties, useRef, useState } from "react";

interface SliderProps
  extends Pick<ComponentPropsWithoutRef<"input">, "aria-label" | "aria-describedby"> {
  /** Discrete stops, left to right. A stop's value is also its name. */
  steps: readonly string[];
  value: string;
  /**
   * Called once a stop is committed: on release after a drag, after a keyboard
   * change, or on blur while a drag is still pending. Moving the thumb during a
   * drag only previews — every commit is a full config save.
   */
  onChange: (value: string) => void;
  /** Names the current position when it is not the name of the stop under the thumb. */
  label?: string;
  disabled?: boolean;
  className?: string;
}

/** Thumb size in rem; a stop's centre sits half of it in from each end of the track. */
const THUMB_REM = 0.875;
/** How the thumb and the filled part of the track move between stops, unless they follow a pressed pointer. */
const SLIDE = "transition-[left] duration-200 ease-out motion-reduce:transition-none";

/**
 * Left edge of stop `index`'s centre. As with a native one, the thumb does not
 * leave the track: its centre travels between half a thumb in from each end.
 */
function stopLeft(index: number, last: number): string {
  const ratio = last > 0 ? index / last : 1;
  // A percentage plus a length is a `calc()` shape browsers animate between.
  return `calc(${(ratio * 100).toFixed(4)}% + ${(((1 - 2 * ratio) * THUMB_REM) / 2).toFixed(4)}rem)`;
}

/** The stop whose centre is nearest to page coordinate `x` on a track the width of `box`. */
function stopAt(x: number, box: DOMRect, thumb: number, last: number): number {
  const travel = box.width - thumb;
  if (travel <= 0 || last === 0) return 0;
  const ratio = (x - box.left - thumb / 2) / travel;
  return Math.min(last, Math.max(0, Math.round(ratio * last)));
}

export function Slider({
  steps,
  value,
  onChange,
  label,
  disabled = false,
  className = "",
  ...props
}: SliderProps) {
  const last = steps.length - 1;
  const committed = Math.max(0, steps.indexOf(value));
  // The press in progress: how far the pointer grabbed the thumb off its centre,
  // the stop under the thumb, and whether the thumb still slides to that stop.
  const [press, setPress] = useState<{ grab: number; slides: boolean; index: number } | null>(null);
  const thumb = useRef<HTMLSpanElement>(null);
  const current = press?.index ?? committed;
  // A press that follows the pointer moves the thumb at once; every other move slides.
  const motion = press && !press.slides ? "" : SLIDE;
  const text = label ?? steps[current];
  // The filled part of the track ends where the thumb's centre is, so both take one position.
  const left = stopLeft(current, last);

  const commit = () => {
    const released = press;
    setPress(null);
    if (released && released.index !== committed) onChange(steps[released.index]);
  };

  return (
    <div
      className={`relative flex min-h-9 min-w-0 flex-col self-stretch ${disabled ? "opacity-50 pointer-events-none" : ""} ${className}`}
      style={{ "--thumb": `${THUMB_REM}rem` } as CSSProperties}
    >
      {/* Invisible and on top, from the thumb's top edge down to the dots: it takes every
          pointer and key while the layers below draw. The name above stays outside it.
          The native thumb keeps the drawn one's size, so wherever a browser still drags it
          on its own, it moves over the same range as the drawing. */}
      <input
        type="range"
        min={0}
        max={last}
        step={1}
        value={current}
        disabled={disabled}
        aria-valuetext={text}
        className="peer absolute inset-x-0 bottom-0 top-[calc(50%+2px-var(--thumb)/2)] z-10 w-full cursor-pointer appearance-none opacity-0 [&::-webkit-slider-thumb]:size-(--thumb) [&::-webkit-slider-thumb]:appearance-none"
        onPointerDown={(event) => {
          // Only the primary button drags; a menu opened by another one may swallow the release.
          if (event.button !== 0) return;
          const box = event.currentTarget.getBoundingClientRect();
          const size = thumb.current?.offsetWidth ?? 0;
          const centre = box.left + size / 2 + (box.width - size) * (last > 0 ? current / last : 0);
          // Without layout boxes, as in tests, there is no telling where the press landed.
          const onThumb = box.width === 0 || Math.abs(event.clientX - centre) <= size / 2;
          // Browsers answer a press only on a strip of their own around the track
          // (Chromium leaves out the dots below it), so the stop is taken from the
          // pointer here instead, and the pointer is kept until it is released.
          event.currentTarget.setPointerCapture(event.pointerId);
          setPress({
            grab: onThumb ? event.clientX - centre : 0,
            slides: !onThumb,
            index: onThumb ? current : stopAt(event.clientX, box, size, last),
          });
        }}
        onPointerMove={(event) => {
          if (!press) return;
          const next = stopAt(
            event.clientX - press.grab,
            event.currentTarget.getBoundingClientRect(),
            thumb.current?.offsetWidth ?? 0,
            last,
          );
          if (next !== press.index) setPress({ ...press, slides: false, index: next });
        }}
        onChange={(event) => {
          // Keys and assistive technology change the value with no pointer down;
          // while one is down, the stop comes from where the pointer is.
          const next = Number(event.target.value);
          if (!press && next !== committed) onChange(steps[next]);
        }}
        onPointerUp={commit}
        onPointerCancel={commit}
        onBlur={commit}
        {...props}
      />
      {/* The name sits centred over the track, its line ending just above the thumb's top edge. */}
      <div className="pointer-events-none absolute inset-x-0 top-0 flex h-3 justify-center text-xs leading-none text-text-dim">
        <span>{text}</span>
      </div>
      {/* The track sits two pixels below the row's middle: what is left above it is the
          name's room. The filled part ends at the thumb: it is laid in from the same
          position and clipped to the track, so the two move as one. */}
      <div className="pointer-events-none absolute inset-x-0 top-[calc(50%+2px)] h-1.5 -translate-y-1/2 rounded-full peer-focus-visible:ring-1 peer-focus-visible:ring-accent-dim">
        <div className="absolute inset-0 overflow-hidden rounded-full bg-fill-track">
          <span
            aria-hidden
            className={`absolute inset-y-0 left-0 w-full -translate-x-full bg-accent ${motion}`}
            style={{ left }}
          />
        </div>
        <span
          aria-hidden
          ref={thumb}
          className={`absolute top-1/2 size-(--thumb) -translate-x-1/2 -translate-y-1/2 rounded-full bg-accent shadow ${motion}`}
          style={{ left }}
        />
      </div>
      <div aria-hidden className="pointer-events-none absolute inset-x-0 top-[calc(50%+11px)] h-1">
        {steps.map((step, index) => (
          <span
            key={step}
            className="absolute top-1/2 size-1 -translate-x-1/2 -translate-y-1/2 rounded-full bg-fill-track"
            style={{ left: stopLeft(index, last) }}
          />
        ))}
      </div>
    </div>
  );
}
