import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  getStats: vi.fn(),
  getHistoryPage: vi.fn(),
  getMicrophoneStatus: vi.fn(),
  getAccessibilityStatus: vi.fn(),
  reinitHotkey: vi.fn(),
  getModelRegistry: vi.fn(),
  getDownloadedModels: vi.fn(),
  useSettings: vi.fn(),
}));
vi.mock("@/settings/bridge", () => ({
  ...mocks,
  onPreviewEnded: () => () => {},
}));
vi.mock("@/settings/SettingsProvider", () => ({
  useSettings: mocks.useSettings,
}));

import { PermissionsProvider } from "@/settings/PermissionsProvider";
import { HomePage } from "@/settings/pages/HomePage";

const config = {
  providers: {
    local_asr: { asr: { models: [{ id: "local-test" }] } },
    bytedance: { llm: { models: [{ id: "llm-test" }] } },
  },
  active: {
    asr: { provider: "local_asr", model_id: "local-test" },
    llm: { provider: "bytedance", model_id: "llm-test" },
  },
};

function mockSettings(parsedConfig: Record<string, unknown> = config, platform = "windows") {
  mocks.useSettings.mockReturnValue({ settings: { parsedConfig, runtime: { platform } } });
}

function renderHome() {
  const props = { onOpenTarget: vi.fn() };
  return { ...render(<HomePage {...props} />, { wrapper: PermissionsProvider }), ...props };
}

beforeEach(() => {
  mockSettings();
  mocks.getStats.mockResolvedValue({ totalCharacters: 120, totalSessions: 2, dailyCounts: {} });
  mocks.getHistoryPage.mockResolvedValue({ items: [], hasMore: false });
  mocks.getMicrophoneStatus.mockResolvedValue({ status: "granted" });
  mocks.getAccessibilityStatus.mockResolvedValue({ status: "granted" });
  mocks.reinitHotkey.mockResolvedValue({ active: true });
  mocks.getDownloadedModels.mockResolvedValue(["local-test"]);
  mocks.getModelRegistry.mockResolvedValue({
    providers: [{ id: "local_asr" }, { id: "bytedance" }],
    models: [
      {
        id: "local-test",
        name: "Test model",
        provider: "local_asr",
        category: "asr",
        type: "offline",
      },
    ],
  });
});
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

