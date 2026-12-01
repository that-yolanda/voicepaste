import i18next from "i18next";
import { describe, expect, it } from "vitest";
import {
  canLoadMore,
  dateFromDayKey,
  dateLabel,
  dayKey,
  failedMessage,
  groupHistoryByDay,
  hasPolished,
  resolveVersion,
  textForVersion,
} from "@/settings/lib/history";
import type { HistoryItem } from "@/settings/types/history";

const t = i18next.t;

function entry(ts: string, extra: Partial<HistoryItem> = {}): HistoryItem {
  return { ts, text: `text at ${ts}`, ...extra };
}

describe("dayKey", () => {
  it("uses local date parts and zero-pads", () => {
    expect(dayKey(new Date(2026, 0, 5, 23, 59))).toBe("2026-01-05");
    expect(dayKey(new Date(2026, 10, 30, 0, 5).toISOString())).toBe("2026-11-30");
  });
});

describe("dateFromDayKey", () => {
  it("builds local midnight rather than UTC midnight", () => {
    const date = dateFromDayKey("2026-12-01");
    expect(date.getHours()).toBe(0);
    expect([date.getFullYear(), date.getMonth(), date.getDate()]).toEqual([2026, 11, 1]);
  });
});

describe("dateLabel", () => {
  it("names today and yesterday and formats older days in the given locale", () => {
    expect(dateLabel("2026-12-01", "2026-12-01", "2026-11-30", t, "zh-CN")).toBe("今天");
    expect(dateLabel("2026-11-30", "2026-12-01", "2026-11-30", t, "zh-CN")).toBe("昨天");
    expect(dateLabel("2026-11-08", "2026-12-01", "2026-11-30", t, "zh-CN")).toBe("11月8日周日");
    expect(dateLabel("2026-11-08", "2026-12-01", "2026-11-30", t, "en-US")).toBe("Sun, Nov 8");
  });
});

describe("groupHistoryByDay", () => {
  it("splits consecutive days and keeps the newest-first order", () => {
    const days = groupHistoryByDay(
      [entry("2026-12-01T11:38:00"), entry("2026-12-01T09:10:00"), entry("2026-11-30T17:16:00")],
      (key) => key,
    );
    expect(days.map((day) => [day.key, day.items.length])).toEqual([
      ["2026-12-01", 2],
      ["2026-11-30", 1],
    ]);
    expect(days[0].label).toBe("2026-12-01");
  });

  it("returns nothing for an empty list", () => {
    expect(groupHistoryByDay([], (key) => key)).toEqual([]);
  });
});

describe("hasPolished", () => {
  it("requires a stored transcript and ignores promptId", () => {
    expect(hasPolished(entry("a", { text: "润色后", rawText: "原文", promptId: "polish" }))).toBe(
      true,
    );
    // A regenerated entry keeps its template id but loses the polished text.
    expect(hasPolished(entry("b", { text: "新转写", promptId: "polish" }))).toBe(false);
    expect(hasPolished(entry("c", { text: "失败", rawText: "原文", status: "failed" }))).toBe(
      false,
    );
  });
});

describe("resolveVersion", () => {
  it("defaults to the polished text and honors an override only while one exists", () => {
    const polished = entry("a", { text: "润色后", rawText: "原文" });
    expect(resolveVersion(polished)).toBe("polished");
    expect(resolveVersion(polished, "original")).toBe("original");
    expect(resolveVersion(entry("b", { text: "原文" }), "polished")).toBe("original");
  });
});

describe("textForVersion", () => {
  it("returns the transcript for the original version", () => {
    const item = entry("a", { text: "润色后", rawText: "原文" });
    expect(textForVersion(item, "polished")).toBe("润色后");
    expect(textForVersion(item, "original")).toBe("原文");
    expect(textForVersion(entry("b", { text: "原文" }), "original")).toBe("原文");
  });
});

describe("failedMessage", () => {
  it("localizes structured failures and falls back to the stored text for legacy entries", () => {
    expect(
      failedMessage(entry("a", { status: "failed", code: "stats.no_retryable_recording" }), t),
    ).toBe("没有可重试的失败录音");
    expect(failedMessage(entry("b", { status: "failed", error: "旧错误" }), t)).toBe("旧错误");
    expect(failedMessage(entry("c", { status: "failed", text: "" }), t)).toBe("请检查网络连接");
  });
});

describe("canLoadMore", () => {
  it("is true only while every requested day came back", () => {
    const items = [entry("2026-12-01T11:38:00"), entry("2026-11-30T17:16:00")];
    expect(canLoadMore(items, 1)).toBe(true);
    expect(canLoadMore(items, 2)).toBe(true);
    expect(canLoadMore(items, 4)).toBe(false);
    expect(canLoadMore(items, 365)).toBe(false);
  });
});
