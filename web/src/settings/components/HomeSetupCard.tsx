import { SlidersHorizontal, Sparkles } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  getAccessibilityStatus,
  getDownloadedModels,
  getMicrophoneStatus,
  getModelRegistry,
} from "@/settings/bridge";
import { Button } from "@/settings/components/Button";
import {
  activeAsrModelId,
  activeLlmSelection,
  allVisibleAsrModels,
  allVisibleLlmModels,
  asRecord,
} from "@/settings/lib/providers";
import { useSettings } from "@/settings/SettingsProvider";
import type { RegistryModel, RegistryProvider } from "@/settings/types/models";

export type HomeSetupTarget =
  | "microphone"
  | "accessibility"
  | "models-default-asr"
  | "models-default-llm";

const DISMISSED_KEY = "voicepaste.home.llm-tip-dismissed";
const REQUIRED_ITEMS = [
  { key: "microphone", target: "microphone" },
  { key: "accessibility", target: "accessibility" },
  { key: "asr", target: "models-default-asr" },
] as const;

function permissionMissing(status: string): boolean | null {
  if (status === "granted") return false;
  return ["denied", "prompt", "restricted"].includes(status) ? true : null;
}

export function HomeSetupCard({
  onOpenTarget,
  onOpenGuide,
}: {
  onOpenTarget: (target: HomeSetupTarget) => void;
  onOpenGuide: () => void;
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
  const [dismissed, setDismissed] = useState(() => localStorage.getItem(DISMISSED_KEY) === "true");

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

  let asrMissing: boolean | null = null;
  if (config) {
    const asrId = activeAsrModelId(config);
    if (!asrId) {
      asrMissing = true;
    } else if (registry) {
      const { providers, models } = registry;
      const asr = allVisibleAsrModels(config, providers, models).find(
        ({ model }) => model.id === asrId,
      )?.model;
      if (!asr || asr.type === "online") asrMissing = !asr;
      else if (downloaded) asrMissing = !downloaded.includes(asr.id);
    }
  }
  const missing = { ...permissions, asr: asrMissing };
  const required = REQUIRED_ITEMS.filter(({ key }) => missing[key] === true);
  const llm = asRecord(config?.llm);
  const llmMissing =
    config &&
    registry &&
    !activeLlmSelection(
      llm,
      allVisibleLlmModels(config, registry.providers, registry.models),
      registry.models,
    );
  const optional =
    !dismissed && llmMissing && REQUIRED_ITEMS.every(({ key }) => missing[key] === false);
  if (required.length === 0 && !optional) return null;

  const first = required[0];
  const multiple = required.length > 1;
  const Icon = first ? SlidersHorizontal : Sparkles;
  const title = multiple
    ? t("ui.home.setup.title")
    : t(`ui.home.setup.${first?.key ?? "llm"}.title`);
  const description = multiple
    ? new Intl.ListFormat(i18n.language).format(
        required.map(({ key }) => t(`ui.home.setup.${key}.title`)),
      )
    : t(`ui.home.setup.${first?.key ?? "llm"}.description`);

  return (
    <aside
      aria-label={title}
      className="flex flex-wrap items-center gap-x-4 gap-y-3 rounded-xl border border-border bg-surface-card p-4"
    >
      <div className="flex min-w-[min(100%,14rem)] flex-1 items-start gap-3">
        <Icon
          size={16}
          aria-hidden="true"
          className={`mt-0.5 shrink-0 ${first ? "text-warning" : "text-text-muted"}`}
        />
        <div className="min-w-0">
          <p className="font-semibold leading-snug text-text">{title}</p>
          <p className="mt-1 text-xs leading-relaxed text-text-dim">{description}</p>
        </div>
      </div>
      <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
        <Button
          size="sm"
          variant={first ? "default" : "ghost"}
          className="focus-visible:ring-2 focus-visible:ring-accent"
          onClick={() =>
            multiple ? onOpenGuide() : onOpenTarget(first?.target ?? "models-default-llm")
          }
        >
          {multiple ? t("ui.onboarding.title") : t(`ui.home.setup.${first?.key ?? "llm"}.action`)}
        </Button>
        {optional && (
          <Button
            size="sm"
            variant="ghost"
            className="focus-visible:ring-2 focus-visible:ring-accent"
            onClick={() => {
              setDismissed(true);
              localStorage.setItem(DISMISSED_KEY, "true");
            }}
          >
            {t("ui.onboarding.dismiss")}
          </Button>
        )}
      </div>
    </aside>
  );
}
