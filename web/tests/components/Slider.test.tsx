import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Slider } from "@/settings/components/Slider";
import { REASONING_EFFORTS } from "@/settings/types/models";

const STEPS = REASONING_EFFORTS.map((value) => ({ value, label: value.toUpperCase() }));

afterEach(cleanup);

function renderSlider(value = "none") {
  const onChange = vi.fn();
  const view = render(<Slider aria-label="推理" steps={STEPS} value={value} onChange={onChange} />);
  return { onChange, slider: screen.getByRole("slider", { name: "推理" }), ...view };
}

describe("Slider", () => {
  it("shows the stops and names the current one", () => {
    const { slider, container } = renderSlider("low");
    expect(slider).toHaveAttribute("min", "0");
    expect(slider).toHaveAttribute("max", String(REASONING_EFFORTS.length - 1));
    expect(slider).toHaveAttribute("step", "1");
    expect(slider).toHaveValue("2");
    expect(slider).toHaveAttribute("aria-valuetext", "LOW");
    expect(screen.getByText("LOW")).toBeInTheDocument();
    // One tick per stop.
    expect(container.querySelectorAll("[aria-hidden] span")).toHaveLength(REASONING_EFFORTS.length);
  });

  it("rests on the first stop for a value it does not know", () => {
    expect(renderSlider("ultra").slider).toHaveValue("0");
  });

  it("commits a keyboard change immediately", () => {
    const { onChange, slider } = renderSlider();
    fireEvent.change(slider, { target: { value: "3" } });
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("medium");
  });

  it("only previews while dragging and commits on release", () => {
    const { onChange, slider } = renderSlider();
    fireEvent.pointerDown(slider);
    fireEvent.change(slider, { target: { value: "4" } });
    fireEvent.change(slider, { target: { value: "5" } });
    expect(onChange).not.toHaveBeenCalled();
    expect(slider).toHaveAttribute("aria-valuetext", "XHIGH");

    fireEvent.pointerUp(slider);
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("xhigh");
  });

  it("does not save a release on the stop it started from", () => {
    const { onChange, slider } = renderSlider("low");
    fireEvent.pointerDown(slider);
    fireEvent.change(slider, { target: { value: "4" } });
    fireEvent.change(slider, { target: { value: "2" } });
    fireEvent.pointerUp(slider);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("commits a pending drag when the thumb loses focus", () => {
    const { onChange, slider } = renderSlider();
    fireEvent.pointerDown(slider);
    fireEvent.change(slider, { target: { value: "1" } });
    fireEvent.blur(slider);
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("minimal");
    // A later blur or release has nothing left to commit.
    fireEvent.blur(slider);
    fireEvent.pointerUp(slider);
    expect(onChange).toHaveBeenCalledOnce();
  });

  it("keeps following the value it is given between edits", () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <Slider aria-label="推理" steps={STEPS} value="none" onChange={onChange} />,
    );
    expect(screen.getByRole("slider")).toHaveValue("0");

    rerender(<Slider aria-label="推理" steps={STEPS} value="low" onChange={onChange} />);

    expect(screen.getByRole("slider")).toHaveValue("2");
    expect(screen.getByText("LOW")).toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });
});
