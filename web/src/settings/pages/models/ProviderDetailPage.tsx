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
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { errText } from "@/i18n/errText";
import {
  deleteLocalAsrModel,
  deleteModel,
  downloadModel,
  listAsrModels,
  listLlmModels,
  type ModelDownloadProgress,
  openExternalUrl,
  recordAutoReasoningStep,
  type SaveConfigResult,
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
  localizedModelFields,
  resolveFieldMeta,
} from "@/settings/lib/model";
import {
  activeAsrSelection,
  activeLlmSelection,
  asRecord,
  asrModelViews,
  asrRequestModel,
  type CatalogSource,
  type CredentialScope,
  capabilityUrl,
  catalogAutoStep,
  catalogSource,
  credentialDefault,
  credentialFields,
  credentialValues,
  customModelId,
  isCredentialRevision,
  llmModelViews,
  localizedProviderFields,
  type ModelSelection,
  modelRevision,
  openRouterAsrModel,
  sameCatalogSource,
  toModelEntry,
  viewBaseRequestId,
  viewRequestId,
  withActiveSelection,
  withAddedModel,
  withCredential,
  withLlmEntryEdit,
  withLlmEntryReset,
  withModelParams,
  withModelRequestModel,
  withoutProvider,
  withRemovedModel,
} from "@/settings/lib/providers";
import { useSettings } from "@/settings/SettingsProvider";
import type {
  AutoReasoningStep,
  CapabilityKind,
  CatalogReasoningResult,
  CredentialField,
  LlmModelEntry,
  LlmModelListSource,
  ModelEntry,
  ReasoningStepContext,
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

function listingSourceMatches(
  local: CatalogSource,
  remote: LlmModelListSource | undefined,
): boolean {
  if (!remote) return true;
  if (typeof remote.url === "string" && remote.url !== local.url) return false;
  if (
    typeof remote.credentialRevision === "number" &&
    local.credentialRevision !== undefined &&
    remote.credentialRevision !== local.credentialRevision
  ) {
    return false;
  }
  return true;
}

export function ProviderDetailPage({
  provider,
  models,
  asrDefaults,
  downloaded,
  downloadProgress,
  onDownloadedChange,
  onRegistryChange,
  onBack,
}: ProviderDetailPageProps) {
  const { t, i18n } = useTranslation();
  const { settings, refresh, replaceConfig, runConfigCommand } = useSettings();
  const { toast, showToast } = useToast();

  const config = (settings?.parsedConfig || {}) as Config;
  const testConfig = useRef(config);
  const sourceConfig = useRef(config);
  if (sourceConfig.current !== config) {
    sourceConfig.current = config;
    testConfig.current = config;
  }
  const liveRef = useRef({ config, settings });
  liveRef.current = { config, settings };
  const [tab, setTab] = useState<CapabilityKind>(provider.capabilities[0] ?? "asr");
  /** Switch capability tab; a catalog fetched for one tab must not leak into
   * the other tab's picker, so drop it on switch. */
  const switchTab = (next: CapabilityKind) => {
    setTab(next);
    setRemoteModels([]);
    setRemoteModelsSource(undefined);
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
  const [remoteModelsSource, setRemoteModelsSource] = useState<
    | {
        capability: CapabilityKind;
        source: CatalogSource;
        credentialRevision?: number;
      }
    | undefined
  >(undefined);
  const [fetchingModels, setFetchingModels] = useState(false);
  const modelFetchSequence = useRef(0);

  const currentSourceFor = (capability: CapabilityKind) =>
    catalogSource(liveRef.current.config, provider, capability, liveRef.current.settings?.runtime);
  const sourceKeyFor = (capability: CapabilityKind) => {
    const source = currentSourceFor(capability);
    return [capability, source.url, source.keyFingerprint, source.credentialRevision ?? ""].join(
      "\n",
    );
  };
  const currentSourceKey = sourceKeyFor(tab);
  // A URL or key change invalidates both cached models and requests still in
  // flight for the old source.
  useEffect(() => {
    if (!currentSourceKey) return;
    modelFetchSequence.current += 1;
    setFetchingModels(false);
    setRemoteModels([]);
    setRemoteModelsSource(undefined);
  }, [currentSourceKey]);
  const remoteModelsCurrent = useMemo(() => {
    if (!remoteModelsSource) return [];
    const current = catalogSource(
      config,
      provider,
      remoteModelsSource.capability,
      settings?.runtime,
    );
    return sameCatalogSource(remoteModelsSource.source, current) ? remoteModels : [];
  }, [config, provider, remoteModels, remoteModelsSource, settings?.runtime]);

  /**
   * Save the whole config as `build` makes it from the latest loaded one: a
   * removal cannot go through `scheduleSave`'s deep merge. The saves queue,
   * so an edit made while another is still being saved is built on that one
   * and not on a screen that has not caught up yet.
   */
  const save = useCallback(
    (build: (latest: Config) => Config): Promise<SaveConfigResult | null> => {
      // A test or "use model" asked for at once works from the edit, before
      // the save brings the config back.
      testConfig.current = build(testConfig.current);
      return replaceConfig(build).then(
        (result) => result ?? {},
        (error) => {
          showToast(errText(error), "error");
          return null;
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

  const asrViews = useMemo(
    () => asrModelViews(config, provider.id, models),
    [config, provider.id, models],
  );
  const hiddenAsrPresets = useMemo(() => {
    const shown = new Set(asrViews.map((view) => view.model.id));
    return models.filter(
      (m) =>
        m.provider === provider.id && m.category === "asr" && m.custom !== true && !shown.has(m.id),
    );
  }, [models, provider.id, asrViews]);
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
    () => llmModelViews(config, provider.id, models),
    [config, provider.id, models],
  );
  const hiddenLlmPresets = useMemo(() => {
    const shown = new Set(llmModels.map((view) => view.id));
    return models.filter(
      (m) =>
        m.provider === provider.id && m.category === "llm" && m.custom !== true && !shown.has(m.id),
    );
  }, [models, provider.id, llmModels]);
  const activeLlm = activeLlmSelection(config);
  const currentLlm = useMemo(() => {
    if (activeLlm?.provider !== provider.id) return null;
    return llmModels.find((view) => view.id === activeLlm.model_id) ?? null;
  }, [activeLlm, llmModels, provider.id]);
  const activeAsr = activeAsrSelection(config);
  const isAsrCurrent = (modelId: string) =>
    activeAsr?.provider === provider.id && activeAsr.model_id === modelId;

  const isModelDownloaded = (m: RegistryModel) => m.type === "online" || downloaded.includes(m.id);
  const isDownloading = (id: string) => downloadProgress[id]?.status === "downloading";

  /* ---------- actions ---------- */

  /** The provider's online model list and the source it was requested from. */
  const loadModels = async (
    capability: CapabilityKind,
  ): Promise<
    { models: RemoteModel[]; source: CatalogSource; credentialRevision?: number } | undefined
  > => {
    const source = currentSourceFor(capability);
    const result =
      capability === "llm" ? await listLlmModels(provider.id) : await listAsrModels(provider.id);
    if ("selectionCleared" in result && result.selectionCleared) await refresh();
    let credentialRevision: number | undefined;
    if (capability === "llm") {
      const remoteSource = (result as { source?: LlmModelListSource }).source;
      if (!listingSourceMatches(source, remoteSource)) return undefined;
      if (typeof remoteSource?.credentialRevision === "number") {
        credentialRevision = remoteSource.credentialRevision;
      }
    }
    if (!sameCatalogSource(source, currentSourceFor(capability))) return undefined;
    return {
      models: Array.isArray(result.data) ? result.data.filter((m) => typeof m.id === "string") : [],
      source,
      ...(capability === "llm" ? { credentialRevision } : {}),
    };
  };

  const fetchModels = async (capability: CapabilityKind) => {
    const sequence = ++modelFetchSequence.current;
    const requestSource = currentSourceFor(capability);
    setFetchingModels(true);
    try {
      const loaded = await loadModels(capability);
      if (sequence !== modelFetchSequence.current) return;
      if (!loaded || !sameCatalogSource(loaded.source, currentSourceFor(capability))) {
        setRemoteModels([]);
        setRemoteModelsSource(undefined);
        return;
      }
      setRemoteModels(loaded.models);
      setRemoteModelsSource({
        capability,
        source: loaded.source,
        credentialRevision: loaded.credentialRevision,
      });
    } catch (error) {
      if (
        sequence === modelFetchSequence.current &&
        sameCatalogSource(requestSource, currentSourceFor(capability))
      ) {
        showToast(errText(error), "error");
      }
    } finally {
      if (sequence === modelFetchSequence.current) setFetchingModels(false);
    }
  };

  /**
   * What the provider's model catalog says about the automatic reasoning step
   * of `requestId`. Only OpenRouter describes reasoning; undefined means a
   * detection request has to answer.
   */
  const catalogStep = async (requestId: string): Promise<CatalogReasoningResult | undefined> => {
    if (provider.id !== "openrouter") return undefined;
    const source = currentSourceFor("llm");
    const cached =
      remoteModelsSource?.capability === "llm" &&
      sameCatalogSource(remoteModelsSource.source, source)
        ? {
            models: remoteModelsCurrent,
            credentialRevision: remoteModelsSource.credentialRevision,
          }
        : undefined;
    let list = cached && cached.models.length > 0 ? cached : undefined;
    if (!list) {
      const loaded = await loadModels("llm").catch(() => undefined);
      if (loaded) {
        list = {
          models: loaded.models,
          credentialRevision: loaded.credentialRevision,
        };
      }
    }
    const decision = catalogAutoStep(
      list?.models.find((model) => model.id === requestId)?.reasoning,
    );
    if (decision === undefined) return undefined;
    return { step: decision, credentialRevision: list?.credentialRevision };
  };

  const removeProvider = async () => {
    setRemoveProviderOpen(false);
    if (await save((latest) => withoutProvider(latest, provider.id))) onBack();
  };

  const removeAsrModel = async (model: RegistryModel) => {
    setModelModal(null);
    if (model.category !== "asr") {
      // Base models are shared files, not ASR entries: delete their files.
      try {
        await deleteModel(model.id);
      } catch (error) {
        showToast(errText(error), "error");
        return;
      }
      await onDownloadedChange();
      return;
    }
    if (model.type === "offline") {
      // The backend moves the files aside, removes the entry and selection,
      // and drops the files only once the config is saved. It runs in the
      // settings queue so a whole-config save cannot overtake it with an old
      // snapshot, and the queue rereads the config before the next edit.
      try {
        await runConfigCommand(() => deleteLocalAsrModel(provider.id, model.id));
      } catch (error) {
        showToast(errText(error), "error");
        return;
      }
      await onDownloadedChange();
      return;
    }
    const saved = await save((latest) => withRemovedModel(latest, provider.id, "asr", model.id));
    if (saved && (model.custom === true || model.engine === "openrouter")) onRegistryChange();
  };

  /**
   * Have the backend record the automatic reasoning step a detection settled
   * on for a saved model; `undefined` clears it. Only the backend records
   * steps, and only with the request context that found the step. A failure
   * is said rather than thrown: the model works without its step.
   */
  const recordStep = async (
    entryId: string,
    modelId: string | undefined,
    step: AutoReasoningStep | undefined,
    context: ReasoningStepContext | undefined,
  ) => {
    if (!context?.baseUrl?.trim() || context.revision === undefined) return;
    if (context.fromCatalog && !isCredentialRevision(context.credentialRevision)) return;
    try {
      await recordAutoReasoningStep(provider.id, entryId, modelId ?? null, step ?? null, context);
      await refresh();
    } catch (error) {
      showToast(errText(error), "error");
    }
  };

  /**
   * Bind a step found before a just-added model existed to that model's saved
   * entry: its revision comes from the save, and the request's address must
   * still be the saved one.
   */
  const addedStepContext = (
    saved: SaveConfigResult,
    entryId: string,
    context: ReasoningStepContext | undefined,
    source?: CatalogSource,
  ): ReasoningStepContext | undefined => {
    if (!context?.baseUrl?.trim()) return undefined;
    const revision = modelRevision(saved.runtime, "llm", provider.id, entryId);
    if (revision === undefined) return undefined;
    const savedConfig = asRecord(saved.parsedConfig ?? testConfig.current);
    if (capabilityUrl(savedConfig, provider, "llm") !== context.baseUrl) return undefined;
    const savedSource = catalogSource(
      savedConfig,
      provider,
      "llm",
      saved.runtime ?? liveRef.current.settings?.runtime,
    );
    if (context.fromCatalog) {
      if (
        !isCredentialRevision(context.credentialRevision) ||
        savedSource.credentialRevision !== context.credentialRevision
      ) {
        return undefined;
      }
    }
    if (source && !sameCatalogSource(source, savedSource)) return undefined;
    return { ...context, revision };
  };

  /** Add an ASR entry; resolves to the reloaded registry, or undefined on failure. */
  const addAsrEntry = async (
    entry: ModelEntry<Config>,
    useModel: boolean,
  ): Promise<RegistryModel[] | undefined> => {
    const saved = await save((latest) => {
      const next = withAddedModel(latest, provider.id, "asr", entry);
      return useModel
        ? withActiveSelection(next, "asr", { provider: provider.id, model_id: entry.id })
        : next;
    });
    if (!saved) return undefined;
    return await onRegistryChange();
  };

  /** Catalog additions open the saved model's configuration. */
  const addAsrModelFlow = async (slug: string, displayName?: string) => {
    const trimmed = slug.trim();
    if (!trimmed) return;
    const id = customModelId(trimmed);
    if (asrViews.some((view) => view.model.id === id || asrRequestModel(view.model) === trimmed)) {
      showToast(t("ui.models.duplicate_model"), "error");
      return;
    }
    const entry: ModelEntry<Config> = {
      id,
      name: displayName?.trim() || trimmed,
      request_model: trimmed,
    };
    const updated = await addAsrEntry(entry, false);
    if (!updated) return;
    const added = updated.find((m) => m.id === id && m.category === "asr");
    setModelModal({ kind: "asr", model: added ?? openRouterAsrModel(entry) });
  };

  const modelEntry =
    modelModal?.kind === "llm"
      ? (() => {
          const view = llmModels.find((v) => v.id === modelModal.entryId);
          return view ? { view, entry: toModelEntry(view) } : null;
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
  const asrView =
    modelModal?.kind === "asr"
      ? asrViews.find((view) => view.model.id === modelModal.model.id)
      : undefined;
  const asrModel = modelModal?.kind === "asr" ? (asrView?.model ?? modelModal.model) : null;

  /* ---------- credential cards ---------- */

  const renderCredentialCard = (scope: CredentialScope, fields: CredentialField[]) => {
    if (fields.length === 0) return null;
    const values = credentialValues(config, provider.id, scope);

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
              const stored =
                typeof values[field.key] === "string" ? (values[field.key] as string) : "";
              const fallback = credentialDefault(provider, scope, field.key);
              const raw =
                provider.id === "bytedance" && field.key === "auth_mode" && !stored
                  ? (doubaoMode ?? "")
                  : stored;
              const meta = resolveFieldMeta(getFieldMeta(field.key, raw), t);
              if (field.type === "password") meta.type = "password";
              if (provider.id === "qwen" && scope === "asr" && field.key === "url") {
                meta.tooltip = t("field.qwen_url.tooltip");
              } else if (scope === "llm" && field.key === "url") {
                meta.tooltip = t(
                  provider.id === "qwen" ? "field.qwen_llm_url.tooltip" : "field.llm_url.tooltip",
                );
              }
              if (field.key === "url") {
                const placeholder =
                  fallback ||
                  (scope === "llm" && provider.id !== "qwen"
                    ? "https://api.example.com/v1"
                    : meta.placeholder);
                if (placeholder) meta.placeholder = placeholder;
              } else if (fallback) {
                meta.placeholder = fallback;
              }
              const control = renderControl(meta, raw, (value) => {
                void save((latest) =>
                  withCredential(latest, provider.id, scope, field.key, String(value)),
                );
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
        {downloadedNow && isAsrCurrent(model.id) && (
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
              {asrViews.map(({ model }) => renderAsrRow(model))}
              {asrViews.length === 0 && (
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

  const sharedFields = credentialFields(provider, "shared");
  const activeCapFields = credentialFields(provider, tab);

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
      {renderCredentialCard(tab, activeCapFields)}

      {hasAsr && (tab === "asr" || !showTabs) && renderModelSection("asr")}
      {baseModels.length > 0 && (tab === "asr" || !showTabs) && (
        <Section aria-label={t("ui.audio.base_models")}>
          <SectionHeader title={t("ui.audio.base_models")} />
          <SectionRows>{baseModels.map(renderAsrRow)}</SectionRows>
        </Section>
      )}
      {hasLlm && (tab === "llm" || !showTabs) && renderModelSection("llm")}

      {/* Modal */}
      {modelModal?.kind === "asr" && asrModel && (
        <AsrModelConfigModal
          key={asrModel.id}
          model={asrModel}
          isCurrent={isAsrCurrent(asrModel.id)}
          defaultDisabled={!isModelDownloaded(asrModel)}
          onSetDefault={
            asrModel.category === "asr"
              ? () => {
                  void save((latest) =>
                    withActiveSelection(latest, "asr", {
                      provider: provider.id,
                      model_id: asrModel.id,
                    }),
                  );
                }
              : undefined
          }
          testTarget={
            asrModel.category === "asr"
              ? {
                  providerId: provider.id,
                  modelId: asrModel.id,
                  capability: "asr",
                  getConfig: () => testConfig.current,
                  showToast,
                  disabled: !isModelDownloaded(asrModel),
                }
              : undefined
          }
          onClose={() => setModelModal(null)}
          userConfig={asrView?.entry.params}
          requestModel={asrModel.request_model ?? ""}
          onRequestModelChange={
            asrModel.engine === "openrouter"
              ? (value) => {
                  void save((latest) =>
                    withModelRequestModel(latest, provider.id, "asr", asrModel.id, value),
                  );
                }
              : undefined
          }
          asrDefaults={asrDefaults}
          onConfigChange={(modelId, patch) => {
            if (asrModel.category === "vad") {
              void saveAudio((audio) => {
                const defaults = asRecord(audio.asr_defaults);
                const vad = { ...asRecord(defaults.vad), ...asRecord(patch.vad) };
                return { ...audio, asr_defaults: { ...defaults, vad } };
              });
              return;
            }
            void save((latest) => {
              const view = asrModelViews(latest, provider.id, models).find(
                (candidate) => candidate.model.id === modelId,
              );
              const current = asRecord(view?.entry.params);
              const next: Config = { ...current };
              for (const [key, value] of Object.entries(patch)) {
                if (isNested(value) && isRecordValue(next[key])) {
                  next[key] = { ...(next[key] as Config), ...(value as Config) };
                } else {
                  next[key] = value;
                }
              }
              return withModelParams(latest, provider.id, "asr", modelId, next);
            });
          }}
          onReset={(modelId) => {
            void save((latest) => {
              if (asrModel.category === "vad") {
                const audio = asRecord(clonePlain(asRecord(latest.audio)));
                const defaults = { ...asRecord(audio.asr_defaults) };
                delete defaults.vad;
                return { ...clonePlain(latest), audio: { ...audio, asr_defaults: defaults } };
              }
              return withModelParams(latest, provider.id, "asr", modelId, undefined);
            });
          }}
          onRemove={(model) => void removeAsrModel(model)}
          removeLabel={
            asrModel.type === "offline" ? t("ui.models.delete_files") : t("ui.models.remove_model")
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
          onSetDefault={() => {
            const selection: ModelSelection = {
              provider: provider.id,
              model_id: modelEntry.entry.id,
            };
            void save((latest) => withActiveSelection(latest, "llm", selection));
          }}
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
          onRecordStep={(modelId, step, context) =>
            recordStep(modelEntry.entry.id, modelId, step, context)
          }
          getRecordContext={(expected) => ({
            baseUrl: capabilityUrl(testConfig.current, provider, "llm"),
            expected,
            revision: modelRevision(
              liveRef.current.settings?.runtime,
              "llm",
              provider.id,
              modelEntry.entry.id,
            ),
          })}
          onChange={(entry) => {
            const seq = ++edits.current;
            setPendingEdit({ entry, seq });
            return save((latest) => withLlmEntryEdit(latest, provider.id, entry)).then((saved) => {
              // A later edit may have replaced it; that one is still being saved.
              setPendingEdit((current) => (current?.seq === seq ? null : current));
              return saved;
            });
          }}
          onReset={() => {
            const seq = ++edits.current;
            const entry: LlmModelEntry = { id: modelEntry.entry.id };
            if (modelEntry.entry.name !== undefined) entry.name = modelEntry.entry.name;
            setPendingEdit({ entry, seq });
            return save((latest) =>
              withLlmEntryReset(latest, provider.id, modelEntry.entry.id),
            ).then((saved) => {
              setPendingEdit((current) => (current?.seq === seq ? null : current));
              return saved;
            });
          }}
          onRemove={() => {
            setModelModal(null);
            void save((latest) =>
              withRemovedModel(latest, provider.id, "llm", modelEntry.entry.id),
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
              withAddedModel(testConfig.current, provider.id, "llm", {
                ...newModel,
                id: newModelId,
              }),
            showToast,
          }}
          onClose={() => {
            if (!savingModel) setNewModel(null);
          }}
          onChange={setNewModel}
          getRecordContext={(expected) => ({
            baseUrl: capabilityUrl(testConfig.current, provider, "llm"),
            expected,
          })}
          onAdd={async (added, useModel, step, context) => {
            if (savingModel) return;
            setSavingModel(true);
            try {
              const saved = await save((latest) => {
                const next = withAddedModel(latest, provider.id, "llm", added);
                return useModel
                  ? withActiveSelection(next, "llm", {
                      provider: provider.id,
                      model_id: added.id,
                    })
                  : next;
              });
              // The model is saved now, so the step found for it can be
              // recorded against the entry's new revision.
              if (saved && step) {
                await recordStep(
                  added.id,
                  added.request_model,
                  step,
                  addedStepContext(saved, added.id, context),
                );
              }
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
                if (!slug) return;
                const id = customModelId(slug);
                if (
                  asrViews.some(
                    (view) => view.model.id === id || asrRequestModel(view.model) === slug,
                  )
                ) {
                  showToast(t("ui.models.duplicate_model"), "error");
                  return;
                }
                const language = newAsrModel.language.trim();
                const temperature = newAsrModel.temperature.trim()
                  ? Number(newAsrModel.temperature)
                  : undefined;
                const params: Config = {};
                if (language) params.language = language;
                if (temperature !== undefined && Number.isFinite(temperature)) {
                  params.temperature = temperature;
                }
                const entry: ModelEntry<Config> = {
                  id,
                  name: newAsrModel.name.trim() || slug,
                  request_model: slug,
                  ...(Object.keys(params).length > 0 ? { params } : {}),
                };
                setSavingModel(true);
                void addAsrEntry(entry, useModel)
                  .then((updated) => {
                    if (updated) setNewAsrModel(null);
                  })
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
            ? remoteModelsCurrent.filter((m) => !llmModels.some((v) => viewRequestId(v) === m.id))
            : remoteModelsCurrent.filter(
                (m) => !asrViews.some((v) => asrRequestModel(v.model) === m.id.trim()),
              )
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
            const model = models.find((entry) => entry.id === modelId && entry.category === "asr");
            if (!model) return;
            void save((latest) => withAddedModel(latest, provider.id, "asr", { id: modelId })).then(
              (saved) => {
                if (saved) setModelModal({ kind: "asr", model });
              },
            );
          } else {
            void save((latest) => withAddedModel(latest, provider.id, "llm", { id: modelId })).then(
              (saved) => {
                if (saved) setModelModal({ kind: "llm", entryId: modelId });
              },
            );
          }
        }}
        onAddCustom={(id, name) => {
          if (tab === "asr") {
            void addAsrModelFlow(id, name);
            return;
          }
          if (llmModels.some((model) => model.id === id || viewRequestId(model) === id)) return;
          // The catalog may already say where the automatic reasoning starts.
          const decided =
            provider.id === "openrouter"
              ? catalogAutoStep(remoteModelsCurrent.find((model) => model.id === id)?.reasoning)
              : undefined;
          const source = currentSourceFor("llm");
          const catalogContext: ReasoningStepContext = {
            baseUrl: source.url,
            expected: undefined,
            fromCatalog: true,
            credentialRevision:
              remoteModelsSource?.capability === "llm" &&
              sameCatalogSource(remoteModelsSource.source, source)
                ? remoteModelsSource.credentialRevision
                : undefined,
          };
          void save((latest) => withAddedModel(latest, provider.id, "llm", { id, name })).then(
            async (saved) => {
              if (!saved) return;
              if (decided && decided !== "none") {
                await recordStep(
                  id,
                  undefined,
                  decided,
                  addedStepContext(saved, id, catalogContext, source),
                );
              }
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

function isNested(value: unknown): boolean {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

function isRecordValue(value: unknown): value is Config {
  return !!value && typeof value === "object" && !Array.isArray(value);
}
