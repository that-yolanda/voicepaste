import { CircleCheck, LoaderCircle } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { openAccessibilitySettings, openMicrophoneSettings } from "@/settings/bridge";
import { Button } from "@/settings/components/Button";
import { Skeleton } from "@/settings/components/Skeleton";
import { usePermissions } from "@/settings/PermissionsProvider";

const actionClass = "whitespace-nowrap focus:ring-1 focus:ring-accent-dim";

export function PermissionActions({
  microphone,
  focusOnEntry,
}: {
  microphone: boolean;
  focusOnEntry: boolean;
}) {
  const { t } = useTranslation();
  const { statuses, refreshPermission } = usePermissions();
  const permission = microphone ? "microphone" : "accessibility";
  const status = statuses[permission];
  const [busy, setBusy] = useState<"check" | "settings" | null>(null);
  const [entryReady, setEntryReady] = useState(false);
  const [settingsError, setSettingsError] = useState(false);
  const running = useRef(false);
  const mounted = useRef(false);
  const entryAction = useRef<HTMLButtonElement>(null);
  const didFocusOnEntry = useRef(false);
  const allow = microphone && status === "prompt";

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    let active = true;
    void refreshPermission(permission).then(() => {
      if (active && focusOnEntry) setEntryReady(true);
    });
    const onFocus = () => void refreshPermission(permission);
    window.addEventListener("focus", onFocus);
    return () => {
      active = false;
      window.removeEventListener("focus", onFocus);
    };
  }, [focusOnEntry, permission, refreshPermission]);

  useEffect(() => {
    const button = entryAction.current;
    if (!focusOnEntry || !entryReady || busy !== null || !button || didFocusOnEntry.current) return;
    didFocusOnEntry.current = true;
    button.scrollIntoView?.({ block: "nearest" });
    button.focus({ preventScroll: true });
  }, [focusOnEntry, entryReady, busy]);

  const check = async () => {
    if (running.current) return;
    running.current = true;
    setBusy("check");
    setSettingsError(false);
    try {
      await refreshPermission(permission, true);
    } finally {
      running.current = false;
      if (mounted.current) setBusy(null);
    }
  };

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

  return (
    <div className="flex flex-wrap items-center justify-end gap-2">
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
        ref={allow ? entryAction : undefined}
        disabled={busy !== null}
        onClick={() => void check()}
        className={actionClass}
      >
        {busy === "check" && (
          <LoaderCircle size={14} className="shrink-0 animate-spin" aria-hidden="true" />
        )}
        {t(`ui.permissions.${allow ? "allow" : "check"}`)}
      </Button>
      <Button
        ref={allow ? undefined : entryAction}
        disabled={busy !== null}
        onClick={() => void openSettings()}
        className={actionClass}
      >
        {busy === "settings" && (
          <LoaderCircle size={14} className="shrink-0 animate-spin" aria-hidden="true" />
        )}
        {t("ui.permissions.settings")}
      </Button>
    </div>
  );
}
