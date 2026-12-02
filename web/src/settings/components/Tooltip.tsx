import {
  type HTMLAttributes,
  type ReactNode,
  type SyntheticEvent,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";

export function TooltipPanel({
  anchor,
  className,
  children,
  ...props
}: Pick<HTMLAttributes<HTMLDivElement>, "id" | "onMouseEnter" | "onMouseLeave"> & {
  anchor: HTMLElement;
  className: string;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    if (!ref.current) return;
    const trigger = anchor.getBoundingClientRect();
    const tooltip = ref.current.getBoundingClientRect();
    const margin = 8;
    const below = trigger.bottom + margin;
    const top =
      below + tooltip.height <= window.innerHeight - margin
        ? below
        : trigger.top - tooltip.height - margin;
    setPosition({
      left: Math.max(margin, Math.min(trigger.left, window.innerWidth - tooltip.width - margin)),
      top: Math.max(margin, top),
    });
  }, [anchor]);

  return createPortal(
    <div
      {...props}
      ref={ref}
      role="tooltip"
      className={`fixed z-50 rounded-lg border border-border bg-surface-card px-3 py-2 text-xs text-text shadow-lg ${className}`}
      style={position ?? { visibility: "hidden" }}
    >
      {children}
    </div>,
    document.body,
  );
}

export function Tooltip({
  content,
  label,
  children,
  className = "inline-flex size-6 shrink-0 items-center justify-center rounded-md text-text-muted hover:text-text hover:bg-fill-hover",
}: {
  content: ReactNode;
  label: string;
  children: ReactNode;
  className?: string;
}) {
  const id = useId();
  const closeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [anchor, setAnchor] = useState<HTMLButtonElement | null>(null);

  const cancelClose = () => clearTimeout(closeTimer.current);
  const show = (event: SyntheticEvent<HTMLButtonElement>) => {
    cancelClose();
    setAnchor(event.currentTarget);
  };
  const hide = () => {
    cancelClose();
    setAnchor(null);
  };
  const scheduleClose = () => {
    cancelClose();
    closeTimer.current = setTimeout(() => {
      if (document.activeElement !== anchor) hide();
    }, 150);
  };

  useEffect(() => () => clearTimeout(closeTimer.current), []);

  useEffect(() => {
    if (!anchor) return;
    const dismiss = () => {
      clearTimeout(closeTimer.current);
      setAnchor(null);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") dismiss();
    };
    document.addEventListener("keydown", onKeyDown);
    window.addEventListener("resize", dismiss);
    window.addEventListener("scroll", dismiss, true);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("scroll", dismiss, true);
    };
  }, [anchor]);

  return (
    <>
      <button
        type="button"
        aria-label={label}
        aria-describedby={anchor ? id : undefined}
        className={`${className} focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent-dim`}
        onMouseEnter={show}
        onMouseLeave={scheduleClose}
        onFocus={show}
        onBlur={hide}
      >
        {children}
      </button>
      {anchor && (
        <TooltipPanel
          anchor={anchor}
          id={id}
          onMouseEnter={cancelClose}
          onMouseLeave={scheduleClose}
          className="w-max max-w-[min(320px,calc(100vw-16px))] max-h-[calc(100vh-32px)] overflow-y-auto whitespace-pre-line break-words leading-relaxed"
        >
          {content}
        </TooltipPanel>
      )}
    </>
  );
}
