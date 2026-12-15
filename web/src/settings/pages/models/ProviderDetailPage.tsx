/**
 * Inline provider editor: capability tabs, credentials and model management.
 * Reuses the existing configuration, testing and download flows.
 */

import {
  ChevronRight,
  CloudDownload,
  ExternalLink,
  Info,
  LoaderCircle,
  Plus,
  Trash2,
} from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { errText } from "@/i18n/errText";
import {
  addAsrModel,
  deleteModel,
  downloadModel,
  listAsrModels,
  listLlmModels,
  type ModelDownloadProgress,
  openExternalUrl,
  recordAutoReasoningStep,
  removeAsrModel as removeAsrModelEntry,
} from "@/settings/bridge";
import { Badge } from "@/settings/components/Badge";
import { Button } from "@/settings/components/Button";
import { Input } from "@/settings/components/Input";
import { Modal } from "@/settings/components/Modal";
import { AddModelModal } from "@/settings/components/models/AddModelModal";
import { renderControl } from "@/settings/components/models/FieldControl";
import {
  AsrModelConfigModal,
  LlmModelConfigModal,
  ModelAddActions,
} from "@/settings/components/models/ModelConfigModal";
import { SegmentedControl } from "@/settings/components/SegmentedControl";
import { Toast, useToast } from "@/settings/components/Toast";
import { Tooltip } from "@/settings/components/Tooltip";
import {
  Section,
  SectionContent,
  SectionHeader,
  SectionItem,
  SectionItemList,
  SectionRow,
  SectionRows,
} from "@/settings/layout/PageLayout";
import { clonePlain } from "@/settings/lib/clone";
import { languageName } from "@/settings/lib/languages";
import {
  type AsrDefaults,
  effectiveDoubaoAuthMode,
  getFieldMeta,
  hasLegacyDoubaoCreds,
  isQwenModel,
  localizedModelFields,
  normalizeQwenSettings,
  resolveFieldMeta,
} from "@/settings/lib/model";
import {
  activeAsrModelId,
  asRecord,
  asrCredentialDefault,
  asrCredentialValues,
  catalogAutoStep,
  type LlmModelView,
  llmCredentialValues,
  localizedProviderFields,
  resolveDefaultLlmModel,
  sharedCredentialValues,
  viewBaseRequestId,
  viewRequestId,
  visibleAsrModels,
  visibleLlmModels,
  withAsrCredential,
  withAsrModelVisible,
  withDefaultLlmModel,
  withDoubaoBaseUrl,
  withLlmCredential,
  withLlmModels,
  withoutProvider,
  withSharedCredential,
} from "@/settings/lib/providers";
import { useSettings } from "@/settings/SettingsProvider";
import type {
  AutoReasoningDecision,
  AutoReasoningStep,
  CapabilityKind,
  CredentialField,
  LlmModelEntry,
  RegistryModel,
  RegistryProvider,
  RemoteModel,
} from "@/settings/types/models";

type Config = Record<string, unknown>;
type ModelModalState =
  | { kind: "asr"; model: RegistryModel }
  | {
      kind: "llm";
      entryId: string;
      /** The model was just added and still needs its reasoning step. */
      detect?: boolean;
    }
  | null;

interface ProviderDetailPageProps {
  provider: RegistryProvider;
  providers: RegistryProvider[];
  models: RegistryModel[];
  asrDefaults: AsrDefaults | null;
  downloaded: string[];
  downloadProgress: Record<string, ModelDownloadProgress>;
  onDownloadedChange: () => Promise<void>;
  /** Re-fetch the registry after add/remove of user-created model entries. */
  onRegistryChange: () => Promise<RegistryModel[]>;
  onBack: () => void;
}

