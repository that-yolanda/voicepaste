import { Check, Copy, Ellipsis, LoaderCircle } from "lucide-react";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/settings/components/Button";
import { SegmentedControl } from "@/settings/components/SegmentedControl";
import { SectionContent } from "@/settings/layout/PageLayout";
import { failedMessage, hasPolished, textForVersion } from "@/settings/lib/history";
import type { HistoryItem, HistoryVersion } from "@/settings/types/history";

/** Longer-running action an entry is going through; picks its status line and locks it. */
export type HistoryBusy = "polish" | "retranscribe" | "retry";

const BUSY_LABEL: Record<HistoryBusy, string> = {
  polish: "ui.home.busy_polish",
  retranscribe: "ui.home.busy_retranscribe",
  retry: "ui.home.busy_retry",
};

// `Button` drops the focus outline, but these are always-visible controls that
// keyboard users reach by tabbing, so they need one back.
const FOCUS_RING = "focus-visible:ring-1 focus-visible:ring-accent-dim";

const TEXT = "whitespace-pre-wrap break-words [overflow-wrap:anywhere]";

interface HistoryCardProps {
  item: HistoryItem;
  version: HistoryVersion;
  time: string;
  busy?: HistoryBusy;
  /** A transcription is running on some entry; a second one would cancel it. */
  transcribing?: boolean;
  /** Why the last polish failed, already localized. */
  polishError?: string;
  copied?: boolean;
  menuOpen?: boolean;
  onVersionChange: (version: HistoryVersion) => void;
  onCopy: () => void;
  onRetry: () => void;
  onToggleMenu: (anchor: HTMLButtonElement) => void;
}

export function HistoryCard({
  item,
  version,
  time,
  busy,
  transcribing = false,
  polishError,
  copied = false,
  menuOpen = false,
  onVersionChange,
  onCopy,
  onRetry,
  onToggleMenu,
}: HistoryCardProps) {
  const { t } = useTranslation();
  const failed = item.status === "failed";
  const polished = hasPolished(item);
  let body: ReactNode;
  if (failed) {
    const reason = (
      <p className={`text-warning ${TEXT}`}>
        {t("ui.home.transcribe_failed", { message: failedMessage(item, t) })}
      </p>
    );
    body = item.audioPath ? (
      // The button sits right after the reason, dropping below it when the text is long.
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        {reason}
        <Button className={FOCUS_RING} disabled={transcribing} onClick={onRetry}>
          {t("ui.retry")}
        </Button>
      </div>
    ) : (
      <>
        {reason}
        {/* No recording means nothing to retry with, so say why the button is missing. */}
        <p className="text-xs text-text-muted">{t("ui.home.failed_no_audio_hint")}</p>
      </>
    );
  } else {
    body = <p className={`text-text ${TEXT}`}>{textForVersion(item, version).trim()}</p>;
  }

  return (
    <SectionContent className="p-0!">
      <div className={`space-y-2 rounded-lg px-3 py-2 ${failed ? "bg-warning/10" : ""}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            {/* A failed entry has no text to switch between. */}
            {!failed && (
              <SegmentedControl
                align="start"
                label={t("ui.home.version_label")}
                value={version}
                onChange={(next) => onVersionChange(next as HistoryVersion)}
                options={[
                  { value: "original", label: t("ui.home.version_original") },
                  {
                    value: "polished",
                    label: t("ui.home.version_polished"),
                    disabled: !polished,
                    disabledReason: polished ? undefined : t("ui.home.version_unavailable"),
                  },
                ]}
              />
            )}
            <time dateTime={item.ts} className="shrink-0 text-xs text-text-muted tabular-nums">
              {time}
            </time>
          </div>
          <div className="flex items-center gap-1">
            <Button
              size="icon"
              variant="ghost"
              className={FOCUS_RING}
              title={copied ? t("ui.home.copied") : t("ui.home.copy")}
              disabled={failed || Boolean(busy)}
              onClick={onCopy}
            >
              {copied ? <Check size={14} /> : <Copy size={14} />}
            </Button>
            <Button
              size="icon"
              variant="ghost"
              className={FOCUS_RING}
              title={t("ui.home.more")}
              aria-haspopup="menu"
              aria-expanded={menuOpen}
              disabled={Boolean(busy)}
              onClick={(event) => onToggleMenu(event.currentTarget)}
            >
              <Ellipsis size={14} />
            </Button>
          </div>
        </div>
        {body}
        {busy && (
          <p role="status" className="flex items-center gap-1.5 text-xs text-text-muted">
            <LoaderCircle
              size={12}
              className="animate-spin motion-reduce:animate-none"
              aria-hidden="true"
            />
            {t(BUSY_LABEL[busy])}
          </p>
        )}
        {polishError && (
          <p role="alert" className="text-xs text-warning">
            {t("ui.home.repolish_failed", { message: polishError })}
          </p>
        )}
      </div>
    </SectionContent>
  );
}
