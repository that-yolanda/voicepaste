/** Default model pickers, inline provider editors and expandable provider catalog. */

import { ChevronDown, ChevronRight, Globe, Laptop, Plus, Settings } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { errText } from "@/i18n/errText";
import {
  getAudioConfigDefaults,
  getModelRegistry,
  type ModelDownloadProgress,
  onModelDownloadProgress,
  scanDownloadedModels,
} from "@/settings/bridge";
import { Badge } from "@/settings/components/Badge";
import { Button } from "@/settings/components/Button";
import { Collapse } from "@/settings/components/Collapse";
import type { ModelSetupTarget } from "@/settings/components/HomeSetupCheck";
import { ProviderIcon } from "@/settings/components/models/ProviderIcon";
import { Select } from "@/settings/components/Select";
import { Skeleton } from "@/settings/components/Skeleton";
import { Toast, useToast } from "@/settings/components/Toast";
import {
  PageLayout,
  Section,
  SectionContent,
  SectionHeader,
  SectionItem,
  SectionItemList,
  SectionRow,
  SectionRows,
} from "@/settings/layout/PageLayout";
import { clonePlain } from "@/settings/lib/clone";
import { type AsrDefaults, localizedModelFields } from "@/settings/lib/model";
import {
  activeAsrSelection,
  activeLlmSelection,
  allVisibleLlmModels,
  asRecord,
  catalogProviders,
  localizedProviderFields,
  type ModelSelection,
  selectableAsrModels,
  visibleProviders,
  withActiveSelection,
  withAddedProvider,
} from "@/settings/lib/providers";
import { useSettings } from "@/settings/SettingsProvider";
import type { RegistryModel, RegistryProvider } from "@/settings/types/models";
import { CustomConfigModal, isRecord, mergeRuntimeAsrDefaults } from "./CustomConfigModal";
import { ProviderDetailPage } from "./ProviderDetailPage";

type Config = Record<string, unknown>;

const ASR_DEFAULTS_ID = "asr_defaults";