export function ProviderDetailPage({
  provider,
  providers,
  models,
  asrDefaults,
  downloaded,
  downloadProgress,
  onDownloadedChange,
  onRegistryChange,
  onBack,
}: ProviderDetailPageProps) {
  const { t, i18n } = useTranslation();
  const { settings, refresh, replaceConfig } = useSettings();
  const { toast, showToast } = useToast();

  const config = (settings?.parsedConfig || {}) as Config;
  const testConfig = useRef(config);
  const sourceConfig = useRef(config);
  if (sourceConfig.current !== config) {
    sourceConfig.current = config;
    testConfig.current = config;
  }
  const [tab, setTab] = useState<CapabilityKind>(provider.capabilities[0] ?? "asr");
  /** Switch capability tab; a catalog fetched for one tab must not leak into
   * the other tab's picker, so drop it on switch. */
  const switchTab = (next: CapabilityKind) => {
    setTab(next);
    setRemoteModels([]);
  };
  const [modelModal, setModelModal] = useState<ModelModalState>(null);
  /** The LLM model modal's latest edit, kept until that edit's save settles. */
  const [pendingEdit, setPendingEdit] = useState<{ entry: LlmModelEntry; seq: number } | null>(
    null,
  );
  const edits = useRef(0);
  const [addModelOpen, setAddModelOpen] = useState(false);
  const [newModel, setNewModel] = useState<LlmModelEntry | null>(null);
  const [newAsrModel, setNewAsrModel] = useState<{
    slug: string;
    name: string;
    language: string;
    temperature: string;
  } | null>(null);
  const [savingModel, setSavingModel] = useState(false);
  const [removeProviderOpen, setRemoveProviderOpen] = useState(false);
  const [remoteModels, setRemoteModels] = useState<RemoteModel[]>([]);
  const [fetchingModels, setFetchingModels] = useState(false);
  const modelFetchSequence = useRef(0);

  /**
   * Save the whole config as `build` makes it from the latest loaded one: a
   * removal cannot go through `scheduleSave`'s deep merge. The saves queue,
   * so an edit made while another is still being saved is built on that one
   * and not on a screen that has not caught up yet.
   */
  const save = useCallback(
    (build: (latest: Config) => Config) => {
      // A test or "use model" asked for at once works from the edit, before
      // the save brings the config back.
      testConfig.current = build(testConfig.current);
      return replaceConfig(build).then(
        () => true,
        (error) => {
          showToast(errText(error), "error");
          return false;
        },
      );
    },
    [replaceConfig, showToast],
  );

  /** Save the config with `audio` replaced by what `make` returns for a copy of it. */
  const saveAudio = (make: (audio: Config) => Config) =>
    save((latest) => ({ ...clonePlain(latest), audio: make(clonePlain(asRecord(latest.audio))) }));

  const { name: providerName } = localizedProviderFields(provider, i18n.language);
  const hasAsr = provider.capabilities.includes("asr");
  const hasLlm = provider.capabilities.includes("llm");
  const showTabs = hasAsr && hasLlm;

  const asrModels = useMemo(
    () => visibleAsrModels(asRecord(config.audio), provider.id, models),
    [config.audio, provider.id, models],
  );
  const hiddenAsrPresets = useMemo(() => {
    const all = models.filter((m) => m.provider === provider.id && m.category === "asr");
    return all.filter((m) => m.custom !== true && !asrModels.some((v) => v.id === m.id));
  }, [models, provider.id, asrModels]);
  /** The provider exposes an online ASR catalog (fetchable model list). */
  const hasAsrCatalog = provider.id === "openrouter";
  const baseModels = useMemo(
    () =>
      provider.id === "local_asr"
        ? models.filter(
            (m) =>
              m.provider === "local_asr" && (m.category === "vad" || m.category === "punctuation"),
          )
        : [],
    [models, provider.id],
  );
  const llmModels = useMemo(
    () => visibleLlmModels(asRecord(config.llm), provider.id, models),
    [config.llm, provider.id, models],
  );
  const hiddenLlmPresets = useMemo(() => {
    const all = models.filter((m) => m.provider === provider.id && m.category === "llm");
    return all.filter((m) => !llmModels.some((v) => v.preset?.id === m.id));
  }, [models, provider.id, llmModels]);
  const currentLlm = useMemo(() => {
    const llm = asRecord(config.llm);
    const configuredProvider = typeof llm.provider === "string" ? llm.provider : "bytedance";
    const activeProvider =
      configuredProvider === "openai_compatible" ? "custom_openai" : configuredProvider;
    return activeProvider === provider.id ? resolveDefaultLlmModel(llm, provider.id, models) : null;
  }, [config.llm, provider.id, models]);
  const activeAsrId = activeAsrModelId(config);

  const isModelDownloaded = (m: RegistryModel) => m.type === "online" || downloaded.includes(m.id);
  const isDownloading = (id: string) => downloadProgress[id]?.status === "downloading";

  /* ---------- actions ---------- */

  /** The provider's online model list; undefined when it could not be read. */
  const loadModels = async (capability: CapabilityKind): Promise<RemoteModel[] | undefined> => {
    const result =
      capability === "llm" ? await listLlmModels(provider.id) : await listAsrModels(provider.id);
    if ("selectionCleared" in result && result.selectionCleared) await refresh();
    return Array.isArray(result.data) ? result.data.filter((m) => typeof m.id === "string") : [];
  };

  const fetchModels = async (capability: CapabilityKind) => {
    const sequence = ++modelFetchSequence.current;
    setFetchingModels(true);
    try {
      const list = await loadModels(capability);
      if (sequence !== modelFetchSequence.current) return;
      setRemoteModels(list ?? []);
    } catch (error) {
      if (sequence === modelFetchSequence.current) showToast(errText(error), "error");
    } finally {
      if (sequence === modelFetchSequence.current) setFetchingModels(false);
    }
  };

  /**
   * What the provider's model catalog says about the automatic reasoning step
   * of `requestId`. Only OpenRouter describes reasoning; undefined means a
   * detection request has to answer.
   */
  const catalogStep = async (requestId: string): Promise<AutoReasoningDecision | undefined> => {
    if (provider.id !== "openrouter") return undefined;
    const list =
      remoteModels.length > 0 ? remoteModels : await loadModels("llm").catch(() => undefined);
    return catalogAutoStep(list?.find((model) => model.id === requestId)?.reasoning);
  };

  const removeProvider = async () => {
    setRemoveProviderOpen(false);
    if (await save((latest) => withoutProvider(latest, provider.id, providers, models))) onBack();
  };

  const removeAsrModel = async (model: RegistryModel) => {
    setModelModal(null);
    if (!model.custom && model.type !== "offline") {
      await save((latest) => withAsrModelVisible(latest, model.id, false, models));
      return;
    }
    try {
      if (model.custom) await removeAsrModelEntry(model.id);
      else await deleteModel(model.id);
    } catch (error) {
      showToast(errText(error), "error");
    }
    await Promise.all([refresh(), model.custom ? onRegistryChange() : onDownloadedChange()]);
  };

  /** Save the provider's LLM models as `change` makes them from the saved ones. */
  const changeLlmModels = (change: (views: LlmModelView[]) => LlmModelEntry[]) =>
    save((latest) =>
      withLlmModels(
        latest,
        provider.id,
        change(visibleLlmModels(asRecord(latest.llm), provider.id, models)),
        models,
      ),
    );

  /**
   * Have the backend record the automatic reasoning step a detection settled
   * on for a saved model; `undefined` clears it. Only the backend records
   * steps, so this is the settings page's one way to one. A failure is said
   * rather than thrown: the model works without its step.
   */
  const recordStep = async (
    entryId: string,
    modelId: string | undefined,
    step: AutoReasoningStep | undefined,
  ) => {
    try {
      await recordAutoReasoningStep(provider.id, entryId, modelId ?? null, step ?? null);
      await refresh();
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  /** Catalog additions still open the saved model's configuration. */
  const addAsrModelFlow = async (slug: string, displayName?: string) => {
    const cleanName = displayName?.trim() || slug;
    try {
      const result = await addAsrModel(provider.id, slug, cleanName);
      // The model is stored in config.yaml, so the config has to be reloaded
      // alongside the registry.
      const [updated] = await Promise.all([onRegistryChange(), refresh()]);
      const added = updated.find((m) => m.id === result.id);
      if (added) setModelModal({ kind: "asr", model: added });
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  const modelEntry =
    modelModal?.kind === "llm"
      ? (() => {
          const view = llmModels.find((v) => v.id === modelModal.entryId);
          return view ? { view, entry: toEntry(view) } : null;
        })()
      : null;
  // A save reloads the whole config before the edit comes back, which would
  // show the entry as it was saved for a moment. Until the reload carries the
  // edit, the modal works from the entry that was last submitted.
  const shownEntry =
    pendingEdit && pendingEdit.entry.id === modelEntry?.entry.id
      ? pendingEdit.entry
      : modelEntry?.entry;
  const newModelId = newModel?.id.trim() ?? "";
  const duplicateNewModelId = llmModels.some(
    (model) => model.id === newModelId || viewRequestId(model) === newModelId,
  );

  /* ---------- credential cards ---------- */

  const renderCredentialCard = (
    scope: "shared" | "asr" | "llm",
    fields: CredentialField[] | undefined,
  ) => {
    if (!fields || fields.length === 0) return null;
    const values =
      scope === "shared"
        ? sharedCredentialValues(config, provider.id)
        : scope === "llm"
          ? llmCredentialValues(config, provider.id)
          : asrCredentialValues(config, provider.id, models);

    // Doubao auth-mode aware visibility (legacy App ID/Token vs v2 API Key).
    const doubaoMode = provider.id === "bytedance" ? effectiveDoubaoAuthMode(values) : null;
    const doubaoHasLegacy = provider.id === "bytedance" && hasLegacyDoubaoCreds(values);
    const visibleFields = fields.filter((f) => {
      if (doubaoMode) {
        if (f.key === "auth_mode") return doubaoHasLegacy;
        if (f.key === "app_id" || f.key === "access_token") return doubaoMode === "legacy";
      }
      return true;
    });

    return (
      <Section aria-label={t("ui.models.credentials")}>
        <SectionContent>
          <SectionItemList>
            {visibleFields.map((field, index) => {
              const isDoubaoUrl =
                scope === "asr" && provider.id === "bytedance" && field.key === "url";
              const configuredUrl = String(values.url_base || values.url || "");
              const raw = isDoubaoUrl
                ? (configuredUrl || asrCredentialDefault(models, provider.id, "url")).replace(
                    /\/bigmodel_(async|nostream)\/?$/,
                    "",
                  )
                : String(
                    (scope === "asr" && provider.id === "qwen" && field.key === "url"
                      ? String(values.url ?? "").trim() ||
                        asrCredentialDefault(models, provider.id, "url")
                      : values[field.key]) ||
                      (scope === "llm" && field.key === "url"
                        ? provider.default_llm_url || ""
                        : ""),
                  );
              const placeholder =
                scope === "asr" && field.key === "url"
                  ? asrCredentialDefault(models, provider.id, "url")
                  : scope === "llm" && field.key === "url"
                    ? (provider.default_llm_url ?? "")
                    : undefined;
              // Doubao URL renders as the mode select via FIELD_META.
              const asrModel = models.find(
                (m) => m.provider === provider.id && m.category === "asr",
              );
              const meta = resolveFieldMeta(
                getFieldMeta(
                  field.key,
                  raw,
                  scope === "asr" && !isDoubaoUrl ? asrModel?.id : undefined,
                ),
                t,
              );
              if (field.type === "password") meta.type = "password";
              if (scope === "llm" && provider.id === "qwen" && field.key === "url") {
                meta.tooltip = t("field.qwen_llm_url.tooltip");
                meta.placeholder = provider.default_llm_url;
              } else if (scope === "llm" && field.key === "url") {
                meta.tooltip = t("field.llm_url.tooltip");
                meta.placeholder = provider.default_llm_url || "https://api.example.com/v1";
              }
              meta.placeholder = meta.placeholder ?? placeholder;
              const control = renderControl(meta, raw, (value) => {
                void save((latest) => {
                  if (scope === "shared")
                    return withSharedCredential(
                      latest,
                      provider.id,
                      field.key as "url" | "api_key",
                      String(value),
                    );
                  if (scope === "llm")
                    return withLlmCredential(
                      latest,
                      provider.id,
                      field.key as "url",
                      String(value),
                    );
                  if (isDoubaoUrl) return withDoubaoBaseUrl(latest, String(value));
                  return withAsrCredential(latest, provider.id, field.key, String(value), models);
                });
              });
              return (
                <SectionItem
                  key={field.key}
                  title={meta.label}
                  last={index === visibleFields.length - 1}
                  tooltip={meta.tooltip}
                  action={control}
                />
              );
            })}
          </SectionItemList>
        </SectionContent>
      </Section>
    );
  };

  /* ---------- model rows ---------- */

  const modelInfo = (model: RegistryModel) => {
    const capabilities = ["streaming", "hotwords", "punctuation", "itn"] as const;
    const labels = capabilities
      .filter((key) => model.capabilities?.[key])
      .map((key) => t(`ui.model.capability.${key}`));
    const languages = model.languages?.map((code) => languageName(code, i18n.language));
    if (!labels.length && !languages?.length) return null;
    return (
      <Tooltip
        label={t("ui.models.model_info")}
        content={
          <div className="space-y-1">
            {labels.length > 0 && <p>{labels.join(" · ")}</p>}
            {!!languages?.length && (
              <p>
                {t("ui.models.supported_languages")}: {languages.join(" · ")}
              </p>
            )}
          </div>
        }
      >
        <Info size={14} aria-hidden="true" />
      </Tooltip>
    );
  };

  const renderAsrRow = (model: RegistryModel) => {
    const { name } = localizedModelFields(model, i18n.language);
    const downloadedNow = isModelDownloaded(model);
    const progress = downloadProgress[model.id];
    const percent =
      typeof progress?.progress === "number"
        ? Math.max(0, Math.min(100, Math.round(progress.progress)))
        : 0;
    const canConfigure = model.type !== "offline" || downloadedNow;
    return (
      <div
        key={model.id}
        className="group relative flex min-h-11 items-center gap-2 border-b border-border-subtle px-3 py-2 last:border-b-0 hover:bg-fill-hover/40"
      >
        <button
          type="button"
          disabled={!canConfigure}
          aria-label={t("ui.models.configure_model", { model: name })}
          className="absolute inset-0 rounded-[inherit] focus-visible:ring-1 focus-visible:ring-accent-dim"
          onClick={() => setModelModal({ kind: "asr", model })}
        />
        <span className="pointer-events-none relative min-w-0 flex-1">
          <span className="flex flex-wrap items-center gap-1">
            <span className="font-semibold break-words">{name}</span>
            <span className="pointer-events-auto">{modelInfo(model)}</span>
          </span>
          {model.type === "offline" && (
            <span className="text-xs text-text-muted">
              {t(downloadedNow ? "ui.models.downloaded" : "ui.models.not_downloaded")}
              {model.file_size ? ` · ${model.file_size} MB` : ""}
            </span>
          )}
          {isDownloading(model.id) && (
            <span className="mt-1 block h-1 w-40 max-w-full overflow-hidden rounded-full bg-fill-track">
              <span
                className="block h-full bg-accent transition-[width]"
                style={{ width: `${percent}%` }}
              />
            </span>
          )}
        </span>
        {downloadedNow && activeAsrId === model.id && (
          <Badge variant="accent" size="xs" className="pointer-events-none relative shrink-0">
            {t("ui.models.current_badge")}
          </Badge>
        )}
        {canConfigure ? (
          <ChevronRight
            size={15}
            className="pointer-events-none relative shrink-0 text-text-muted"
          />
        ) : (
          <span className="relative" data-download-model={model.id}>
            <Button
              variant="accent"
              disabled={isDownloading(model.id)}
              className="focus:ring-2 focus:ring-accent"
              onClick={() => void downloadModel(model.id)}
            >
              {isDownloading(model.id) ? (
                <LoaderCircle size={14} className="animate-spin" />
              ) : (
                <CloudDownload size={14} />
              )}
              {t("ui.models.download")}
            </Button>
          </span>
        )}
      </div>
    );
  };

  const renderLlmRow = (view: (typeof llmModels)[number]) => {
    const displayName =
      view.name ??
      localizedModelFields(
        view.preset ?? {
          id: view.id,
          name: view.id,
          type: "online",
        },
        i18n.language,
      ).name;
    const isCurrent = currentLlm?.id === view.id;
    return (
      <SectionRow
        key={view.id}
        variant="compact"
        aria-label={t("ui.models.configure_model", { model: displayName })}
        className="border-b border-border-subtle last:border-b-0"
        onClick={() => setModelModal({ kind: "llm", entryId: view.id })}
      >
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-2">
            <span className="text-sm font-semibold text-text">{displayName}</span>
          </span>
        </span>
        {isCurrent && (
          <Badge variant="accent" size="xs">
            {t("ui.models.current_badge")}
          </Badge>
        )}
        <ChevronRight size={15} className="shrink-0 text-text-muted" />
      </SectionRow>
    );
  };

  const renderModelSection = (cap: CapabilityKind) => {
    if (cap === "asr") {
      return (
        <div className="space-y-2">
          <Section aria-label={t("ui.models.asr_models")}>
            <SectionRows>
              {asrModels.map(renderAsrRow)}
              {asrModels.length === 0 && (
                <p className="px-4 py-3 text-center text-sm text-text-muted">
                  {t("ui.models.no_models")}
                </p>
              )}
            </SectionRows>
          </Section>
          <div className="flex justify-start">
            <Button
              variant="ghost"
              onClick={() => {
                setAddModelOpen(true);
                // Catalog providers fetch the online list on open, matching
                // the LLM tab's add-model behavior.
                if (hasAsrCatalog) void fetchModels("asr");
              }}
            >
              <Plus size={14} />
              {t("ui.models.add_model")}
            </Button>
          </div>
        </div>
      );
    }
    return (
      <div className="space-y-2">
        <Section aria-label={t("ui.models.llm_models")}>
          <SectionRows>
            {llmModels.map(renderLlmRow)}
            {llmModels.length === 0 && (
              <p className="px-4 py-3 text-center text-sm text-text-muted">
                {t("ui.models.no_models")}
              </p>
            )}
          </SectionRows>
        </Section>
        <div className="flex justify-start">
          <Button
            variant="ghost"
            onClick={() => {
              setAddModelOpen(true);
              void fetchModels(tab);
            }}
          >
            <Plus size={14} />
            {t("ui.models.add_model")}
          </Button>
        </div>
      </div>
    );
  };

  const sharedFields = provider.credentials?.shared?.fields;
  const activeCapFields = provider.credentials?.[tab]?.fields;

  return (
    <section aria-label={providerName} className="space-y-3">
      <div className="flex items-center gap-2">
        {showTabs && (
          <SegmentedControl
            role="tablist"
            align="start"
            label={t("ui.models.capabilities")}
            value={tab}
            options={provider.capabilities.map((cap) => ({
              value: cap,
              label: t(cap === "asr" ? "ui.models.tab_asr" : "ui.models.tab_llm"),
            }))}
            onChange={(value) => switchTab(value as CapabilityKind)}
          />
        )}

        <div className="ml-auto flex shrink-0 items-center justify-end gap-2">
          {provider.docs_url && (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                const url = `${provider.docs_url}${provider.id === "bytedance" && tab === "llm" ? "#text-models" : ""}`;
                void openExternalUrl(url).catch(() => showToast(t("ui.nav.help_error"), "error"));
              }}
            >
              {t(
                provider.docs_url.startsWith("https://voicepaste.dev/")
                  ? "ui.models.setup_guide"
                  : "ui.models.get_api_key",
              )}
              <ExternalLink size={13} />
            </Button>
          )}
          <Button
            variant="ghost"
            size="icon"
            title={t("ui.models.remove_provider")}
            onClick={() => setRemoveProviderOpen(true)}
          >
            <Trash2 size={14} />
            <span className="sr-only">{t("ui.models.remove_provider")}</span>
          </Button>
        </div>
      </div>
      {renderCredentialCard("shared", sharedFields)}
      {activeCapFields && renderCredentialCard(tab, activeCapFields)}

      {hasAsr && (tab === "asr" || !showTabs) && renderModelSection("asr")}
      {baseModels.length > 0 && (tab === "asr" || !showTabs) && (
        <Section aria-label={t("ui.audio.base_models")}>
          <SectionHeader title={t("ui.audio.base_models")} />
          <SectionRows>{baseModels.map(renderAsrRow)}</SectionRows>
        </Section>
      )}
      {hasLlm && (tab === "llm" || !showTabs) && renderModelSection("llm")}

      {/* Modal */}
      {modelModal?.kind === "asr" && (
        <AsrModelConfigModal
          key={modelModal.model.id}
          model={modelModal.model}
          isCurrent={activeAsrId === modelModal.model.id}
          defaultDisabled={!isModelDownloaded(modelModal.model)}
          onSetDefault={
            modelModal.model.category === "asr"
              ? () => {
                  void saveAudio((audio) => ({ ...audio, provider: modelModal.model.id }));
                }
              : undefined
          }
          testTarget={
            modelModal.model.category === "asr"
              ? {
                  providerId: provider.id,
                  modelId: modelModal.model.id,
                  capability: "asr",
                  getConfig: () => testConfig.current,
                  showToast,
                  disabled: !isModelDownloaded(modelModal.model),
                }
              : undefined
          }
          onClose={() => setModelModal(null)}
          userConfig={(() => {
            const audio = asRecord(config.audio);
            const modelConfig = asRecord(audio[modelModal.model.id]);
            if (modelModal.model.id !== "doubao-streaming") return modelConfig;
            const credentials = asRecord(asRecord(audio.credentials).bytedance);
            const url = String(
              credentials.url_base
                ? modelConfig.url || credentials.url || ""
                : credentials.url || modelConfig.url || "",
            );
            return {
              ...modelConfig,
              ...(url
                ? {
                    url: url.endsWith("/bigmodel_nostream")
                      ? "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_nostream"
                      : "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async",
                  }
                : {}),
            };
          })()}
          asrDefaults={asrDefaults}
          onConfigChange={(modelId, patch) => {
            if (modelModal.model.category === "vad") {
              void saveAudio((audio) => {
                const defaults = asRecord(audio.asr_defaults);
                const vad = { ...asRecord(defaults.vad), ...asRecord(patch.vad) };
                return { ...audio, asr_defaults: { ...defaults, vad } };
              });
              return;
            }
            void saveAudio((audio) => {
              if (modelId === "doubao-streaming" && typeof patch.url === "string") {
                const credentials = asRecord(audio.credentials);
                const bytedance = { ...asRecord(credentials.bytedance) };
                const legacyUrl = bytedance.url || asRecord(audio[modelId]).url;
                if (!bytedance.url_base && typeof legacyUrl === "string") {
                  bytedance.url_base = legacyUrl.replace(/\/bigmodel_(async|nostream)\/?$/, "");
                }
                delete bytedance.url;
                audio.credentials = { ...credentials, bytedance };
              }
              const current = asRecord(audio[modelId]);
              const next = isQwenModel(modelId) ? normalizeQwenSettings(current) : { ...current };
              for (const [key, value] of Object.entries(patch)) {
                if (isNested(value) && isRecordValue(next[key])) {
                  next[key] = { ...(next[key] as Config), ...(value as Config) };
                } else {
                  next[key] = value;
                }
              }
              return { ...audio, [modelId]: next };
            });
          }}
          onReset={(modelId) => {
            void saveAudio((audio) => {
              if (modelModal.model.category === "vad") {
                const defaults = { ...asRecord(audio.asr_defaults) };
                delete defaults.vad;
                return { ...audio, asr_defaults: defaults };
              }
              delete audio[modelId];
              return audio;
            });
          }}
          onRemove={(model) => void removeAsrModel(model)}
          removeLabel={
            modelModal.model.type === "offline"
              ? t("ui.models.delete_files")
              : t("ui.models.remove_model")
          }
        />
      )}
      {modelEntry && shownEntry && (
        <LlmModelConfigModal
          key={modelEntry.entry.id}
          entry={shownEntry}
          providerId={provider.id}
          showReasoning={provider.id !== "custom_openai"}
          autoReasoningStep={modelEntry.view.autoReasoningStep}
          catalogStep={catalogStep}
          detectOnOpen={modelModal?.kind === "llm" && modelModal.detect === true}
          showToast={showToast}
          onModelIdHelp={() => showToast(t("ui.models.model_id_description"), "success")}
          isCurrent={currentLlm?.id === modelEntry.entry.id}
          onSetDefault={() =>
            void save((latest) => withDefaultLlmModel(latest, provider.id, modelEntry.entry.id))
          }
          testTarget={{
            providerId: provider.id,
            modelId: modelEntry.entry.id,
            capability: "llm",
            getConfig: () => testConfig.current,
            showToast,
          }}
          presetName={
            modelEntry.view.preset
              ? localizedModelFields(modelEntry.view.preset, i18n.language).name
              : undefined
          }
          // What the entry asks for when it has no request string of its own: a
          // dialog that clears the field looks this one up, not the old value.
          requestDefault={viewBaseRequestId(modelEntry.view)}
          isCustom={!modelEntry.view.preset}
          onClose={() => setModelModal(null)}
          onRecordStep={(modelId, step) => recordStep(modelEntry.entry.id, modelId, step)}
          onChange={(entry) => {
            const seq = ++edits.current;
            setPendingEdit({ entry, seq });
            return changeLlmModels((views) =>
              views.map((v) => (v.id === entry.id ? entry : toEntry(v))),
            ).then((saved) => {
              // A later edit may have replaced it; that one is still being saved.
              setPendingEdit((current) => (current?.seq === seq ? null : current));
              return saved;
            });
          }}
          onRemove={() => {
            setModelModal(null);
            void changeLlmModels((views) =>
              views.filter((v) => v.id !== modelEntry.entry.id).map(toEntry),
            );
          }}
        />
      )}
      {newModel && (
        <LlmModelConfigModal
          entry={newModel}
          requestDefault=""
          isCustom
          isNew
          duplicate={duplicateNewModelId}
          providerId={provider.id}
          showReasoning={provider.id !== "custom_openai"}
          catalogStep={catalogStep}
          showToast={showToast}
          saving={savingModel}
          testTarget={{
            providerId: provider.id,
            modelId: newModelId,
            capability: "llm",
            disabled: savingModel || !newModelId || duplicateNewModelId,
            getConfig: () =>
              withLlmModels(
                testConfig.current,
                provider.id,
                [...llmModels.map(toEntry), { ...newModel, id: newModelId }],
                models,
              ),
            showToast,
          }}
          onClose={() => {
            if (!savingModel) setNewModel(null);
          }}
          onChange={setNewModel}
          onAdd={async (added, useModel, step) => {
            if (savingModel) return;
            setSavingModel(true);
            try {
              const saved = await save((latest) => {
                const next = withLlmModels(
                  latest,
                  provider.id,
                  [
                    ...visibleLlmModels(asRecord(latest.llm), provider.id, models).map(toEntry),
                    added,
                  ],
                  models,
                );
                return useModel ? withDefaultLlmModel(next, provider.id, added.id) : next;
              });
              // The model is saved now, so the step found for it can be recorded.
              if (saved && step) await recordStep(added.id, added.model_id, step);
              if (saved) setNewModel(null);
            } finally {
              setSavingModel(false);
            }
          }}
        />
      )}

      {newAsrModel && (
        <Modal
          open
          onClose={() => {
            if (!savingModel) setNewAsrModel(null);
          }}
          title={t("ui.models.add_model_custom")}
          footer={
            <ModelAddActions
              disabled={savingModel || !newAsrModel.slug.trim()}
              onAdd={(useModel) => {
                const slug = newAsrModel.slug.trim();
                if (asrModels.some((model) => asrModelSlug(model) === slug)) {
                  showToast(t("ui.models.duplicate_model"), "error");
                  return;
                }
                const language = newAsrModel.language.trim() || undefined;
                const temperature = newAsrModel.temperature.trim()
                  ? Number(newAsrModel.temperature)
                  : undefined;
                setSavingModel(true);
                void addAsrModel(provider.id, slug, newAsrModel.name.trim() || slug, {
                  useModel,
                  language,
                  temperature,
                })
                  .then(async () => {
                    await Promise.all([onRegistryChange(), refresh()]);
                    setNewAsrModel(null);
                  })
                  .catch((error) => showToast(errText(error), "error"))
                  .finally(() => setSavingModel(false));
              }}
            />
          }
        >
          <SectionItemList>
            <SectionItem
              title={t("ui.models.model_id")}
              action={
                <Input
                  aria-label={t("ui.models.model_id")}
                  className="w-full"
                  placeholder="openai/whisper-large-v3"
                  value={newAsrModel.slug}
                  onChange={(slug) => setNewAsrModel({ ...newAsrModel, slug })}
                />
              }
            />
            <SectionItem
              title={t("ui.models.model_name")}
              action={
                <Input
                  aria-label={t("ui.models.model_name")}
                  className="w-full"
                  value={newAsrModel.name}
                  onChange={(name) => setNewAsrModel({ ...newAsrModel, name })}
                />
              }
            />
            <SectionItem
              title={t("field.language")}
              tooltip={t("ui.models.openrouter_language_hint")}
              action={
                <Input
                  aria-label={t("field.language")}
                  className="w-full"
                  value={newAsrModel.language}
                  onChange={(language) => setNewAsrModel({ ...newAsrModel, language })}
                />
              }
            />
            <SectionItem
              title={t("field.temperature")}
              action={
                <Input
                  aria-label={t("field.temperature")}
                  className="w-full"
                  type="number"
                  min={0}
                  max={1}
                  step={0.1}
                  placeholder="0"
                  value={newAsrModel.temperature}
                  onChange={(temperature) => setNewAsrModel({ ...newAsrModel, temperature })}
                />
              }
            />
          </SectionItemList>
        </Modal>
      )}

      {/* Add model */}
      <AddModelModal
        open={addModelOpen}
        onClose={() => setAddModelOpen(false)}
        hiddenPresets={tab === "asr" ? hiddenAsrPresets : hiddenLlmPresets}
        allowCustom={tab === "llm" || (tab === "asr" && hasAsrCatalog)}
        remoteModels={
          tab === "llm"
            ? remoteModels.filter((m) => !llmModels.some((v) => viewRequestId(v) === m.id))
            : remoteModels.filter((m) => !asrModels.some((v) => asrModelSlug(v) === m.id))
        }
        fetching={fetchingModels}
        onFetch={
          tab === "llm" || (tab === "asr" && hasAsrCatalog)
            ? () => void fetchModels(tab)
            : undefined
        }
        onCreateCustom={() => {
          if (tab === "asr") setNewAsrModel({ slug: "", name: "", language: "", temperature: "" });
          else setNewModel({ id: "", name: "" });
        }}
        onRestorePreset={(modelId) => {
          if (tab === "asr") {
            void save((latest) => withAsrModelVisible(latest, modelId, true, models)).then(
              (success) => {
                const model = models.find((entry) => entry.id === modelId);
                if (success && model) setModelModal({ kind: "asr", model });
              },
            );
          } else {
            void changeLlmModels((views) => [...views.map(toEntry), { id: modelId }]).then(
              (success) => {
                if (success) setModelModal({ kind: "llm", entryId: modelId });
              },
            );
          }
        }}
        onAddCustom={(id, name) => {
          if (tab === "asr") {
            void addAsrModelFlow(id, name);
            return;
          }
          if (llmModels.some((model) => viewRequestId(model) === id)) return;
          // The catalog may already say where the automatic reasoning starts.
          const decided =
            provider.id === "openrouter"
              ? catalogAutoStep(remoteModels.find((model) => model.id === id)?.reasoning)
              : undefined;
          void changeLlmModels((views) => [...views.map(toEntry), { id, name }]).then(
            async (success) => {
              if (!success) return;
              if (decided && decided !== "none") await recordStep(id, undefined, decided);
              setModelModal({ kind: "llm", entryId: id, detect: decided === undefined });
            },
          );
        }}
      />

      {/* Remove provider confirm */}
      <Modal
        open={removeProviderOpen}
        onClose={() => setRemoveProviderOpen(false)}
        title={t("ui.models.remove_provider")}
      >
        <p className="text-sm text-text-dim">
          {t("ui.models.remove_provider_confirm", { provider: providerName })}
        </p>
        <div className="mt-4 flex justify-end gap-2">
          <Button variant="accent" onClick={() => void removeProvider()}>
            <Trash2 size={14} />
            {t("ui.models.remove_provider")}
          </Button>
        </div>
      </Modal>

      <Toast toast={toast} />
    </section>
  );
}

function toEntry(v: {
  id: string;
  name?: string;
  modelIdOverride?: string;
  params?: LlmModelEntry["params"];
}): LlmModelEntry {
  return { id: v.id, name: v.name, model_id: v.modelIdOverride, params: v.params };
}

/** Upstream model slug of an ASR registry entry (`default_config.model`). */
function asrModelSlug(model: RegistryModel): string {
  const slug = model.default_config?.model;
  return typeof slug === "string" ? slug : "";
}

function isNested(value: unknown): boolean {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

function isRecordValue(value: unknown): value is Config {
  return !!value && typeof value === "object" && !Array.isArray(value);
}
