import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  getStats: vi.fn(),
  getHistoryPage: vi.fn(),
  getMicrophoneStatus: vi.fn(),
  getAccessibilityStatus: vi.fn(),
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

import { HomePage } from "@/settings/pages/HomePage";

const config = {
  audio: { provider: "local-test" },
  llm: { provider: "bytedance", bytedance: { models: [{ id: "llm-test" }] } },
};

function mockSettings(parsedConfig = config, platform = "windows") {
  mocks.useSettings.mockReturnValue({ settings: { parsedConfig, runtime: { platform } } });
}

function renderHome() {
  const props = { onOpenTarget: vi.fn(), onOpenGuide: vi.fn() };
  return { ...render(<HomePage {...props} />), ...props };
}

beforeEach(() => {
  localStorage.clear();
  mockSettings();
  mocks.getStats.mockResolvedValue({ totalCharacters: 120, totalSessions: 2, dailyCounts: {} });
  mocks.getHistoryPage.mockResolvedValue({ items: [], hasMore: false });
  mocks.getMicrophoneStatus.mockResolvedValue({ status: "granted" });
  mocks.getAccessibilityStatus.mockResolvedValue({ status: "granted" });
  mocks.getDownloadedModels.mockResolvedValue(["local-test"]);
  mocks.getModelRegistry.mockResolvedValue({
    providers: [{ id: "local_asr" }, { id: "bytedance" }],
    models: [{ id: "local-test", provider: "local_asr", category: "asr", type: "offline" }],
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

  it("keeps missing permissions discoverable after moving them out of navigation", async () => {
    mocks.getMicrophoneStatus.mockResolvedValue({ status: "denied" });
    const { onOpenTarget } = renderHome();
    fireEvent.click(await screen.findByRole("button", { name: "设置麦克风权限" }));
    expect(onOpenTarget).toHaveBeenCalledWith("microphone");
    expect(mocks.getAccessibilityStatus).not.toHaveBeenCalled();

    mocks.getMicrophoneStatus.mockResolvedValue({ status: "granted" });
    fireEvent.focus(window);
    await waitFor(() => expect(screen.queryByRole("complementary")).not.toBeInTheDocument());
  });

  it("lists actual missing items and opens the checklist when several are missing", async () => {
    mockSettings({ ...config, audio: { provider: "" } }, "macos");
    mocks.getMicrophoneStatus.mockResolvedValue({ status: "prompt" });
    mocks.getAccessibilityStatus.mockResolvedValue({ status: "denied" });
    const { onOpenGuide, onOpenTarget } = renderHome();
    const card = await screen.findByRole("complementary", { name: "完成语音输入配置" });
    expect(card).toHaveTextContent("麦克风权限待开启");
    expect(card).toHaveTextContent("辅助功能权限待开启");
    expect(card).toHaveTextContent("待配置语音识别模型");
    fireEvent.click(within(card).getByRole("button", { name: "配置引导" }));
    expect(onOpenGuide).toHaveBeenCalledOnce();
    expect(onOpenTarget).not.toHaveBeenCalled();
  });

  it("treats a selected local model without its files as missing", async () => {
    mocks.getDownloadedModels.mockResolvedValue([]);
    const { onOpenTarget } = renderHome();
    fireEvent.click(await screen.findByRole("button", { name: "配置语音识别模型" }));
    expect(onOpenTarget).toHaveBeenCalledWith("models-default-asr");
  });

  it("makes the optional language-model tip dismissible across visits", async () => {
    mockSettings({ ...config, llm: { ...config.llm, provider: "" } });
    const { unmount, onOpenTarget } = renderHome();
    fireEvent.click(await screen.findByRole("button", { name: "选择大语言模型" }));
    expect(onOpenTarget).toHaveBeenCalledWith("models-default-llm");
    fireEvent.click(screen.getByRole("button", { name: "不再显示" }));
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    unmount();
    renderHome();
    await screen.findByText("120", { exact: true });
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
  });

  it("does not mistake an unsuccessful download check for missing model files", async () => {
    mocks.getDownloadedModels.mockRejectedValue(new Error("IPC failed"));
    renderHome();
    await screen.findByText("120", { exact: true });
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
  });
});
