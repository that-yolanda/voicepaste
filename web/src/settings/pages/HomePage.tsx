import type { TFunction } from "i18next";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getStats } from "@/settings/bridge";
import { Button } from "@/settings/components/Button";
import { Heatmap } from "@/settings/components/Heatmap";
import { HomeSetupCheck, type HomeSetupTarget } from "@/settings/components/HomeSetupCheck";
import { HistoryList } from "@/settings/components/history/HistoryList";
import { Skeleton } from "@/settings/components/Skeleton";
import { PageLayout } from "@/settings/layout/PageLayout";
import { formatCompact } from "@/settings/lib/format";

/* ---------- pure helpers ---------- */

function formatDurationParts(s: number, t: TFunction): { value: string; unit: string } {
  const r = Math.round(s);
  if (r < 60) return { value: String(r), unit: t("ui.home.duration.seconds") };
  const m = Math.floor(r / 60);
  if (m < 60) return { value: String(m), unit: t("ui.home.duration.minutes") };
  const h = r / 3600;
  return {
    value: h < 10 ? h.toFixed(1) : String(Math.round(h)),
    unit: t("ui.home.duration.hours"),
  };
}

/** Locale key for the greeting that matches the current hour. */
function greetingKey(): string {
  const hour = new Date().getHours();
  if (hour < 6) return "ui.home.greeting.night";
  if (hour < 11) return "ui.home.greeting.morning";
  if (hour < 13) return "ui.home.greeting.noon";
  if (hour < 18) return "ui.home.greeting.afternoon";
  return "ui.home.greeting.evening";
}

/* ---------- types ---------- */

interface Stats {
  dailyCounts?: Record<string, number>;
  totalSessions?: number;
  totalCharacters?: number;
}

/* ---------- component ---------- */

export function HomePage({
  setupCheckInitiallyOpen,
  onOpenTarget,
}: {
  setupCheckInitiallyOpen?: boolean;
  onOpenTarget: (target: HomeSetupTarget) => void;
}) {
  const { t } = useTranslation();
  const [statsLoading, setStatsLoading] = useState(true);
  const [statsError, setStatsError] = useState(false);
  const [stats, setStats] = useState<Stats | null>(null);

  const load = useCallback(async () => {
    setStatsLoading(true);
    setStatsError(false);
    try {
      setStats((await getStats()) as unknown as Stats);
    } catch {
      setStatsError(true);
    } finally {
      setStatsLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  /* —— achievements —— */
  const charTotal = stats?.totalCharacters || 0;
  const saved = formatDurationParts(Math.round(charTotal * 0.67), t);
  const cards = [
    {
      v: formatCompact(Object.keys(stats?.dailyCounts || {}).length),
      u: t("ui.home.duration.days"),
      label: t("ui.home.card_used"),
    },
    {
      v: formatCompact(stats?.totalSessions || 0),
      label: t("ui.home.card_sessions"),
    },
    { v: formatCompact(charTotal), label: t("ui.home.card_chars") },
    { v: saved.value, u: saved.unit, label: t("ui.home.card_saved") },
  ];

  /* ====== render ====== */
  return (
    <PageLayout>
      <header className="relative flex min-h-9 flex-wrap items-center justify-between gap-2">
        <h1 className="text-xl font-semibold tracking-[-0.01em] text-text">{t(greetingKey())}</h1>
        <HomeSetupCheck initiallyOpen={setupCheckInitiallyOpen} onOpenTarget={onOpenTarget} />
      </header>
      {/* Achievements */}
      {statsError ? (
        <div role="alert" className="flex items-center justify-between gap-3">
          <span>{t("ui.load_failed")}</span>
          <Button onClick={() => void load()}>{t("ui.retry")}</Button>
        </div>
      ) : (
        <>
          <div className="grid grid-cols-4 gap-4">
            {cards.map((c) => (
              <div
                key={c.label}
                className="flex min-h-24 py-4 px-4 bg-surface-card border border-border rounded-xl"
              >
                <div className="flex flex-1 flex-col justify-between gap-3 min-w-0">
                  <div className="flex items-baseline gap-1 min-w-0">
                    {statsLoading ? (
                      <Skeleton className="h-5 w-12" />
                    ) : (
                      <>
                        <span className="text-xl font-bold leading-[1.05] text-text tracking-normal whitespace-nowrap">
                          {c.v}
                        </span>
                        {c.u && (
                          <span className="text-sm font-medium text-text whitespace-nowrap">
                            {c.u}
                          </span>
                        )}
                      </>
                    )}
                  </div>
                  <div className="flex items-center justify-end gap-3">
                    <span className="text-xs font-semibold text-text whitespace-nowrap leading-none">
                      {c.label}
                    </span>
                  </div>
                </div>
              </div>
            ))}
          </div>

          {/* Heatmap */}
          <Heatmap dailyCounts={stats?.dailyCounts || {}} loading={statsLoading} />
        </>
      )}

      {/* History. A successful retry counts as usage, so it asks for the stats again. */}
      <HistoryList onUsageChanged={load} />
    </PageLayout>
  );
}
