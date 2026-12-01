import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SegmentedControl } from "@/settings/components/SegmentedControl";

afterEach(cleanup);

function renderControl(disabled: boolean) {
  const onChange = vi.fn();
  render(
    <SegmentedControl
      label="文本版本"
      value="original"
      onChange={onChange}
      options={[
        { value: "original", label: "原文" },
        { value: "polished", label: "润色后", disabled, disabledReason: "暂无润色结果" },
      ]}
    />,
  );
  return { onChange, polished: screen.getByRole("button", { name: "润色后" }) };
}

describe("SegmentedControl", () => {
  it("keeps a disabled option hoverable with its explanation, but inactive", () => {
    const { onChange, polished } = renderControl(true);
    expect(polished).toHaveAttribute("aria-disabled", "true");
    expect(polished).toHaveAttribute("title", "暂无润色结果");
    expect(polished).not.toBeDisabled();
    fireEvent.click(polished);
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "原文" })).toHaveAttribute("aria-pressed", "true");
  });

  it("switches to an enabled option", () => {
    const { onChange, polished } = renderControl(false);
    expect(polished).not.toHaveAttribute("aria-disabled");
    fireEvent.click(polished);
    expect(onChange).toHaveBeenCalledWith("polished");
  });
});
