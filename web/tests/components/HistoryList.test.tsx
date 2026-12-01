import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HistoryList } from "@/settings/components/history/HistoryList";
import type { HistoryItem } from "@/settings/types/history";

const mocks = vi.hoisted(() => ({
  getHistoryPage: vi.fn(),
  deleteHistory: vi.fn(),
  loadPrompts: vi.fn(),
  playRecordingPreview: vi.fn(),
  stopRecordingPreview: vi.fn(),
  repolishHistoryEntry: vi.fn(),
  regenerateHistoryTranscription: vi.fn(),
  retryHistoryTranscription: vi.fn(),
  onPreviewEnded: vi.fn(),
}));
vi.mock("@/settings/bridge", () => ({ ...mocks }));

const RAW = "下周设计评审还是放周三下午两点吧。";
const POLISHED =
  "下周三下午 2:00 进行设计评审，预计 45 分钟。\n\n我们先体验如何在首页找回最近一次输入。";
const PLAIN = "下周例会前提醒我把发布清单里的文案再核对一遍。";

/** Local timestamp `daysAgo` at the given clock time, so day labels do not depend on the run date. */
function at(daysAgo: number, hour: number, minute: number): string {
  const now = new Date();
  return new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate() - daysAgo,
    hour,
    minute,
  ).toISOString();
}

function entries(): HistoryItem[] {
  return [
    {
      ts: at(0, 11, 38),
      text: POLISHED,
      rawText: RAW,
      promptId: "general",
      audioPath: "/tmp/review.wav",
    },
    { ts: at(0, 11, 25), text: PLAIN },
    {
      ts: at(1, 17, 16),
      text: "",
      status: "failed",
      code: "asr.timeout",
      audioPath: "/tmp/timeout.wav",
    },
    { ts: at(1, 9, 10), text: "", status: "failed", error: "旧错误" },
  ];
}

/** `count` entries numbered from `start` (0 is the newest), a minute apart, all with audio. */
function batch(start: number, count: number): HistoryItem[] {
  return Array.from({ length: count }, (_, index) => {
    const position = start + index;
    return {
      ts: at(0, 9, 59 - position),
      text: `第 ${position + 1} 条`,
      audioPath: `/tmp/entry-${position}.wav`,
    };
  });
}

const prompts = [
  { id: "general", title: "通用润色" },
  { id: "brief", title: "简洁表达" },
];

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

/** The card showing `time`: the time is rendered inside the card's inner wrapper. */
function cardAt(time: string): HTMLElement {
  return screen.getByText(time).closest(".space-y-2") as HTMLElement;
}

function menuItem(name: string): HTMLElement {
  return within(screen.getByRole("menu")).getByRole("menuitem", { name });
}

/** Labels of every menu item, in the order they are drawn. */
function menuLabels(): Array<string | null> {
  return Array.from(screen.getByRole("menu").querySelectorAll('[role^="menuitem"]')).map(
    (item) => item.textContent,
  );
}

async function openMenu(time: string): Promise<HTMLElement> {
  await act(async () => {
    fireEvent.click(within(cardAt(time)).getByRole("button", { name: "更多操作" }));
  });
  return screen.getByRole("menu");
}

/** The copy button of a card, named "已复制" while it shows its check. */
function copyButton(card: HTMLElement): HTMLElement {
  return within(card).getByRole("button", { name: (name) => name === "复制" || name === "已复制" });
}

let previewEnded: (() => void) | undefined;

beforeEach(() => {
  mocks.getHistoryPage.mockResolvedValue({ items: entries(), hasMore: false });
  mocks.loadPrompts.mockResolvedValue(prompts);
  mocks.deleteHistory.mockResolvedValue(undefined);
  mocks.playRecordingPreview.mockResolvedValue(undefined);
  mocks.stopRecordingPreview.mockResolvedValue(undefined);
  mocks.retryHistoryTranscription.mockResolvedValue({ ok: true, text: "重试结果" });
  mocks.regenerateHistoryTranscription.mockResolvedValue({ ok: true, text: "新转写" });
  mocks.repolishHistoryEntry.mockResolvedValue({ ok: true, text: "新润色" });
  previewEnded = undefined;
  mocks.onPreviewEnded.mockImplementation((listener: () => void) => {
    previewEnded = listener;
    return () => {};
  });
  Object.defineProperty(navigator, "clipboard", {
    value: { writeText: vi.fn().mockResolvedValue(undefined) },
    configurable: true,
  });
});

afterEach(() => {
  cleanup();
  vi.resetAllMocks();
  vi.useRealTimers();
  Reflect.deleteProperty(navigator, "clipboard");
});

