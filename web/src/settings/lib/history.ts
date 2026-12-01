import type { TFunction } from "i18next";
import { errText } from "@/i18n/errText";
import type { HistoryItem, HistoryVersion } from "@/settings/types/history";

/** Longest window the backend serves: one file per recorded day, at most 365 of them. */
export const MAX_HISTORY_DAYS = 365;

/** Local calendar day of a timestamp, formatted as `YYYY-MM-DD`. */
export function dayKey(input: string | Date): string {
  const d = typeof input === "string" ? new Date(input) : input;
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(
    d.getDate(),
  ).padStart(2, "0")}`;
}

/** Local midnight of a `YYYY-MM-DD` day key. Parsing the key as a string instead
 * would read it as UTC midnight, which is the previous day west of UTC. */
export function dateFromDayKey(key: string): Date {
  const [year, month, day] = key.split("-").map(Number);
  return new Date(year, month - 1, day);
}

export function dateLabel(
  key: string,
  today: string,
  yesterday: string,
  t: TFunction,
  locale: string,
): string {
  if (key === today) return t("ui.home.date.today");
  if (key === yesterday) return t("ui.home.date.yesterday");
  return new Intl.DateTimeFormat(locale, {
    month: "short",
    day: "numeric",
    weekday: "short",
  }).format(dateFromDayKey(key));
}

export interface HistoryDay {
  key: string;
  label: string;
  items: HistoryItem[];
}

/** Splits entries into their calendar days, keeping the order they arrive in. */
export function groupHistoryByDay(
  items: HistoryItem[],
  labelOf: (key: string) => string,
): HistoryDay[] {
  const days: HistoryDay[] = [];
  for (const item of items) {
    const key = dayKey(item.ts);
    const last = days[days.length - 1];
    if (last?.key === key) last.items.push(item);
    else days.push({ key, label: labelOf(key), items: [item] });
  }
  return days;
}

/** Whether the entry holds a polished result distinct from its transcript. */
export function hasPolished(item: HistoryItem): boolean {
  return item.status !== "failed" && Boolean(item.rawText);
}

/** Version to show: the user's choice while it is still available, else the newest text. */
export function resolveVersion(item: HistoryItem, override?: HistoryVersion): HistoryVersion {
  if (!hasPolished(item)) return "original";
  return override ?? "polished";
}

export function textForVersion(item: HistoryItem, version: HistoryVersion): string {
  return version === "polished" ? item.text : (item.rawText ?? item.text);
}

/** Why an entry failed. Structured failures localize through the locale files;
 * legacy entries keep their stored text. */
export function failedMessage(item: HistoryItem, t: TFunction): string {
  if (item.code) return errText({ code: item.code, params: item.params });
  return item.error || item.text || t("ui.home.check_network");
}

/** The backend serves the most recent `days` recorded days, so fewer days coming
 * back than were asked for means there is nothing older to load. */
export function canLoadMore(items: HistoryItem[], days: number): boolean {
  if (days >= MAX_HISTORY_DAYS) return false;
  return new Set(items.map((item) => dayKey(item.ts))).size >= days;
}
