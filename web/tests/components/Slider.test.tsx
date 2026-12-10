import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Slider } from "@/settings/components/Slider";
import { REASONING_EFFORTS } from "@/settings/types/models";

/** `transition-[left]`: the thumb slides to a new stop instead of jumping. */
const SLIDES = "transition-[left]";

afterEach(cleanup);

function renderSlider(value = "none", label?: string) {
  const onChange = vi.fn();
  const view = render(
    <Slider
      aria-label="推理"
      steps={REASONING_EFFORTS}
      value={value}
      label={label}
      onChange={onChange}
    />,
  );
  return { onChange, slider: screen.getByRole("slider", { name: "推理" }), ...view };
}

/** The drawn layers: the filled part of the track, the thumb and the dot of every stop. */
function layers(container: HTMLElement) {
  const positioned = [...container.querySelectorAll<HTMLElement>("[style*='left']")];
  return { fill: positioned[0], thumb: positioned[1], dots: positioned.slice(2) };
}

const comesAfter = (earlier: Element, later: Element) =>
  Boolean(earlier.compareDocumentPosition(later) & Node.DOCUMENT_POSITION_FOLLOWING);

/** Lay the slider out as a browser would: a 200px track from x=100 with a 14px thumb. */
function layOut(slider: HTMLElement, container: HTMLElement) {
  vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 100, width: 200 } as DOMRect);
  Object.defineProperty(layers(container).thumb, "offsetWidth", { value: 14 });
}
/** Page x of the centre of stop `index` on that track. */
const stopX = (index: number) => 107 + ((200 - 14) * index) / (REASONING_EFFORTS.length - 1);
const captured = () => vi.mocked(HTMLElement.prototype.setPointerCapture).mock.calls.length;