describe("HistoryList", () => {
  it("groups entries by day, newest first, and shows the whole text with its line breaks", async () => {
    render(<HistoryList />);
    await screen.findByText("今天");
    const follows = (first: Element, second: Element) =>
      Boolean(first.compareDocumentPosition(second) & Node.DOCUMENT_POSITION_FOLLOWING);
    expect(follows(screen.getByText("今天"), screen.getByText("昨天"))).toBe(true);
    expect(follows(screen.getByText("11:38"), screen.getByText("11:25"))).toBe(true);
    expect(follows(screen.getByText("17:16"), screen.getByText("09:10"))).toBe(true);
    expect(cardAt("11:38").textContent).toContain(POLISHED);
  });

  it("has no heading of its own, so the day labels follow the usage stats directly", async () => {
    render(<HistoryList />);
    await screen.findByText("今天");
    expect(screen.queryByRole("heading", { name: "输入记录" })).not.toBeInTheDocument();
    // Screen readers still get a name for the region.
    expect(screen.getByRole("region", { name: "输入记录" })).toBeInTheDocument();
  });

  it("shows the polished text first, then the transcript once switched, and copies whichever is shown", async () => {
    render(<HistoryList />);
    await screen.findByText("今天");
    const writeText = vi.mocked(navigator.clipboard.writeText);
    let card = cardAt("11:38");
    expect(within(card).getByRole("button", { name: "润色后" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    fireEvent.click(copyButton(card));
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(POLISHED));

    fireEvent.click(within(card).getByRole("button", { name: "原文" }));
    card = cardAt("11:38");
    expect(card.textContent).toContain(RAW);
    expect(card.textContent).not.toContain("2:00");
    fireEvent.click(copyButton(card));
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(RAW));
  });

  it("keeps the polished option off, with the reason, on an entry that was never polished", async () => {
    render(<HistoryList />);
    await screen.findByText("今天");
    const card = cardAt("11:25");
    const polished = within(card).getByRole("button", { name: "润色后" });
    expect(polished).toHaveAttribute("aria-disabled", "true");
    expect(polished).toHaveAttribute("title", "暂无润色结果");
    fireEvent.click(polished);
    expect(within(card).getByRole("button", { name: "原文" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  it("names why an entry failed and offers a retry only where the recording survived", async () => {
    render(<HistoryList />);
    await screen.findByText("今天");
    const withAudio = cardAt("17:16");
    expect(withAudio.textContent).toContain("转写失败：ASR 连接超时");
    // The button takes the place of the line that used to point at the menu: nothing is
    // left below the reason, and the button comes right after it.
    expect(withAudio.children).toHaveLength(2);
    const retry = within(withAudio).getByRole("button", { name: "重试" });
    expect(retry).toBeEnabled();
    expect(retry.previousElementSibling).toHaveTextContent("转写失败：ASR 连接超时");
    expect(within(withAudio).queryByRole("button", { name: "原文" })).not.toBeInTheDocument();
    expect(within(withAudio).getByRole("button", { name: "复制" })).toBeDisabled();
    const noAudio = cardAt("09:10");
    expect(noAudio.textContent).toContain("转写失败：旧错误");
    expect(noAudio.textContent).toContain("这条记录没有可用录音。");
    expect(within(noAudio).queryByRole("button", { name: "重试" })).not.toBeInTheDocument();
  });

  it("retries a failed entry from the button beside its reason, with no trip to the menu", async () => {
    const pending = deferred<{ ok: boolean; text: string }>();
    mocks.retryHistoryTranscription.mockReturnValue(pending.promise);
    const all = entries();
    const onUsageChanged = vi.fn();
    render(<HistoryList onUsageChanged={onUsageChanged} />);
    await screen.findByText("今天");

    fireEvent.click(within(cardAt("17:16")).getByRole("button", { name: "重试" }));
    expect(await screen.findByRole("status")).toHaveTextContent("正在转写…");
    expect(mocks.retryHistoryTranscription).toHaveBeenCalledOnce();
    expect(mocks.retryHistoryTranscription).toHaveBeenCalledWith(all[2].ts);
    // Its own transcription counts too, so the button waits for it.
    expect(within(cardAt("17:16")).getByRole("button", { name: "重试" })).toBeDisabled();

    await act(async () => pending.resolve({ ok: true, text: "重试结果" }));
    expect(await screen.findByText("转写完成")).toBeInTheDocument();
    expect(onUsageChanged).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("offers play, retry and delete for a failed entry that kept its recording, and only delete otherwise", async () => {
    const all = entries();
    const onUsageChanged = vi.fn();
    render(<HistoryList onUsageChanged={onUsageChanged} />);
    await screen.findByText("今天");

    await openMenu("17:16");
    expect(menuLabels()).toEqual(["播放录音", "重试转写", "删除记录"]);
    fireEvent.click(menuItem("重试转写"));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    await screen.findByText("转写完成");
    expect(mocks.retryHistoryTranscription).toHaveBeenCalledWith(all[2].ts);
    // A successful retry counts as usage, so the totals have to be fetched again.
    expect(onUsageChanged).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(mocks.getHistoryPage).toHaveBeenCalledTimes(2));

    await openMenu("09:10");
    expect(menuLabels()).toEqual(["删除记录"]);
  });

  it("lists the templates below the actions and polishes with the one chosen", async () => {
    const pending = deferred<{ ok: boolean; text: string }>();
    mocks.repolishHistoryEntry.mockReturnValue(pending.promise);
    const all = entries();
    render(<HistoryList />);
    await screen.findByText("今天");

    const menu = await openMenu("11:38");
    expect(menuLabels()).toEqual(["播放录音", "重新转写", "删除记录", "通用润色", "简洁表达"]);
    expect(within(menu).getAllByRole("separator")).toHaveLength(1);
    expect(within(menu).getByRole("menuitemradio", { name: "通用润色" })).toBeChecked();
    expect(within(menu).getByRole("menuitemradio", { name: "简洁表达" })).not.toBeChecked();

    fireEvent.click(within(menu).getByRole("menuitemradio", { name: "简洁表达" }));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(await screen.findByRole("status")).toHaveTextContent("正在润色…");
    expect(within(cardAt("11:38")).getByRole("button", { name: "更多操作" })).toBeDisabled();

    await act(async () => pending.resolve({ ok: true, text: "新润色" }));
    expect(mocks.repolishHistoryEntry).toHaveBeenCalledWith(all[0].ts, "brief");
    await screen.findByText("润色完成");
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(mocks.getHistoryPage).toHaveBeenCalledTimes(2);
  });

  it("keeps the reason of a failed polish on the entry and leaves its text untouched", async () => {
    mocks.repolishHistoryEntry.mockRejectedValue({ code: "stats.no_polish_text" });
    render(<HistoryList />);
    await screen.findByText("今天");
    await openMenu("11:38");
    fireEvent.click(
      within(screen.getByRole("menu")).getByRole("menuitemradio", { name: "简洁表达" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "润色失败：这条记录没有可润色的文本",
    );
    expect(screen.getByText("润色失败")).toBeInTheDocument();
    expect(cardAt("11:38").textContent).toContain(POLISHED);
  });

  it("names the reason when an action fails instead of printing an object", async () => {
    mocks.regenerateHistoryTranscription.mockRejectedValue({ code: "stats.no_recording_kept" });
    render(<HistoryList />);
    await screen.findByText("今天");
    await openMenu("11:38");
    fireEvent.click(menuItem("重新转写"));
    await screen.findByText("重新转写失败：这条记录没有保留的录音（重新生成需开启保留录音）");
    expect(screen.queryByText(/object Object/)).not.toBeInTheDocument();
  });

  it("deletes right away and confirms with a toast", async () => {
    const all = entries();
    mocks.getHistoryPage
      .mockResolvedValueOnce({ items: all, hasMore: false })
      .mockResolvedValueOnce({
        items: all.filter((entry) => entry.ts !== all[1].ts),
        hasMore: false,
      });
    render(<HistoryList />);
    await screen.findByText("今天");
    await openMenu("11:25");
    fireEvent.click(menuItem("删除记录"));
    await screen.findByText("已删除");
    expect(mocks.deleteHistory).toHaveBeenCalledWith(all[1].ts);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.queryByText("11:25")).not.toBeInTheDocument();
    // The list is read again rather than patched, asking for the same page size.
    await waitFor(() => expect(mocks.getHistoryPage).toHaveBeenCalledTimes(2));
    expect(mocks.getHistoryPage).toHaveBeenLastCalledWith(10);
  });

  it("turns re-transcribing off on every entry while one is already running", async () => {
    const pending = deferred<{ ok: boolean; text: string }>();
    mocks.regenerateHistoryTranscription.mockReturnValue(pending.promise);
    const all = entries();
    mocks.getHistoryPage.mockResolvedValue({
      items: [
        all[0],
        all[1],
        { ts: at(0, 10, 0), text: "另一条", audioPath: "/tmp/other.wav" },
        all[2],
        all[3],
      ],
      hasMore: false,
    });
    render(<HistoryList />);
    await screen.findByText("今天");

    await openMenu("11:38");
    fireEvent.click(menuItem("重新转写"));
    expect(await screen.findByRole("status")).toHaveTextContent("正在重新转写…");

    const other = await openMenu("10:00");
    expect(within(other).getByRole("menuitem", { name: "重新转写" })).toBeDisabled();
    expect(within(other).getByRole("menuitemradio", { name: "简洁表达" })).toBeEnabled();
    // The retry button on a failed entry obeys the same rule.
    expect(within(cardAt("17:16")).getByRole("button", { name: "重试" })).toBeDisabled();
    await act(async () => pending.resolve({ ok: true, text: "新转写" }));
  });

  it("plays and pauses from the menu and follows the backend when playback ends on its own", async () => {
    render(<HistoryList />);
    await screen.findByText("今天");
    await openMenu("11:38");

    fireEvent.click(menuItem("播放录音"));
    await waitFor(() => expect(mocks.playRecordingPreview).toHaveBeenCalledWith("/tmp/review.wav"));
    // The menu stays so the same item can pause it again.
    expect(screen.getByRole("menu")).toBeInTheDocument();
    expect(menuItem("暂停录音")).toBeInTheDocument();

    fireEvent.click(menuItem("暂停录音"));
    await waitFor(() => expect(mocks.stopRecordingPreview).toHaveBeenCalledTimes(1));
    expect(menuItem("播放录音")).toBeInTheDocument();

    fireEvent.click(menuItem("播放录音"));
    await waitFor(() => expect(mocks.playRecordingPreview).toHaveBeenCalledTimes(2));
    act(() => previewEnded?.());
    expect(menuItem("播放录音")).toBeInTheDocument();
  });

  it("turns the copy button into a check for a moment after copying", async () => {
    render(<HistoryList />);
    await screen.findByText("今天");
    vi.useFakeTimers();
    await act(async () => {
      fireEvent.click(within(cardAt("11:38")).getByRole("button", { name: "复制" }));
    });
    expect(within(cardAt("11:38")).getByRole("button", { name: "已复制" })).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(1600));
    expect(within(cardAt("11:38")).getByRole("button", { name: "复制" })).toBeInTheDocument();
  });

  it("loads ten more entries on demand and stops offering once nothing older is left", async () => {
    mocks.getHistoryPage
      .mockResolvedValueOnce({ items: batch(0, 10), hasMore: true })
      .mockResolvedValueOnce({ items: batch(0, 20), hasMore: false });
    render(<HistoryList />);
    await screen.findByText("第 1 条");
    expect(screen.queryByText("第 11 条")).not.toBeInTheDocument();
    expect(mocks.getHistoryPage).toHaveBeenLastCalledWith(10);

    fireEvent.click(screen.getByRole("button", { name: "加载更多" }));
    await screen.findByText("第 20 条");
    expect(mocks.getHistoryPage).toHaveBeenLastCalledWith(20);
    expect(screen.queryByRole("button", { name: "加载更多" })).not.toBeInTheDocument();
  });

  it("asks again for everything on screen when an action finishes, even if the list grew meanwhile", async () => {
    const pending = deferred<{ ok: boolean; text: string }>();
    mocks.regenerateHistoryTranscription.mockReturnValue(pending.promise);
    mocks.getHistoryPage
      .mockResolvedValueOnce({ items: batch(0, 10), hasMore: true })
      .mockResolvedValue({ items: batch(0, 20), hasMore: true });
    render(<HistoryList />);
    await screen.findByText("第 1 条");

    await openMenu("09:59");
    fireEvent.click(menuItem("重新转写"));
    expect(await screen.findByRole("status")).toHaveTextContent("正在重新转写…");
    fireEvent.click(screen.getByRole("button", { name: "加载更多" }));
    await screen.findByText("第 20 条");

    await act(async () => pending.resolve({ ok: true, text: "新转写" }));
    await screen.findByText("重新转写完成");
    expect(mocks.getHistoryPage).toHaveBeenLastCalledWith(20);
    expect(screen.getByText("第 20 条")).toBeInTheDocument();
  });

  it("offers a retry when the history cannot be read", async () => {
    mocks.getHistoryPage.mockRejectedValueOnce(new Error("read failed"));
    render(<HistoryList />);
    const alert = await screen.findByRole("alert");
    fireEvent.click(within(alert).getByRole("button", { name: "重试" }));
    expect(await screen.findByText("今天")).toBeInTheDocument();
    expect(mocks.getHistoryPage).toHaveBeenCalledTimes(2);
  });
});
