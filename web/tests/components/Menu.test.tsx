import "@testing-library/jest-dom/vitest";
import { act, cleanup, createEvent, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Menu, type MenuItem } from "@/settings/components/Menu";

const item = (key: string, extra: Partial<MenuItem> = {}): MenuItem => ({
  key,
  label: key,
  onSelect: vi.fn(),
  ...extra,
});

const TEMPLATES: MenuItem[] = [
  item("通用润色", { selected: true }),
  item("简洁表达", { selected: false }),
];

function renderMenu(sections: MenuItem[][] = [[item("播放录音")], TEMPLATES]) {
  const anchor = document.createElement("button");
  anchor.dataset.anchor = "";
  document.body.append(anchor);
  const onClose = vi.fn();
  const menu = (next: MenuItem[][]) => (
    <Menu anchor={anchor} label="更多操作" sections={next} onClose={onClose} />
  );
  const view = render(menu(sections));
  return { anchor, onClose, rerender: (next: MenuItem[][]) => view.rerender(menu(next)) };
}

/** Anchor 30px wide at `top`, 20px tall; the menu is 160px wide and 32px per item. */
function mockGeometry(top: number) {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (
    this: HTMLElement,
  ) {
    return { left: 800, right: 830, top, bottom: top + 20 } as DOMRect;
  });
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(160);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.querySelectorAll('[role^="menuitem"]').length * 32;
  });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  document.querySelectorAll("[data-anchor]").forEach((node) => {
    node.remove();
  });
});

describe("Menu", () => {
  it("hangs below its anchor, aligned to its right edge", () => {
    mockGeometry(100);
    renderMenu();
    expect(screen.getByRole("menu")).toHaveStyle({ top: "124px", left: "670px" });
  });

  it("flips above the anchor once growing leaves no room below", () => {
    mockGeometry(680);
    const { rerender } = renderMenu([[item("删除记录")]]);
    expect(screen.getByRole("menu")).toHaveStyle({ top: "704px" });
    act(() => rerender([[item("播放录音"), item("重新转写"), item("删除记录"), TEMPLATES[0]]]));
    expect(screen.getByRole("menu")).toHaveStyle({ top: "548px" });
  });

  it("separates its groups and marks the selected item of a set", () => {
    renderMenu();
    expect(screen.getAllByRole("separator")).toHaveLength(1);
    expect(screen.getByRole("menuitemradio", { name: "通用润色" })).toBeChecked();
    expect(screen.getByRole("menuitemradio", { name: "简洁表达" })).not.toBeChecked();
  });

  it("moves focus to its first enabled item on open", () => {
    renderMenu([[item("播放录音", { disabled: true })], TEMPLATES]);
    expect(screen.getByRole("menuitemradio", { name: "通用润色" })).toHaveFocus();
  });

  it("runs the chosen item, closes, and hands the focus back to the anchor", () => {
    const play = item("播放录音");
    const { anchor, onClose } = renderMenu([[play], TEMPLATES]);
    fireEvent.click(screen.getByRole("menuitem", { name: "播放录音" }));
    expect(play.onSelect).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(anchor).toHaveFocus();
  });

  it("stays open for an item that toggles, such as play and pause", () => {
    const pause = item("暂停录音", { keepOpen: true });
    const { onClose } = renderMenu([[pause]]);
    fireEvent.click(screen.getByRole("menuitem", { name: "暂停录音" }));
    expect(pause.onSelect).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("does nothing when a disabled item is chosen", () => {
    const note = item("暂无模板", { disabled: true });
    const { onClose } = renderMenu([[note]]);
    const button = screen.getByRole("menuitem", { name: "暂无模板" });
    expect(button).toBeDisabled();
    fireEvent.click(button);
    expect(note.onSelect).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("closes on an outside press, an outside scroll, or a resize", () => {
    const { onClose } = renderMenu();
    const press = createEvent.mouseDown(screen.getByRole("menu"));
    fireEvent(screen.getByRole("menu"), press);
    fireEvent.scroll(screen.getByRole("menuitem", { name: "播放录音" }));
    expect(onClose).not.toHaveBeenCalled();
    // Pressing the menu itself keeps the focus where it is.
    expect(press.defaultPrevented).toBe(true);
    fireEvent.mouseDown(document.body);
    fireEvent.scroll(document.body);
    fireEvent(window, new Event("resize"));
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it("closes on Escape with the focus back on the anchor", () => {
    const { anchor, onClose } = renderMenu();
    fireEvent.keyDown(screen.getByRole("menuitem", { name: "播放录音" }), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(anchor).toHaveFocus();
  });

  it("closes when the focus leaves it, but not when it moves to the anchor", () => {
    const { anchor, onClose } = renderMenu();
    const focused = screen.getByRole("menuitem", { name: "播放录音" });
    fireEvent.focusOut(focused, { relatedTarget: anchor });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.focusOut(focused, { relatedTarget: document.body });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
