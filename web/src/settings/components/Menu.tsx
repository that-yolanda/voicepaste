import { Check } from "lucide-react";
import { Fragment, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

export interface MenuItem {
  key: string;
  label: ReactNode;
  icon?: ReactNode;
  danger?: boolean;
  disabled?: boolean;
  /** Marks one of a set, such as the template in use: drawn as a radio with a check. */
  selected?: boolean;
  /** Keeps the menu open after selection, for toggles such as play / pause. */
  keepOpen?: boolean;
  onSelect: () => void;
}

interface MenuProps {
  /** Element the menu hangs off. Its viewport rect positions the menu, and it gets the
   * focus back when the menu is dismissed from the keyboard. */
  anchor: HTMLElement;
  label: string;
  /** Groups of items, each drawn below a divider. */
  sections: MenuItem[][];
  onClose: () => void;
}

const GAP = 4;
const MARGIN = 8;

const ITEM_BASE =
  "flex w-full items-center gap-2 rounded-md border-0 bg-transparent px-2 py-1.5 text-left text-sm focus-visible:outline focus-visible:outline-accent";

function itemClasses({ danger, selected, disabled }: MenuItem): string {
  let tone = "text-text-dim";
  if (danger) tone = "text-error";
  else if (selected) tone = "font-medium text-text";
  if (disabled) return `${ITEM_BASE} ${tone} cursor-not-allowed opacity-50`;
  const hover = danger
    ? "hover:bg-error/15 hover:text-error"
    : "hover:bg-fill-hover hover:text-text";
  return `${ITEM_BASE} ${tone} ${hover} cursor-pointer`;
}

function inside(menu: Element | null, anchor: HTMLElement, node: EventTarget | null): boolean {
  return node instanceof Node && ((menu?.contains(node) ?? false) || anchor.contains(node));
}

/**
 * Popover menu anchored to a button, for actions that would clutter their row if
 * each had a button of its own. Portaled to `document.body` and fixed-positioned
 * against the anchor so scroll containers never clip it. Hangs below the anchor,
 * aligned to its right edge, and flips above when there is no room below. Closes on
 * an outside press, Escape, focus leaving, resize, and any scroll outside the menu —
 * a scrolled anchor would leave the menu detached.
 */
export function Menu({ anchor, label, sections, onClose }: MenuProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);

  // Runs after every render rather than watching the size with a ResizeObserver: the
  // menu only changes height when its items change, and returning the previous
  // position when nothing moved keeps a steady layout from re-rendering.
  useLayoutEffect(() => {
    const menu = ref.current;
    if (!menu) return;
    const rect = anchor.getBoundingClientRect();
    const below = rect.bottom + GAP;
    const top =
      below + menu.offsetHeight > window.innerHeight - MARGIN
        ? rect.top - GAP - menu.offsetHeight
        : below;
    const next = {
      top: Math.max(MARGIN, Math.min(top, window.innerHeight - MARGIN - menu.offsetHeight)),
      left: Math.max(
        MARGIN,
        Math.min(rect.right - menu.offsetWidth, window.innerWidth - menu.offsetWidth - MARGIN),
      ),
    };
    setPos((current) => (current?.top === next.top && current.left === next.left ? current : next));
  });

  useEffect(() => {
    const outside = (node: EventTarget | null) => !inside(ref.current, anchor, node);
    const onPointer = (event: MouseEvent) => {
      if (outside(event.target)) onClose();
    };
    // Scrolling the menu's own list is fine; anything else detaches it from the anchor.
    const onScroll = (event: Event) => {
      if (outside(event.target)) onClose();
    };
    document.addEventListener("mousedown", onPointer);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onClose);
    // Portaled to the end of <body>, the menu sits outside the tab order of the page
    // that opened it, so keyboard users need the focus moved into it.
    ref.current?.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
    return () => {
      document.removeEventListener("mousedown", onPointer);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onClose);
    };
  }, [anchor, onClose]);

  // Closing from the keyboard hands the focus back, so the user is not left on
  // <body> far from where they started.
  const closeRestoringFocus = () => {
    if (anchor.isConnected) anchor.focus({ preventScroll: true });
    onClose();
  };

  return createPortal(
    <div
      ref={ref}
      role="menu"
      aria-label={label}
      // Keeps the focus inside while the pointer moves over non-focusable padding;
      // a click on a separator must not read as the focus leaving.
      onMouseDown={(event) => event.preventDefault()}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        closeRestoringFocus();
      }}
      onBlur={(event) => {
        if (!inside(ref.current, anchor, event.relatedTarget)) onClose();
      }}
      className="fixed z-50 max-h-[calc(100vh-16px)] min-w-40 max-w-64 overflow-y-auto rounded-lg border border-border bg-surface-solid p-1 shadow-lg"
      style={pos ? { top: pos.top, left: pos.left } : { visibility: "hidden" }}
    >
      {sections.map((items, index) => {
        // Built from the item keys so it stays stable across re-renders, unlike the position.
        const section = items.map((item) => item.key).join("/");
        return (
          <Fragment key={section}>
            {index > 0 && <hr className="my-1 h-px border-0 bg-border-subtle" />}
            {items.map((item) => {
              const radio = item.selected !== undefined;
              return (
                <button
                  key={item.key}
                  type="button"
                  {...(radio
                    ? { role: "menuitemradio", "aria-checked": item.selected }
                    : { role: "menuitem" })}
                  disabled={item.disabled}
                  title={typeof item.label === "string" ? item.label : undefined}
                  className={itemClasses(item)}
                  onClick={() => {
                    item.onSelect();
                    if (!item.keepOpen) closeRestoringFocus();
                  }}
                >
                  {item.icon && <span className="shrink-0">{item.icon}</span>}
                  <span className="min-w-0 flex-1 truncate">{item.label}</span>
                  {item.selected && (
                    <Check size={14} className="ml-auto shrink-0" aria-hidden="true" />
                  )}
                </button>
              );
            })}
          </Fragment>
        );
      })}
    </div>,
    document.body,
  );
}