describe("home loading and recovery", () => {
  it("does not show zero totals or empty history while requests are pending", async () => {
    let finishStats: (value: unknown) => void = () => {};
    let finishHistory: (value: unknown) => void = () => {};
    mocks.getStats.mockImplementation(
      () =>
        new Promise((resolve) => {
          finishStats = resolve;
        }),
    );
    mocks.getHistoryPage.mockImplementation(
      () =>
        new Promise((resolve) => {
          finishHistory = resolve;
        }),
    );
    renderHome();
    expect(screen.queryByText("0", { exact: true })).not.toBeInTheDocument();
    expect(screen.queryByText("暂无输入记录")).not.toBeInTheDocument();
    await act(async () => finishStats({ totalCharacters: 120, totalSessions: 2, dailyCounts: {} }));
    expect(screen.getByText("120", { exact: true })).toBeInTheDocument();
    expect(screen.queryByText("暂无输入记录")).not.toBeInTheDocument();
    await act(async () => finishHistory({ items: [], hasMore: false }));
    expect(screen.getByText("暂无输入记录")).toBeInTheDocument();
  });

  it("lets users retry failed statistics without hiding history", async () => {
    mocks.getStats.mockRejectedValueOnce(new Error("read failed"));
    renderHome();
    const alert = await screen.findByRole("alert");
    expect(await screen.findByText("暂无输入记录")).toBeInTheDocument();
    fireEvent.click(within(alert).getByRole("button", { name: "重试" }));
    expect(await screen.findByText("120", { exact: true })).toBeInTheDocument();
    expect(mocks.getStats).toHaveBeenCalledTimes(2);
  });

  it("updates Windows progress after returning from system settings", async () => {
    mocks.getMicrophoneStatus.mockResolvedValue({ status: "denied" });
    const { onOpenTarget } = renderHome();
    const trigger = await screen.findByRole("button", { name: "配置检查，已完成 2 项，共 3 项" });
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole("button", { name: /麦克风权限.*未完成/ }));
    expect(onOpenTarget).toHaveBeenCalledWith("microphone");
    expect(mocks.getAccessibilityStatus).not.toHaveBeenCalled();

    mocks.getMicrophoneStatus.mockResolvedValue({ status: "granted" });
    fireEvent.focus(window);
    await waitFor(() => expect(trigger).not.toBeInTheDocument());
  });

  it("lists all pending checks and independently routes macOS permission and model rows", async () => {
    mockSettings({ providers: {}, active: { asr: null, llm: null } }, "macos");
    mocks.getMicrophoneStatus.mockResolvedValue({ status: "prompt" });
    mocks.getAccessibilityStatus.mockResolvedValue({ status: "denied" });
    const { onOpenTarget } = renderHome();
    const trigger = await screen.findByRole("button", { name: "配置检查，已完成 0 项，共 4 项" });
    expect(trigger.parentElement?.parentElement).toContainElement(
      screen.getByRole("heading", { level: 1 }),
    );
    const rows = [
      [/麦克风权限/, "microphone"],
      [/辅助功能权限/, "accessibility"],
      [/语音识别模型/, "models-default-asr"],
      [/大语言模型/, "models-default-llm"],
    ] as const;
    for (const [label, target] of rows) {
      fireEvent.click(trigger);
      const panel = screen.getByRole("region", { name: "配置检查" });
      expect(within(panel).getAllByRole("button")).toHaveLength(4);
      fireEvent.click(within(panel).getByRole("button", { name: label }));
      expect(onOpenTarget).toHaveBeenLastCalledWith(target);
      expect(trigger).toHaveAttribute("aria-expanded", "false");
    }
  });

  it("routes a selected local model without files to its download", async () => {
    mocks.getDownloadedModels.mockResolvedValue([]);
    const { onOpenTarget } = renderHome();
    fireEvent.click(await screen.findByRole("button", { name: "配置检查，已完成 2 项，共 3 项" }));
    fireEvent.click(screen.getByRole("button", { name: /语音识别模型.*Test model.*去下载/ }));
    expect(onOpenTarget).toHaveBeenCalledWith({ providerId: "local_asr", modelId: "local-test" });
  });

  it("lists completed items alongside the optional language model", async () => {
    mockSettings({ ...config, active: { ...config.active, llm: null } }, "macos");
    const { onOpenTarget } = renderHome();
    const trigger = await screen.findByRole("button", { name: "配置检查，已完成 3 项，共 4 项" });
    fireEvent.click(trigger);
    const panel = screen.getByRole("region", { name: "配置检查" });
    expect(within(panel).queryByRole("heading")).not.toBeInTheDocument();
    expect(
      within(panel)
        .getAllByRole("listitem")
        .map((row) => row.textContent),
    ).toEqual([
      "麦克风权限 已完成",
      "辅助功能权限 已完成",
      "语音识别模型 已完成",
      "大语言模型可选 未完成去配置",
    ]);
    expect(within(panel).getAllByRole("button")).toHaveLength(1);
    fireEvent.keyDown(within(panel).getByRole("button"), { key: "Escape" });
    expect(panel).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    fireEvent.click(trigger);
    fireEvent.pointerDown(screen.getByRole("heading", { level: 1 }));
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole("button", { name: /大语言模型.*未完成/ }));
    expect(onOpenTarget).toHaveBeenCalledWith("models-default-llm");
  });

  it("does not mistake an unsuccessful download check for missing model files or count it as complete", async () => {
    mocks.getDownloadedModels.mockRejectedValue(new Error("IPC failed"));
    mocks.getMicrophoneStatus.mockResolvedValue({ status: "denied" });
    renderHome();
    fireEvent.click(await screen.findByRole("button", { name: "配置检查" }));
    expect(screen.queryByRole("button", { name: /语音识别模型/ })).not.toBeInTheDocument();
    const panel = screen.getByRole("region", { name: "配置检查" });
    expect(within(panel).getByText("语音识别模型")).toHaveTextContent(/^语音识别模型$/);
  });
});
