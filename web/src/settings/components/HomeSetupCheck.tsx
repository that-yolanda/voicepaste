import { ChevronDown, ChevronRight } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  getAccessibilityStatus,
  getDownloadedModels,
  getMicrophoneStatus,
  getModelRegistry,
} from "@/settings/bridge";
import { localizedModelFields } from "@/settings/lib/model";
import {
  activeAsrModelId,
  activeLlmSelection,
  allVisibleAsrModels,
  allVisibleLlmModels,
  asRecord,
} from "@/settings/lib/providers";
import { useSettings } from "@/settings/SettingsProvider";
import type { RegistryModel, RegistryProvider } from "@/settings/types/models";

export type ModelSetupTarget =
  | "models-default-asr"
  | "models-default-llm"
  | { providerId: string; modelId: string };

export type HomeSetupTarget = "microphone" | "accessibility" | ModelSetupTarget;

type SetupItem = {
  key: "microphone" | "accessibility" | "asr" | "download" | "llm";
  target: HomeSetupTarget;
  missing: boolean | null;
  modelName?: string;
};

function permissionMissing(status: string): boolean | null {
  if (status === "granted") return false;
  return ["denied", "prompt", "restricted"].includes(status) ? true : null;
}

export function HomeSetupCheck({
  onOpenTarget,
}: {
  onOpenTarget: (target: HomeSetupTarget) => void;
}) {
  const { t, i18n } = useTranslation();
  const { settings } = useSettings();
  const config = settings?.parsedConfig;
  const platform = settings?.runtime?.platform;
  const [permissions, setPermissions] = useState<{
    microphone: boolean | null;
    accessibility: boolean | null;
  }>();
  const [registry, setRegistry] = useState<{
    providers: RegistryProvider[];
    models: RegistryModel[];
  }>();
  const [downloaded, setDownloaded] = useState<string[]>();
  const [open, setOpen] = useState(false);
  const panelId = useId();
  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    let active = true;
    let request = 0;
    const checkPermissions = async () => {
      const current = ++request;
      const [mic, accessibility] = await Promise.allSettled([
        getMicrophoneStatus(),
        platform === "macos" ? getAccessibilityStatus() : Promise.resolve({ status: "granted" }),
      ]);
      if (!active || current !== request) return;
      setPermissions({
        microphone: mic.status === "fulfilled" ? permissionMissing(mic.value.status) : null,
        accessibility:
          accessibility.status === "fulfilled"
            ? permissionMissing(accessibility.value.status)
            : null,
      });
    };
    void checkPermissions();
    window.addEventListener("focus", checkPermissions);
    return () => {
      active = false;
      window.removeEventListener("focus", checkPermissions);
    };
  }, [platform]);

  useEffect(() => {
    let active = true;
    void getModelRegistry()
      .then(({ providers, models }) => {
        if (active)
          setRegistry({
            providers: providers as RegistryProvider[],
            models: models as RegistryModel[],
          });
      })
      .catch(() => {});
    void getDownloadedModels()
      .then((ids) => {
        if (active) setDownloaded(ids);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  const asrId = config ? activeAsrModelId(config) : null;
  const asr =
    config && registry
      ? allVisibleAsrModels(config, registry.providers, registry.models).find(
          ({ model }) => model.id === asrId,
        )
      : undefined;
  const missingDownload =
    asr && asr.model.type === "offline" && downloaded && !downloaded.includes(asr.model.id);
  const asrMissing =
    asrId === null || (asrId && !registry)
      ? null
      : asr && asr.model.type === "offline"
        ? downloaded
          ? missingDownload === true
          : null
        : !asr;
  const llmMissing =
    config && registry
      ? !activeLlmSelection(
          asRecord(config.llm),
          allVisibleLlmModels(config, registry.providers, registry.models),
          registry.models,
        )
      : null;

  const items: SetupItem[] = [
    { key: "microphone", target: "microphone", missing: permissions?.microphone ?? null },
  ];
  if (platform === "macos") {
    items.push({
      key: "accessibility",
      target: "accessibility",
      missing: permissions?.accessibility ?? null,
    });
  }
  items.push(
    missingDownload && asr
      ? {
          key: "download",
          target: { providerId: asr.provider.id, modelId: asr.model.id },
          modelName: localizedModelFields(asr.model, i18n.language).name,
          missing: true,
        }
      : { key: "asr", target: "models-default-asr", missing: asrMissing },
    { key: "llm", target: "models-default-llm", missing: llmMissing },
  );
  const missing = items.filter((item) => item.missing === true);
  const hasMissing = missing.length > 0;
  const complete = items.filter((item) => item.missing === false).length;
  const known = items.every((item) => item.missing !== null);
  const optionalOnly = missing.length === 1 && missing[0].key === "llm";

  useEffect(() => {
    if (!hasMissing) setOpen(false);
  }, [hasMissing]);

  useEffect(() => {
    if (!open) return;
    const closeOutside = (event: Event) => {
      if (event.target instanceof Node && !containerRef.current?.contains(event.target)) {
        setOpen(false);
      }
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setOpen(false);
      triggerRef.current?.focus();
    };
    document.addEventListener("pointerdown", closeOutside);
    document.addEventListener("keydown", closeOnEscape);
    document.addEventListener("focusin", closeOutside);
    return () => {
      document.removeEventListener("pointerdown", closeOutside);
      document.removeEventListener("keydown", closeOnEscape);
      document.removeEventListener("focusin", closeOutside);
    };
  }, [open]);

  if (!hasMissing) return null;

  return (
    <div ref={containerRef} className="ml-auto shrink-0">
      <button
        ref={triggerRef}
        type="button"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        aria-label={t("ui.home.setup.progress_label", {
          complete,
          total: items.length,
          context: known ? "known" : "unknown",
        })}
        className="flex min-h-8 items-center gap-1.5 whitespace-nowrap rounded-lg border border-border bg-surface-card px-2 text-xs text-text hover:bg-fill-hover focus-visible:ring-2 focus-visible:ring-accent"
        onClick={() => setOpen(!open)}
      >
        <svg
          aria-hidden="true"
          viewBox="0 0 20 20"
          fill="none"
          strokeWidth="2.4"
          className="size-[18px] -rotate-90"
        >
          <circle cx="10" cy="10" r="7.5" className="stroke-fill-track" />
          {known && complete > 0 && (
            <circle
              cx="10"
              cy="10"
              r="7.5"
              pathLength="100"
              strokeDasharray={`${(100 * complete) / items.length} 100`}
              strokeLinecap="round"
              className="stroke-accent"
            />
          )}
        </svg>
        <span>{t("ui.home.setup.title")}</span>
        {known && (
          <span className="text-text-muted tabular-nums">
            {complete}/{items.length}
          </span>
        )}
        <ChevronDown
          size={13}
          aria-hidden="true"
          className={open ? "rotate-180 text-text-muted" : "text-text-muted"}
        />
      </button>
      {open && (
        <section
          id={panelId}
          aria-labelledby={`${panelId}-title`}
          className="absolute top-full right-0 z-30 mt-1.5 max-h-[50vh] w-80 max-w-full overflow-y-auto rounded-xl border border-border bg-surface-solid p-1.5 shadow-lg"
        >
          <h2
            id={`${panelId}-title`}
            className="px-2 pt-1.5 pb-1 text-xs font-medium text-text-muted"
          >
            {optionalOnly
              ? t("ui.home.setup.optional_only")
              : t("ui.home.setup.remaining", { count: missing.length })}
          </h2>
          <ul className="divide-y divide-border-subtle">
            {missing.map(({ key, target, modelName }) => (
              <li key={key}>
                <button
                  type="button"
                  className="flex min-h-10 w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm text-text hover:bg-fill-hover focus-visible:ring-2 focus-visible:ring-accent"
                  onClick={() => {
                    setOpen(false);
                    onOpenTarget(target);
                  }}
                >
                  <span className="min-w-0 flex-1 break-words">
                    {t(`ui.home.setup.${key}.title`, { model: modelName })}
                  </span>
                  <span className="flex shrink-0 items-center gap-0.5 whitespace-nowrap text-xs text-accent">
                    {t(`ui.home.setup.${key}.action`)}
                    <ChevronRight size={13} aria-hidden="true" />
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}
