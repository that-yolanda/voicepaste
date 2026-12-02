import { CircleCheck, LoaderCircle } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  getAccessibilityStatus,
  getMicrophoneStatus,
  openAccessibilitySettings,
  openMicrophoneSettings,
  reinitHotkey,
  requestMicrophoneAccess,
} from "@/settings/bridge";
import { Button } from "@/settings/components/Button";
import { Skeleton } from "@/settings/components/Skeleton";
export function PermissionActions({ microphone }: { microphone: boolean }) {
  const { t } = useTranslation();
  const [status, setStatus] = useState("unknown");
  const [busy, setBusy] = useState<"check" | "settings" | null>("check");
  const [settingsError, setSettingsError] = useState(false);
  const running = useRef(false);
  const mounted = useRef(false);
  const previous = useRef("unknown");

  const check = useCallback(
    async (request = false) => {
      if (running.current) return;
      running.current = true;
      setBusy("check");
      setSettingsError(false);
      try {
        const result = microphone
          ? await (request ? requestMicrophoneAccess() : getMicrophoneStatus())
          : await getAccessibilityStatus();
        if (!mounted.current) return;
        setStatus(result.status);
        if (!microphone && result.status === "granted" && previous.current !== "granted") {
          // Failure to restart a listener does not revoke an OS permission.
          void reinitHotkey().catch(() => {});
        }
        previous.current = result.status;
      } catch {
        if (mounted.current) setStatus("unknown");
      } finally {
        running.current = false;
        if (mounted.current) setBusy(null);
      }
    },
    [microphone],
  );

  useEffect(() => {
    mounted.current = true;
    void check();
    const onFocus = () => void check();
    window.addEventListener("focus", onFocus);
    return () => {
      mounted.current = false;
      window.removeEventListener("focus", onFocus);
    };
  }, [check]);

  const openSettings = async () => {
    if (running.current) return;
    running.current = true;
    setBusy("settings");
    setSettingsError(false);
    try {
      await (microphone ? openMicrophoneSettings() : openAccessibilitySettings());
    } catch {
      if (mounted.current) setSettingsError(true);
    } finally {
      running.current = false;
      if (mounted.current) setBusy(null);
    }
  };

  const hint = settingsError
    ? "settings_failed"
    : status === "denied"
      ? "enable_in_settings"
      : status === "restricted"
        ? "contact_admin"
        : status === "no_device"
          ? "no_device"
          : status === "unavailable"
            ? "unavailable"
            : status === "unknown"
              ? "unknown"
              : null;
  const allow = microphone && status === "prompt";

  return (
    <div
      data-setup-target={microphone ? "microphone" : "accessibility"}
      tabIndex={-1}
      className="flex flex-wrap items-center justify-end gap-2 rounded-md focus:ring-2 focus:ring-accent"
    >
      <div
        role="status"
        aria-live="polite"
        aria-busy={busy !== null}
        className="flex min-h-4 min-w-4 items-center justify-end text-xs text-text-muted"
      >
        {busy ? (
          <Skeleton className="size-4" />
        ) : hint ? (
          t(`ui.permissions.${hint}`)
        ) : status === "granted" ? (
          <span title={t("ui.permissions.granted")}>
            <CircleCheck size={16} className="fill-success text-surface" aria-hidden="true" />
            <span className="sr-only">{t("ui.permissions.granted")}</span>
          </span>
        ) : null}
      </div>
      <Button
        disabled={busy !== null}
        onClick={() => void check(true)}
        className="whitespace-nowrap"
      >
        {busy === "check" && (
          <LoaderCircle size={14} className="shrink-0 animate-spin" aria-hidden="true" />
        )}
        {t(`ui.permissions.${allow ? "allow" : "check"}`)}
      </Button>
      <Button
        disabled={busy !== null}
        onClick={() => void openSettings()}
        className="whitespace-nowrap"
      >
        {busy === "settings" && (
          <LoaderCircle size={14} className="shrink-0 animate-spin" aria-hidden="true" />
        )}
        {t("ui.permissions.settings")}
      </Button>
    </div>
  );
}
