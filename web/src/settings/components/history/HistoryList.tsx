import { Pause, Play, RefreshCw, RotateCw, Sparkles, Trash2 } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { errText } from "@/i18n/errText";
import {
  deleteHistory,
  getHistoryPage,
  loadPrompts,
  onPreviewEnded,
  playRecordingPreview,
  regenerateHistoryTranscription,
  repolishHistoryEntry,
  retryHistoryTranscription,
  stopRecordingPreview,
} from "@/settings/bridge";
import { Button } from "@/settings/components/Button";
import { type HistoryBusy, HistoryCard } from "@/settings/components/history/HistoryCard";
import { Menu, type MenuItem } from "@/settings/components/Menu";
import { Skeleton } from "@/settings/components/Skeleton";
import { Toast, useToast } from "@/settings/components/Toast";
import { Section, SectionContent, SectionHeader } from "@/settings/layout/PageLayout";
import {
  dateLabel,
  dayKey,
  groupHistoryByDay,
  hasPolished,
  resolveVersion,
  textForVersion,
} from "@/settings/lib/history";
import type { HistoryItem, HistoryVersion } from "@/settings/types/history";
import type { PromptItem } from "@/settings/types/prompts";

/** How long the copy button shows a check before returning to the copy icon. */
const COPY_FEEDBACK_MS = 1600;
/** Entries on the first screen, and how many "load more" adds each time. */
const PAGE_SIZE = 10;

function withoutKey<T>(map: Record<string, T>, key: string): Record<string, T> {
  const { [key]: _dropped, ...rest } = map;
  return rest;
}

/** `map` minus the keys outside `keep`; the same object when nothing is dropped. */
function retainKeys<T>(map: Record<string, T>, keep: Set<string>): Record<string, T> {
  const keys = Object.keys(map);
  const kept = keys.filter((key) => keep.has(key));
  if (kept.length === keys.length) return map;
  return Object.fromEntries(kept.map((key) => [key, map[key]]));
}

/**
 * Input history of the Home page, one card per entry. The list loads in steps of
 * entries rather than days, so a busy day cannot stretch the page: the first screen
 * shows the newest few and "load more" reveals the next ones.
 */