describe("Slider", () => {
  it("shows the stops and names the current one with its value", () => {
    const { slider, container } = renderSlider("low");
    expect(slider).toHaveAttribute("min", "0");
    expect(slider).toHaveAttribute("max", String(REASONING_EFFORTS.length - 1));
    expect(slider).toHaveAttribute("step", "1");
    expect(slider).toHaveValue("2");
    expect(slider).toHaveAttribute("aria-valuetext", "low");
    expect(screen.getByText("low")).toBeInTheDocument();
    // One dot per stop.
    expect(layers(container).dots).toHaveLength(REASONING_EFFORTS.length);
  });

  it("puts the name above the track and the dots below it", () => {
    const { container } = renderSlider("low");
    const { thumb, dots } = layers(container);
    const name = screen.getByText("low");
    expect(comesAfter(name, thumb)).toBe(true);
    expect(comesAfter(thumb, dots[0])).toBe(true);
  });

  it("rests on the first stop for a value it does not know", () => {
    expect(renderSlider("ultra").slider).toHaveValue("0");
  });

  it("names the position with the label it is given", () => {
    const { slider } = renderSlider("none", "模型默认");
    expect(screen.getByText("模型默认")).toBeInTheDocument();
    expect(slider).toHaveAttribute("aria-valuetext", "模型默认");
  });

  it("keeps the thumb, the filled part of the track and the dot of the current stop on one line", () => {
    const onChange = vi.fn();
    const { container, rerender } = render(
      <Slider aria-label="推理" steps={REASONING_EFFORTS} value="none" onChange={onChange} />,
    );
    REASONING_EFFORTS.forEach((value, index) => {
      rerender(
        <Slider aria-label="推理" steps={REASONING_EFFORTS} value={value} onChange={onChange} />,
      );
      const { fill, thumb, dots } = layers(container);
      expect(thumb.style.left).toMatch(/^calc\(/);
      expect(thumb.style.left).toBe(dots[index].style.left);
      expect(fill.style.left).toBe(thumb.style.left);
    });
  });

  it("commits a keyboard change immediately", () => {
    const { onChange, slider } = renderSlider();
    fireEvent.change(slider, { target: { value: "3" } });
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("medium");
    // Keys need no pointer.
    expect(captured()).toBe(0);
  });

  it("follows a drag by the thumb without sliding and commits on release", () => {
    const { onChange, slider, container } = renderSlider("none");
    layOut(slider, container);
    fireEvent.pointerDown(slider, { clientX: stopX(0) });
    expect(slider).toHaveValue("0");
    expect(layers(container).thumb).not.toHaveClass(SLIDES);

    fireEvent.pointerMove(slider, { clientX: stopX(2) });
    expect(slider).toHaveValue("2");
    expect(slider).toHaveAttribute("aria-valuetext", "low");
    fireEvent.pointerMove(slider, { clientX: stopX(3) });
    expect(slider).toHaveValue("3");
    expect(onChange).not.toHaveBeenCalled();

    fireEvent.pointerUp(slider);
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("medium");
    // The pointer was kept for the whole press.
    expect(captured()).toBe(1);
  });

  it("keeps the offset the thumb was grabbed at", () => {
    const { onChange, slider, container } = renderSlider("none");
    layOut(slider, container);
    // Grabbed 6px right of its centre. A 10px move keeps it on its stop, whereas
    // centring the thumb under the pointer would already be past the halfway point.
    fireEvent.pointerDown(slider, { clientX: stopX(0) + 6 });
    fireEvent.pointerMove(slider, { clientX: stopX(0) + 6 + 10 });
    expect(slider).toHaveValue("0");
    // Moving on by a stop's width takes it to the next stop.
    fireEvent.pointerMove(slider, { clientX: stopX(0) + 6 + 31 });
    expect(slider).toHaveValue("1");
    fireEvent.pointerUp(slider);
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("minimal");
  });

  it("slides to the stop a press off the thumb lands on, then keeps up with the pointer", () => {
    const { onChange, slider, container } = renderSlider("none");
    layOut(slider, container);
    // x=200 is the fourth stop: on the track or on its dot, not on the thumb.
    fireEvent.pointerDown(slider, { clientX: stopX(3) });
    expect(slider).toHaveValue("3");
    // The thumb and the filled part of the track make the move together.
    expect(layers(container).thumb).toHaveClass(SLIDES);
    expect(layers(container).fill).toHaveClass(SLIDES);
    expect(onChange).not.toHaveBeenCalled();

    // Still pressed and moving: both follow the pointer instead of sliding.
    fireEvent.pointerMove(slider, { clientX: stopX(5) });
    expect(slider).toHaveValue("5");
    expect(layers(container).thumb).not.toHaveClass(SLIDES);
    expect(layers(container).fill).not.toHaveClass(SLIDES);

    fireEvent.pointerUp(slider);
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("xhigh");
  });

  it("ignores a press of another mouse button", () => {
    const { onChange, slider, container } = renderSlider("none");
    layOut(slider, container);
    // x=200 is the fourth stop: off the thumb, so a primary press would slide there.
    fireEvent.pointerDown(slider, { clientX: stopX(3), button: 2 });
    expect(slider).toHaveValue("0");
    expect(captured()).toBe(0);
    fireEvent.pointerUp(slider, { button: 2 });
    expect(onChange).not.toHaveBeenCalled();
  });

  it("takes the stop from the pointer, not from the browser's own tracking, while pressed", () => {
    const { onChange, slider, container } = renderSlider("none");
    layOut(slider, container);
    fireEvent.pointerDown(slider, { clientX: stopX(0) });
    // The browser moves its own thumb, or a key is pressed, while the pointer has not left "none".
    fireEvent.change(slider, { target: { value: "4" } });
    fireEvent.pointerUp(slider);
    expect(onChange).not.toHaveBeenCalled();
    expect(slider).toHaveValue("0");
  });

  it("does not save a release on the stop it started from", () => {
    const { onChange, slider, container } = renderSlider("low");
    layOut(slider, container);
    fireEvent.pointerDown(slider, { clientX: stopX(2) });
    fireEvent.pointerMove(slider, { clientX: stopX(4) });
    fireEvent.pointerMove(slider, { clientX: stopX(2) });
    fireEvent.pointerUp(slider);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("commits a pending drag when the thumb loses focus", () => {
    const { onChange, slider, container } = renderSlider();
    layOut(slider, container);
    fireEvent.pointerDown(slider, { clientX: stopX(0) });
    fireEvent.pointerMove(slider, { clientX: stopX(1) });
    fireEvent.blur(slider);
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("minimal");
    // A later blur or release has nothing left to commit.
    fireEvent.blur(slider);
    fireEvent.pointerUp(slider);
    expect(onChange).toHaveBeenCalledOnce();
  });

  it("slides again once the press is over", () => {
    const { onChange, slider, container } = renderSlider("none");
    layOut(slider, container);
    fireEvent.pointerDown(slider, { clientX: stopX(0) });
    fireEvent.pointerMove(slider, { clientX: stopX(3) });
    fireEvent.pointerUp(slider);

    fireEvent.change(slider, { target: { value: "4" } });
    expect(layers(container).thumb).toHaveClass(SLIDES);
    expect(layers(container).fill).toHaveClass(SLIDES);
    expect(onChange).toHaveBeenLastCalledWith("high");
  });

  it("keeps following the value it is given between edits", () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <Slider aria-label="推理" steps={REASONING_EFFORTS} value="none" onChange={onChange} />,
    );
    expect(screen.getByRole("slider")).toHaveValue("0");

    rerender(
      <Slider aria-label="推理" steps={REASONING_EFFORTS} value="low" onChange={onChange} />,
    );

    expect(screen.getByRole("slider")).toHaveValue("2");
    expect(screen.getByText("low")).toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });
});