export function ModelServicesPage({ setupTarget }: { setupTarget?: ModelSetupTarget | null }) {
  const { t, i18n } = useTranslation();
  const { settings, replaceConfig } = useSettings();
  const { toast, showToast } = useToast();
  const config = (settings?.parsedConfig || {}) as Config;

  const [registryLoading, setRegistryLoading] = useState(true);
  const [downloadsLoading, setDownloadsLoading] = useState(true);
  const [defaultsLoading, setDefaultsLoading] = useState(true);
  const [registryError, setRegistryError] = useState(false);
  const [providers, setProviders] = useState<RegistryProvider[]>([]);
  const [models, setModels] = useState<RegistryModel[]>([]);
  const [downloaded, setDownloaded] = useState<string[]>([]);
  const [runtimeDefaults, setRuntimeDefaults] = useState<AsrDefaults | null>(null);
  const [downloadProgress, setDownloadProgress] = useState<Record<string, ModelDownloadProgress>>(
    {},
  );
  const [detailProviderId, setDetailProviderId] = useState<string | null>(
    typeof setupTarget === "object" ? (setupTarget?.providerId ?? null) : null,
  );
  const [catalogOpen, setCatalogOpen] = useState(false);
  const [addingProvider, setAddingProvider] = useState<string | null>(null);
  const [customConfigOpen, setCustomConfigOpen] = useState(false);
  const mounted = useRef(false);

  /* ---------- data loading ---------- */

  useEffect(() => {
    mounted.current = true;
    getAudioConfigDefaults()
      .then((defaults) => {
        if (mounted.current && isRecord(defaults))
          setRuntimeDefaults(defaults as unknown as AsrDefaults);
      })
      .catch(() => {})
      .finally(() => {
        if (mounted.current) setDefaultsLoading(false);
      });
    return () => {
      mounted.current = false;
    };
  }, []);

  const refreshDownloaded = useCallback(async () => {
    try {
      const { models: ids, recoveryErrors } = await scanDownloadedModels();
      if (mounted.current) setDownloaded(Array.isArray(ids) ? ids : []);
      const issue = recoveryErrors[0];
      if (issue && mounted.current) {
        showToast(`${issue.modelId}: ${errText(issue.error)}`, "error");
      }
    } catch {
      /* ignore */
    } finally {
      if (mounted.current) setDownloadsLoading(false);
    }
  }, [showToast]);

  /** Re-fetch the model registry; returns the fresh model list so callers can
   * act on entries they just added or removed. */
  const refreshRegistry = useCallback(async (): Promise<RegistryModel[]> => {
    setRegistryError(false);
    try {
      const { providers: p, models: m } = await getModelRegistry();
      if (mounted.current) {
        setProviders(p as RegistryProvider[]);
        setModels(m as RegistryModel[]);
      }
      return m as RegistryModel[];
    } catch {
      if (mounted.current) setRegistryError(true);
      return [];
    } finally {
      if (mounted.current) setRegistryLoading(false);
    }
  }, []);

  useEffect(() => {
    void refreshRegistry();
    void refreshDownloaded();
  }, [refreshRegistry, refreshDownloaded]);

  useEffect(
    () =>
      onModelDownloadProgress((p) => {
        setDownloadProgress((prev) => ({ ...prev, [p.model_id]: p }));
        if (p.status === "completed") void refreshDownloaded();
      }),
    [refreshDownloaded],
  );

  const audio = asRecord(config.audio);
  const asrDefaults = useMemo(
    () => mergeRuntimeAsrDefaults(runtimeDefaults, audio),
    [runtimeDefaults, audio],
  );

  /**
   * Save the whole config as `build` makes it from the latest loaded one. The
   * saves queue, so an edit made while another is still being saved is built
   * on that one and not on a screen that has not caught up yet.
   */
  const save = useCallback(
    (build: (latest: Config) => Config) =>
      replaceConfig(build).then(
        () => true,
        (error) => {
          showToast(errText(error), "error");
          return false;
        },
      ),
    [replaceConfig, showToast],
  );

  /* ---------- derived ---------- */

  const visible = useMemo(() => visibleProviders(config, providers), [config, providers]);
  const catalog = useMemo(() => catalogProviders(config, providers), [config, providers]);

  const asrCandidates = useMemo(
    () => selectableAsrModels(config, providers, models, downloaded),
    [config, providers, models, downloaded],
  );
  const llmCandidates = useMemo(
    () => allVisibleLlmModels(config, providers, models),
    [config, providers, models],
  );

  const activeAsr = activeAsrSelection(config);
  const activeLlm = activeLlmSelection(config);
  const selectionValue = (selection: ModelSelection | null) =>
    selection ? `${selection.provider}::${selection.model_id}` : "";

  const pageRef = useRef<HTMLDivElement>(null);
  const focusedSetupTarget = useRef<ModelSetupTarget | null>(null);
  const modelsLoading = registryLoading || downloadsLoading || defaultsLoading;
  const setupModelId = typeof setupTarget === "object" ? setupTarget?.modelId : undefined;

  useLayoutEffect(() => {
    const page = pageRef.current;
    if (!page || !setupTarget || modelsLoading || focusedSetupTarget.current === setupTarget)
      return;
    const downloadRow = setupModelId
      ? Array.from(page.querySelectorAll<HTMLElement>("[data-download-model]")).find(
          (row) => row.dataset.downloadModel === setupModelId,
        )
      : undefined;
    const download = downloadRow?.querySelector<HTMLButtonElement>("button:not(:disabled)");
    const pickerTarget = typeof setupTarget === "string" ? setupTarget : "models-default-asr";
    const picker = page.querySelector<HTMLSelectElement>(`[data-setup-target="${pickerTarget}"]`);
    const control = download ?? picker;
    if (!control) return;
    focusedSetupTarget.current = setupTarget;
    control.scrollIntoView?.({ block: "nearest" });
    control.focus({ preventScroll: true });
  }, [setupTarget, modelsLoading, setupModelId]);

  /* ---------- asr_defaults writers (CustomConfigModal) ---------- */

  const saveAsrDefaults = useCallback(
    async (updates: Record<string, unknown>) => {
      await save((latest) => {
        const audio = asRecord(latest.audio);
        const defaults = { ...asRecord(audio[ASR_DEFAULTS_ID]), ...updates };
        if (updates.provider) defaults.provider = String(updates.provider).toLowerCase();
        return { ...clonePlain(latest), audio: { ...audio, [ASR_DEFAULTS_ID]: defaults } };
      });
    },
    [save],
  );

  const saveAsrVadDefaults = useCallback(
    async (updates: Record<string, unknown>) => {
      await save((latest) => {
        const audio = asRecord(latest.audio);
        const defaults = asRecord(audio[ASR_DEFAULTS_ID]);
        const vad = { ...asRecord(defaults.vad), ...updates };
        return {
          ...clonePlain(latest),
          audio: { ...audio, [ASR_DEFAULTS_ID]: { ...defaults, vad } },
        };
      });
    },
    [save],
  );

  return (
    <PageLayout ref={pageRef}>
      {/* 当前使用 */}
      <Section aria-label={t("ui.models.current_models")}>
        <SectionContent>
          <SectionItemList>
            <DefaultsRow
              disabled={modelsLoading}
              setupTarget="models-default-asr"
              label={t("ui.models.tab_asr")}
              value={selectionValue(activeAsr)}
              options={asrCandidates.map(({ provider, model }) => ({
                value: `${provider.id}::${model.id}`,
                label: `${localizedProviderFields(provider, i18n.language).name} / ${localizedModelFields(model, i18n.language).name}`,
              }))}
              onChange={(value) =>
                void save((latest) => withActiveSelection(latest, "asr", parseSelection(value)))
              }
            />
            <DefaultsRow
              last
              disabled={modelsLoading}
              setupTarget="models-default-llm"
              label={t("ui.models.default_llm_optional")}
              value={selectionValue(activeLlm)}
              options={llmCandidates.map(({ provider, model }) => ({
                value: `${provider.id}::${model.id}`,
                label: `${localizedProviderFields(provider, i18n.language).name} / ${model.name ?? localizedModelFields(model.preset ?? { id: model.id, name: model.id, type: "online" }, i18n.language).name}`,
              }))}
              onChange={(value) => {
                void save((latest) => withActiveSelection(latest, "llm", parseSelection(value)));
              }}
            />
          </SectionItemList>
        </SectionContent>
      </Section>

      <Section aria-label={t("ui.models.provider_list")}>
        <SectionHeader
          title={t("ui.models.provider_list")}
          action={
            <Button
              variant="ghost"
              size="icon"
              title={t("ui.audio.custom_config")}
              onClick={() => setCustomConfigOpen(true)}
            >
              <Settings size={16} />
              <span className="sr-only">{t("ui.audio.custom_config")}</span>
            </Button>
          }
        />
        <SectionRows>
          {registryLoading ? (
            <div aria-busy="true" className="p-3">
              <Skeleton className="h-9 w-full" />
            </div>
          ) : registryError && providers.length === 0 ? (
            <div role="alert" className="p-3 space-y-2">
              <p>{t("ui.load_failed")}</p>
              <Button
                onClick={() => {
                  setRegistryLoading(true);
                  void refreshRegistry();
                }}
              >
                {t("ui.retry")}
              </Button>
            </div>
          ) : (
            <>
              {visible.map((provider, index) => {
                const { name } = localizedProviderFields(provider, i18n.language);
                const expanded = detailProviderId === provider.id;
                const panelId = `provider-panel-${provider.id}`;
                return (
                  <div
                    key={provider.id}
                    className={
                      index < visible.length - 1 ? "border-b border-border-subtle" : undefined
                    }
                  >
                    <SectionRow
                      aria-expanded={expanded}
                      aria-controls={panelId}
                      onClick={() => {
                        setDetailProviderId(expanded ? null : provider.id);
                        setCatalogOpen(false);
                      }}
                    >
                      <ProviderIcon provider={provider} />
                      <span className="min-w-0 font-semibold">{name}</span>
                      {provider.kind === "local" ? (
                        <Laptop size={14} aria-label={t("ui.models.filter_local")} />
                      ) : (
                        <Globe size={14} aria-label={t("ui.models.filter_online")} />
                      )}
                      <span className="flex flex-wrap gap-1">
                        {provider.capabilities.map((cap) => (
                          <Badge key={cap} size="xs">
                            {t(cap === "asr" ? "ui.models.tag_asr" : "ui.models.tag_llm")}
                          </Badge>
                        ))}
                      </span>
                      <ChevronRight
                        size={15}
                        className={`ml-auto shrink-0 transition-transform motion-reduce:transition-none ${expanded ? "rotate-90" : ""}`}
                      />
                    </SectionRow>
                    <Collapse open={expanded} id={panelId}>
                      <div className="bg-surface-expanded px-3 pb-3 pt-1">
                        <ProviderDetailPage
                          provider={provider}
                          providers={providers}
                          models={models}
                          asrDefaults={asrDefaults}
                          downloaded={downloaded}
                          downloadProgress={downloadProgress}
                          onDownloadedChange={refreshDownloaded}
                          onRegistryChange={refreshRegistry}
                          onBack={() => setDetailProviderId(null)}
                        />
                      </div>
                    </Collapse>
                  </div>
                );
              })}
              {catalog.length > 0 && (
                <>
                  <Collapse open={catalogOpen} id="provider-catalog">
                    <div className="divide-y divide-border-subtle border-t border-border-subtle">
                      {catalog.map((provider) => (
                        <SectionRow
                          key={provider.id}
                          disabled={addingProvider !== null}
                          onClick={async () => {
                            setAddingProvider(provider.id);
                            try {
                              if (await save((latest) => withAddedProvider(latest, provider.id))) {
                                setDetailProviderId(provider.id);
                                setCatalogOpen(false);
                              }
                            } finally {
                              setAddingProvider(null);
                            }
                          }}
                        >
                          <ProviderIcon provider={provider} />
                          <span className="min-w-0 font-semibold">
                            {localizedProviderFields(provider, i18n.language).name}
                          </span>
                          {provider.kind === "local" ? (
                            <Laptop size={14} aria-label={t("ui.models.filter_local")} />
                          ) : (
                            <Globe size={14} aria-label={t("ui.models.filter_online")} />
                          )}
                          {provider.capabilities.map((cap) => (
                            <Badge key={cap} size="xs">
                              {t(cap === "asr" ? "ui.models.tag_asr" : "ui.models.tag_llm")}
                            </Badge>
                          ))}
                          <Plus size={14} className="ml-auto shrink-0" />
                        </SectionRow>
                      ))}
                    </div>
                  </Collapse>
                  <button
                    type="button"
                    aria-expanded={catalogOpen}
                    aria-controls="provider-catalog"
                    className="flex min-h-9 w-full items-center justify-center gap-1 border-t border-border-subtle text-xs text-text-muted hover:bg-fill-hover focus:ring-2 focus:ring-inset focus:ring-accent"
                    onClick={() => {
                      setCatalogOpen(!catalogOpen);
                      setDetailProviderId(null);
                    }}
                  >
                    {t(
                      catalogOpen
                        ? "ui.models.collapse_providers"
                        : visible.length === 0
                          ? "ui.models.add_provider"
                          : "ui.models.show_remaining_providers",
                      { count: catalog.length },
                    )}
                    <ChevronDown
                      size={13}
                      className={`transition-transform motion-reduce:transition-none ${catalogOpen ? "rotate-180" : ""}`}
                    />
                  </button>
                </>
              )}
            </>
          )}
        </SectionRows>
      </Section>

      <CustomConfigModal
        open={customConfigOpen}
        onClose={() => setCustomConfigOpen(false)}
        asrDefaults={asrDefaults}
        saveAsrDefaults={saveAsrDefaults}
        saveAsrVadDefaults={saveAsrVadDefaults}
      />

      <Toast toast={toast} />
    </PageLayout>
  );
}

function parseSelection(value: string): ModelSelection | null {
  if (!value) return null;
  const index = value.indexOf("::");
  if (index <= 0) return null;
  return { provider: value.slice(0, index), model_id: value.slice(index + 2) };
}

function DefaultsRow({
  label,
  setupTarget,
  value,
  options,
  onChange,
  last = false,
  disabled = false,
}: {
  disabled?: boolean;
  label: string;
  setupTarget: Extract<ModelSetupTarget, string>;
  last?: boolean;
  value: string;
  options: { value: string; label: string }[];
  onChange: (value: string) => void;
}) {
  return (
    <SectionItem
      title={label}
      last={last}
      action={
        <div className="w-full rounded-md focus-within:ring-2 focus-within:ring-accent">
          <Select
            data-setup-target={setupTarget}
            disabled={disabled}
            aria-label={label}
            value={options.some((o) => o.value === value) ? value : ""}
            options={
              options.some((o) => o.value === value)
                ? options
                : [{ value: "", label: "—" }, ...options]
            }
            onChange={onChange}
          />
        </div>
      }
    />
  );
}