export function HistoryList({ onUsageChanged }: { onUsageChanged?: () => void }) {
  const { t, i18n } = useTranslation();
  const locale = i18n.language ?? "zh-CN";
  const { toast, showToast } = useToast();
  const [history, setHistory] = useState<HistoryItem[]>([]);
  // Whether the backend holds entries older than the ones listed.
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(false);
  // Turns false once anything has been fetched, so later refetches never flash the skeleton.
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState(false);
  // How many entries were asked for. Kept in a ref for handlers: a refetch after an
  // action must not read a stale closure value and shrink a list that "load more"
  // already extended.
  const countRef = useRef(PAGE_SIZE);
  // Only the newest request may write the list, e.g. when "load more" is pressed twice.
  const requestSeq = useRef(0);
  const openSeq = useRef(0);
  const [busy, setBusy] = useState<Record<string, HistoryBusy>>({});
  const [polishErrors, setPolishErrors] = useState<Record<string, string>>({});
  // Versions the user picked by hand; every other entry shows its newest text.
  const [overrides, setOverrides] = useState<Record<string, HistoryVersion>>({});
  const [copied, setCopied] = useState<string | null>(null);
  const copyTimer = useRef<number | null>(null);
  // The entry whose recording is playing. Only one plays at a time.
  const [playing, setPlaying] = useState<string | null>(null);
  const [menu, setMenu] = useState<{
    ts: string;
    anchor: HTMLButtonElement;
    prompts: PromptItem[];
  } | null>(null);

  // Playback ends on its own, or because another entry replaced it; either way the
  // backend reports it, so the menu never stays stuck on "pause".
  useEffect(() => onPreviewEnded(() => setPlaying(null)), []);

  useEffect(
    () => () => {
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    },
    [],
  );

  /** Shows the newest `count` entries. The list is always refetched from the top:
   * entries are appended to the day files, so skipping ahead would cost the same
   * read anyway, and this keeps the list immune to entries added or removed since. */
  const loadLatest = useCallback(async (count: number) => {
    countRef.current = count;
    const seq = ++requestSeq.current;
    setLoading(true);
    setLoadError(false);
    try {
      const page = await getHistoryPage(count);
      if (seq !== requestSeq.current) return;
      setHistory(page.items);
      setHasMore(page.hasMore);
      const listed = new Set(page.items.map((item) => item.ts));
      setOverrides((prev) => retainKeys(prev, listed));
      setPolishErrors((prev) => retainKeys(prev, listed));
    } catch {
      if (seq !== requestSeq.current) return;
      setLoadError(true);
    } finally {
      // A newer request owns the list now, so leave its loading state alone.
      if (seq === requestSeq.current) {
        setLoading(false);
        setLoaded(true);
      }
    }
  }, []);

  useEffect(() => {
    void loadLatest(PAGE_SIZE);
  }, [loadLatest]);

  const closeMenu = useCallback(() => setMenu(null), []);

  const loadMore = () => void loadLatest(countRef.current + PAGE_SIZE);

  const toggleMenu = async (item: HistoryItem, anchor: HTMLButtonElement) => {
    const seq = ++openSeq.current;
    if (menu?.ts === item.ts) {
      setMenu(null);
      return;
    }
    // Reloaded on every open so templates edited on the templates page show up.
    let prompts: PromptItem[] = [];
    try {
      prompts = ((await loadPrompts()) || []) as PromptItem[];
    } catch {
      prompts = [];
    }
    if (seq === openSeq.current) setMenu({ ts: item.ts, anchor, prompts });
  };

  const copy = async (item: HistoryItem) => {
    const text = textForVersion(item, resolveVersion(item, overrides[item.ts]));
    try {
      await navigator.clipboard.writeText(text);
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
      setCopied(item.ts);
      copyTimer.current = window.setTimeout(() => setCopied(null), COPY_FEEDBACK_MS);
      showToast(t("ui.home.toast_copied"));
    } catch {
      showToast(t("ui.home.toast_copy_failed"), "error");
    }
  };

  const togglePlay = async (item: HistoryItem) => {
    try {
      if (playing === item.ts) {
        await stopRecordingPreview();
        setPlaying(null);
        return;
      }
      // Starting a preview stops whatever else was playing, so claim the state right away.
      setPlaying(item.ts);
      await playRecordingPreview(item.audioPath || "");
    } catch {
      setPlaying((current) => (current === item.ts ? null : current));
    }
  };

  /** Marks the entry busy while `action` runs, then refetches: the backend rewrites
   * more than the text (a failed retry appends an entry, a successful one may drop
   * the recording), and the list should mirror what it wrote. */
  const run = async (
    item: HistoryItem,
    kind: HistoryBusy,
    action: () => Promise<unknown>,
    onError: (error: unknown) => void,
  ): Promise<boolean> => {
    setBusy((prev) => ({ ...prev, [item.ts]: kind }));
    try {
      await action();
      return true;
    } catch (error) {
      onError(error);
      return false;
    } finally {
      await loadLatest(countRef.current);
      setBusy((prev) => withoutKey(prev, item.ts));
    }
  };

  const retry = async (item: HistoryItem) => {
    const done = await run(
      item,
      "retry",
      () => retryHistoryTranscription(item.ts),
      (error) => showToast(t("ui.home.toast_retry_failed", { message: errText(error) }), "error"),
    );
    if (!done) return;
    showToast(t("ui.home.toast_retry_done"));
    // A successful retry counts as usage, so the totals and heatmap are out of date.
    onUsageChanged?.();
  };

  const retranscribe = async (item: HistoryItem) => {
    const done = await run(
      item,
      "retranscribe",
      () => regenerateHistoryTranscription(item.ts),
      (error) =>
        showToast(t("ui.home.toast_retranscribe_failed", { message: errText(error) }), "error"),
    );
    if (!done) return;
    // The new transcript is unpolished, so the entry has one text again.
    setOverrides((prev) => withoutKey(prev, item.ts));
    showToast(t("ui.home.toast_retranscribe_done"));
  };

  const polish = async (item: HistoryItem, promptId: string) => {
    setPolishErrors((prev) => withoutKey(prev, item.ts));
    const done = await run(
      item,
      "polish",
      () => repolishHistoryEntry(item.ts, promptId),
      (error) => {
        // Shown inline rather than only as a toast: the message names what to fix
        // (model, key, quota), so it has to stay readable.
        const message = errText(error);
        setPolishErrors((prev) => ({ ...prev, [item.ts]: message }));
        showToast(t("ui.home.toast_polish_failed"), "error");
      },
    );
    if (!done) return;
    setOverrides((prev) => ({ ...prev, [item.ts]: "polished" }));
    showToast(t("ui.home.toast_polish_done"));
  };

  const remove = async (item: HistoryItem) => {
    // Deleting an entry deletes its recording too, so stop playback rather than let
    // it die mid-way.
    if (playing === item.ts) {
      await stopRecordingPreview().catch(() => {});
      setPlaying(null);
    }
    try {
      await deleteHistory(item.ts);
      setHistory((prev) => prev.filter((entry) => entry.ts !== item.ts));
      showToast(t("ui.home.toast_deleted"));
      void loadLatest(countRef.current);
    } catch {
      showToast(t("ui.home.toast_delete_failed"), "error");
    }
  };

  /* —— menu of the entry it is open on —— */
  const openItem = menu ? history.find((item) => item.ts === menu.ts) : undefined;
  // Two transcriptions at once cancel the older one on the backend, so while any is
  // running the command is off everywhere; polishing only locks its own entry.
  const transcribing = Object.values(busy).some((kind) => kind !== "polish");
  const menuSections: MenuItem[][] = [];
  if (menu && openItem) {
    const item = openItem;
    const failed = item.status === "failed";
    const actions: MenuItem[] = [];
    if (item.audioPath) {
      const paused = playing !== item.ts;
      const redo = failed
        ? {
            key: "redo",
            label: t("ui.home.retry_transcribe"),
            icon: <RefreshCw size={14} aria-hidden="true" />,
            disabled: transcribing,
            onSelect: () => void retry(item),
          }
        : {
            key: "redo",
            label: t("ui.home.retranscribe"),
            icon: <RotateCw size={14} aria-hidden="true" />,
            disabled: transcribing,
            onSelect: () => void retranscribe(item),
          };
      actions.push(
        {
          key: "audio",
          label: t(paused ? "ui.home.play_recording" : "ui.home.pause_recording"),
          icon: paused ? (
            <Play size={14} aria-hidden="true" />
          ) : (
            <Pause size={14} aria-hidden="true" />
          ),
          keepOpen: true,
          onSelect: () => void togglePlay(item),
        },
        redo,
      );
    }
    actions.push({
      key: "delete",
      label: t("ui.home.delete_entry"),
      icon: <Trash2 size={14} aria-hidden="true" />,
      danger: true,
      onSelect: () => void remove(item),
    });
    menuSections.push(actions);
    if (!failed) {
      // Only an entry that still holds its polished text has a template to check.
      const current = hasPolished(item) ? item.promptId : undefined;
      const templates: MenuItem[] = menu.prompts.map((prompt) => ({
        key: prompt.id,
        label: prompt.title || prompt.id,
        icon: <Sparkles size={14} aria-hidden="true" />,
        selected: prompt.id === current,
        onSelect: () => void polish(item, prompt.id),
      }));
      menuSections.push(
        templates.length > 0
          ? templates
          : [
              {
                key: "no-templates",
                label: t("ui.prompt.empty"),
                icon: <Sparkles size={14} aria-hidden="true" />,
                disabled: true,
                onSelect: () => {},
              },
            ],
      );
    }
  }

  /* —— list —— */
  const today = new Date();
  const todayKey = dayKey(today);
  const yesterdayKey = dayKey(new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1));
  const timeFormat = useMemo(
    () => new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit", hour12: false }),
    [locale],
  );
  const groups = useMemo(
    () => groupHistoryByDay(history, (key) => dateLabel(key, todayKey, yesterdayKey, t, locale)),
    [history, todayKey, yesterdayKey, t, locale],
  );

  let body: ReactNode;
  if (!loaded) {
    body = (
      <SectionContent className="p-0!">
        <Skeleton className="h-10 m-4" />
      </SectionContent>
    );
  } else if (loadError) {
    body = (
      <SectionContent className="p-0!">
        <div role="alert" className="flex items-center justify-between gap-3 px-4 py-2">
          <span>{t("ui.load_failed")}</span>
          <Button onClick={() => void loadLatest(countRef.current)}>{t("ui.retry")}</Button>
        </div>
      </SectionContent>
    );
  } else if (history.length === 0) {
    body = (
      <SectionContent className="p-0!">
        <div className="flex min-h-10 items-center justify-center gap-3 p-4 text-xs text-text-muted">
          {t("ui.home.empty_history")}
        </div>
      </SectionContent>
    );
  } else {
    body = (
      <>
        {groups.map((group) => (
          <Section key={group.key}>
            <SectionHeader title={group.label} />
            <div className="space-y-2">
              {group.items.map((item) => (
                <HistoryCard
                  key={item.ts}
                  item={item}
                  version={resolveVersion(item, overrides[item.ts])}
                  time={timeFormat.format(new Date(item.ts))}
                  busy={busy[item.ts]}
                  transcribing={transcribing}
                  polishError={polishErrors[item.ts]}
                  copied={copied === item.ts}
                  menuOpen={menu?.ts === item.ts}
                  onVersionChange={(version) =>
                    setOverrides((prev) => ({ ...prev, [item.ts]: version }))
                  }
                  onCopy={() => void copy(item)}
                  onRetry={() => void retry(item)}
                  onToggleMenu={(anchor) => void toggleMenu(item, anchor)}
                />
              ))}
            </div>
          </Section>
        ))}
        {hasMore && (
          <Button variant="ghost" className="w-full" disabled={loading} onClick={loadMore}>
            {t("ui.home.load_more")}
          </Button>
        )}
      </>
    );
  }

  return (
    <>
      {/* No visible heading: the day labels follow the usage stats directly, as in the
          design. The accessible name still tells assistive technology what this region is. */}
      <section aria-label={t("ui.home.history_title")}>
        <Section>{body}</Section>
      </section>
      {menu && openItem && (
        <Menu
          anchor={menu.anchor}
          label={t("ui.home.more")}
          sections={menuSections}
          onClose={closeMenu}
        />
      )}
      <Toast toast={toast} />
    </>
  );
}
