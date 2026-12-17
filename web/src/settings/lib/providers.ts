/**
 * Provider-layer reads and patches over the raw config.yaml object (format 2).
 *
 * Pure functions only — the settings pages call them to derive what the UI
 * shows (providers, models, credentials, selections) and to build immutable
 * config patches. They mirror the backend resolution rules in
 * config/resolve.rs; changing one side means changing the other.
 */

import {
  type AutoReasoningDecision,
  type AutoReasoningStep,
  type CapabilityKind,
  type CredentialField,
  isAutoReasoningStep,
  isReasoningEffort,
  type LlmModelEntry,
  type LlmModelParams,
  type ModelEntry,
  type ReasoningEffort,
  type RegistryModel,
  type RegistryProvider,
} from "@/settings/types/models";

type Rec = Record<string, unknown>;

/** Where a provider field is stored in config.yaml. */
export type CredentialScope = "shared" | "asr" | "llm";

/** A selected model, as written under `active.asr` or `active.llm`. */
export interface ModelSelection {
  provider: string;
  model_id: string;
}

/** Localized provider display fields (mirrors localizedModelFields). */
export function localizedProviderFields(provider: RegistryProvider, locale: string) {
  const en = locale.startsWith("en");
  return {
    name: (!en && provider.name) || provider.name_en || provider.name,
  };
}

export function asRecord(value: unknown): Rec {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Rec) : {};
}

function cloneConfig(config: Rec): Rec {
  return JSON.parse(JSON.stringify(config)) as Rec;
}

function providerConfig(config: Rec, providerId: string): Rec {
  return asRecord(asRecord(config.providers)[providerId]);
}

function rawModelList(config: Rec, providerId: string, capability: CapabilityKind): unknown[] {
  const models = asRecord(providerConfig(config, providerId)[capability]).models;
  return Array.isArray(models) ? models : [];
}

function normalizeEntry(value: unknown): ModelEntry<Rec> | null {
  const rec = asRecord(value);
  const id = typeof rec.id === "string" ? rec.id : "";
  if (!id.trim()) return null;
  const params =
    rec.params && typeof rec.params === "object" && !Array.isArray(rec.params)
      ? (rec.params as Rec)
      : undefined;
  return {
    id,
    name: typeof rec.name === "string" ? rec.name : undefined,
    request_model: typeof rec.request_model === "string" ? rec.request_model : undefined,
    params,
  };
}

function cleanEntry(entry: ModelEntry): ModelEntry {
  const out: ModelEntry = { id: entry.id };
  if (typeof entry.name === "string") out.name = entry.name;
  if (typeof entry.request_model === "string") out.request_model = entry.request_model;
  if (entry.params && typeof entry.params === "object" && !Array.isArray(entry.params)) {
    if (Object.keys(entry.params as object).length > 0) out.params = entry.params;
  }
  return out;
}

/* ======================================================================
   Provider visibility (the keys of `providers`)
   ====================================================================== */

/** Provider ids stored in config.yaml, in config order. */
export function addedProviderIds(config: Rec): string[] {
  return Object.keys(asRecord(config.providers));
}

/** Providers present in the config, ordered as the registry lists them. */
export function visibleProviders(config: Rec, providers: RegistryProvider[]): RegistryProvider[] {
  const added = new Set(addedProviderIds(config));
  return providers.filter((provider) => added.has(provider.id));
}

/** Registry providers not yet added (AddProvider catalog entries). */
export function catalogProviders(config: Rec, providers: RegistryProvider[]): RegistryProvider[] {
  const added = new Set(addedProviderIds(config));
  return providers.filter((provider) => !added.has(provider.id));
}

/* ======================================================================
   Credential declarations and stored values
   ====================================================================== */

/** Credential fields the registry declares for one scope. */
export function credentialFields(
  provider: RegistryProvider,
  scope: CredentialScope,
): CredentialField[] {
  return provider.credentials?.[scope]?.fields ?? [];
}

/** Which scope declares `key` for a capability, if any. */
export function credentialScopeOf(
  provider: RegistryProvider,
  capability: CapabilityKind,
  key: string,
): CredentialScope | undefined {
  if (credentialFields(provider, "shared").some((field) => field.key === key)) return "shared";
  if (credentialFields(provider, capability).some((field) => field.key === key)) return capability;
  return undefined;
}

/** Credential values as stored, without applying catalog defaults. */
export function credentialValues(config: Rec, providerId: string, scope: CredentialScope): Rec {
  const provider = providerConfig(config, providerId);
  if (scope === "shared") return asRecord(provider.credentials);
  return asRecord(asRecord(provider[scope]).credentials);
}

/** The catalog default of a declared credential field. */
export function credentialDefault(
  provider: RegistryProvider,
  scope: CredentialScope,
  key: string,
): string {
  const field = credentialFields(provider, scope).find((candidate) => candidate.key === key);
  return typeof field?.default === "string" ? field.default : "";
}

/**
 * The base address a capability is called at, normalized the way the backend
 * spells it for requests: surrounding space and trailing slashes removed, a
 * blank stored value replaced by the catalog default.
 */
export function capabilityUrl(
  config: Rec,
  provider: RegistryProvider,
  capability: CapabilityKind,
): string {
  const scope = credentialScopeOf(provider, capability, "url");
  if (!scope) return "";
  const stored = credentialValues(config, provider.id, scope).url;
  const value =
    typeof stored === "string" && stored.trim() !== ""
      ? stored
      : credentialDefault(provider, scope, "url");
  return value.trim().replace(/\/+$/, "");
}

/** One credential value, falling back to the catalog default when blank. */
export function credentialValue(
  config: Rec,
  provider: RegistryProvider,
  capability: CapabilityKind,
  key: string,
): string {
  const scope = credentialScopeOf(provider, capability, key);
  if (!scope) return "";
  const stored = credentialValues(config, provider.id, scope)[key];
  return typeof stored === "string" && stored.trim() !== ""
    ? stored
    : credentialDefault(provider, scope, key);
}

/** Whether `value` is one opaque integer credential revision token. */
export function isCredentialRevision(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

/** One opaque token from the runtime credential source revisions. */
export function credentialRevision(
  runtime: unknown,
  capability: CapabilityKind,
  providerId: string,
): number | undefined {
  const revisions = asRecord(asRecord(runtime).credentialRevisions);
  const value = revisions[`${capability}:${providerId}`];
  return typeof value === "number" ? value : undefined;
}

function keyFingerprint(value: string): string {
  let hash = 2166136261;
  for (let index = 0; index < value.length; index += 1) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return `${(hash >>> 0).toString(16)}:${value.length}`;
}

/** The network source an online model list for `provider` is fetched from. */
export interface CatalogSource {
  url: string;
  keyFingerprint: string;
  credentialRevision?: number;
}

export function catalogSource(
  config: Rec,
  provider: RegistryProvider,
  capability: CapabilityKind,
  runtime: unknown,
): CatalogSource {
  return {
    url: capabilityUrl(config, provider, capability),
    keyFingerprint: keyFingerprint(credentialValue(config, provider, capability, "api_key")),
    credentialRevision: credentialRevision(runtime, capability, provider.id),
  };
}

export function sameCatalogSource(a: CatalogSource, b: CatalogSource): boolean {
  if (a.url !== b.url || a.keyFingerprint !== b.keyFingerprint) return false;
  if (
    a.credentialRevision !== undefined &&
    b.credentialRevision !== undefined &&
    a.credentialRevision !== b.credentialRevision
  ) {
    return false;
  }
  return true;
}

/** The lifecycle token of one model entry, from the runtime settings data. */
export function modelRevision(
  runtime: unknown,
  capability: CapabilityKind,
  providerId: string,
  entryId: string,
): number | undefined {
  const revisions = asRecord(asRecord(runtime).modelRevisions);
  const value = revisions[`${capability}:${providerId}:${entryId}`];
  return typeof value === "number" ? value : undefined;
}

/* ======================================================================
   ASR models
   ====================================================================== */

export interface AsrModelView {
  /** The user's entry as stored (id, optional name/request_model/params). */
  entry: ModelEntry<Rec>;
  /** The catalog model the entry runs, with the entry's name and request model applied. */
  model: RegistryModel;
}

/** OpenRouter slug → model id, mirroring asr/openrouter.rs custom_model_id. */
export function customModelId(slug: string): string {
  const sanitized = [...slug.trim().toLowerCase()]
    .map((c) =>
      (c >= "a" && c <= "z") || (c >= "0" && c <= "9") || c === "." || c === "-" ? c : "-",
    )
    .join("");
  return `openrouter-${sanitized.replace(/^-+|-+$/g, "")}`;
}

/** Catalog entry of an OpenRouter model the user defined, mirroring asr/openrouter.rs. */
export function openRouterAsrModel(entry: ModelEntry<Rec>): RegistryModel {
  const slug = entry.request_model?.trim() ?? "";
  const display = entry.name?.trim() || slug || entry.id;
  return {
    id: entry.id,
    provider: "openrouter",
    name: display,
    name_en: display,
    type: "online",
    category: "asr",
    engine: "openrouter",
    description: "一次性整段转写",
    description_en: "One-shot whole-clip transcription",
    capabilities: { streaming: false, hotwords: false, punctuation: true, itn: true },
    languages: [
      "zh",
      "yue",
      "en",
      "ja",
      "ko",
      "de",
      "es",
      "fr",
      "pt",
      "ru",
      "ar",
      "it",
      "nl",
      "pl",
      "tr",
      "vi",
      "th",
      "id",
      "hi",
    ],
    request_model: slug || undefined,
    default_config: { language: "", temperature: 0 },
    custom: true,
  };
}

/** The ASR entries of a provider, in config order, resolved against the catalog. */
export function asrModelViews(
  config: Rec,
  providerId: string,
  models: RegistryModel[],
): AsrModelView[] {
  const views: AsrModelView[] = [];
  for (const raw of rawModelList(config, providerId, "asr")) {
    const entry = normalizeEntry(raw);
    if (!entry) continue;
    const catalog =
      models.find(
        (model) =>
          model.id === entry.id && model.provider === providerId && model.category === "asr",
      ) ?? (providerId === "openrouter" ? openRouterAsrModel(entry) : undefined);
    if (!catalog) continue;
    const requestModel = entry.request_model?.trim() || catalog.request_model;
    const name = entry.name?.trim();
    const model: RegistryModel = {
      ...catalog,
      ...(requestModel !== undefined ? { request_model: requestModel } : {}),
      ...(name ? { name, name_en: name } : {}),
    };
    views.push({ entry, model });
  }
  return views;
}

/** All ASR entries across visible providers (default-model picker). */
export function allVisibleAsrModels(
  config: Rec,
  providers: RegistryProvider[],
  models: RegistryModel[],
): { provider: RegistryProvider; model: RegistryModel; entry: ModelEntry<Rec> }[] {
  return visibleProviders(config, providers).flatMap((provider) =>
    asrModelViews(config, provider.id, models).map(({ model, entry }) => ({
      provider,
      model,
      entry,
    })),
  );
}

export function selectableAsrModels(
  config: Rec,
  providers: RegistryProvider[],
  models: RegistryModel[],
  downloaded: string[],
) {
  return allVisibleAsrModels(config, providers, models).filter(
    ({ model }) => model.type === "online" || downloaded.includes(model.id),
  );
}

/** The upstream model slug an ASR view asks for. */
export function asrRequestModel(model: RegistryModel): string {
  return model.request_model?.trim() ?? "";
}

/* ======================================================================
   LLM models
   ====================================================================== */

/** LLM model view: registry preset or user-defined entry. */
export interface LlmModelView {
  id: string;
  name?: string;
  /** The model asked for upstream, when it is not the preset's default. */
  request_model?: string;
  params?: LlmModelParams;
  /**
   * Step the automatic mode starts from, recorded in
   * `params.auto_reasoning_effort`. Shown in automatic mode. The backend
   * alone records it, so `params` never carries it back.
   */
  autoReasoningStep?: AutoReasoningStep;
  /** Registry entry when this is a preset. */
  preset?: RegistryModel;
}

function normalizeParams(value: unknown): LlmModelParams | undefined {
  const raw = asRecord(value);
  const params: LlmModelParams = {};
  if (isReasoningEffort(raw.reasoning_effort)) params.reasoning_effort = raw.reasoning_effort;
  if (typeof raw.temperature === "number") params.temperature = raw.temperature;
  if (typeof raw.max_tokens === "number") params.max_tokens = raw.max_tokens;
  if (typeof raw.top_p === "number") params.top_p = raw.top_p;
  return Object.keys(params).length > 0 ? params : undefined;
}

/**
 * The params with `reasoning_effort` set to `tier`, or without it when `tier`
 * is undefined. The backend drops the recorded automatic step whenever the
 * tier changes, in either direction, and re-probes after a polish.
 */
export function withReasoningEffort(
  params: LlmModelParams | undefined,
  tier: ReasoningEffort | undefined,
): LlmModelParams | undefined {
  const next = { ...params };
  if (tier) next.reasoning_effort = tier;
  else delete next.reasoning_effort;
  return Object.keys(next).length > 0 ? next : undefined;
}

/**
 * What the automatic mode should start from, judged from a provider's model
 * catalog entry: "off" when the model allows it, else `low` when it can be
 * asked for, else no reasoning parameter. Undefined when the catalog says
 * nothing about the model, in which case a detection request has to answer the
 * question.
 */
export function catalogAutoStep(reasoning: unknown): AutoReasoningDecision | undefined {
  if (!reasoning || typeof reasoning !== "object") return undefined;
  const { mandatory, supported_efforts } = reasoning as {
    mandatory?: unknown;
    supported_efforts?: unknown;
  };
  // Whether "off" is possible is the least the catalog states for a model.
  if (typeof mandatory !== "boolean") return undefined;
  // OpenRouter lists the tiers a model can be asked for, highest first, and
  // leaves the field out when the model has none to choose. `null` says every
  // tier is accepted. A tier that is not on the list is not asked for.
  const efforts = Array.isArray(supported_efforts) ? supported_efforts : null;
  const offers = (tier: string) => supported_efforts === null || efforts?.includes(tier) === true;
  if (!mandatory && (supported_efforts === undefined || offers("none"))) return "none";
  return offers("low") ? "low" : "default";
}

/** Request model string a view falls back to when it has no override of its own. */
export function viewBaseRequestId(view: LlmModelView): string {
  return view.preset?.request_model?.trim() || view.id;
}

/** Request model string a view would send. */
export function viewRequestId(view: LlmModelView): string {
  return view.request_model?.trim() || viewBaseRequestId(view);
}

/** The stored entry that produces `view`. */
export function toModelEntry(view: LlmModelView): LlmModelEntry {
  const entry: LlmModelEntry = { id: view.id };
  if (view.name !== undefined) entry.name = view.name;
  if (view.request_model !== undefined) entry.request_model = view.request_model;
  if (view.params && Object.keys(view.params).length > 0) entry.params = view.params;
  return entry;
}

/** LLM models the user added to a provider, in config order. */
export function llmModelViews(
  config: Rec,
  providerId: string,
  models: RegistryModel[],
): LlmModelView[] {
  const presets = models.filter(
    (model) => model.provider === providerId && model.category === "llm",
  );
  const views: LlmModelView[] = [];
  for (const raw of rawModelList(config, providerId, "llm")) {
    const rec = asRecord(raw);
    const id = typeof rec.id === "string" ? rec.id : "";
    if (!id) continue;
    const params = asRecord(rec.params);
    views.push({
      id,
      name: typeof rec.name === "string" ? rec.name : undefined,
      request_model: typeof rec.request_model === "string" ? rec.request_model : undefined,
      params: normalizeParams(params),
      autoReasoningStep: isAutoReasoningStep(params.auto_reasoning_effort)
        ? params.auto_reasoning_effort
        : undefined,
      preset: presets.find((preset) => preset.id === id),
    });
  }
  return views;
}

/** All visible LLM models across visible providers (default-model picker). */
export function allVisibleLlmModels(
  config: Rec,
  providers: RegistryProvider[],
  models: RegistryModel[],
): { provider: RegistryProvider; model: LlmModelView }[] {
  return visibleProviders(config, providers).flatMap((provider) =>
    llmModelViews(config, provider.id, models).map((model) => ({ provider, model })),
  );
}

/* ======================================================================
   Selections (`active.asr` / `active.llm`)
   ====================================================================== */

function readSelection(value: unknown): ModelSelection | null {
  const rec = asRecord(value);
  return typeof rec.provider === "string" &&
    rec.provider &&
    typeof rec.model_id === "string" &&
    rec.model_id
    ? { provider: rec.provider, model_id: rec.model_id }
    : null;
}

export function activeAsrSelection(config: Rec): ModelSelection | null {
  return readSelection(asRecord(config.active).asr);
}

export function activeLlmSelection(config: Rec): ModelSelection | null {
  return readSelection(asRecord(config.active).llm);
}

export function isModelActive(
  config: Rec,
  capability: CapabilityKind,
  providerId: string,
  modelId: string,
): boolean {
  const selection = capability === "asr" ? activeAsrSelection(config) : activeLlmSelection(config);
  return selection?.provider === providerId && selection.model_id === modelId;
}

/* ======================================================================
   Config patches (immutable updates over the raw config object)
   ====================================================================== */

function ensureProvider(next: Rec, providerId: string): Rec {
  const providers = asRecord(next.providers);
  if (providers[providerId] === undefined || providers[providerId] === null) {
    providers[providerId] = {};
  }
  next.providers = providers;
  return asRecord(providers[providerId]);
}

function ensureCapability(provider: Rec, capability: CapabilityKind): Rec {
  if (provider[capability] === undefined || provider[capability] === null) {
    provider[capability] = {};
  }
  return asRecord(provider[capability]);
}

/** Add a provider to the config. Nothing else is initialized: its models start empty. */
export function withAddedProvider(config: Rec, providerId: string): Rec {
  const next = cloneConfig(config);
  ensureProvider(next, providerId);
  return next;
}

/**
 * Remove a provider: drop everything it owns and clear the selections that
 * point at it. Nothing is selected in its place.
 */
export function withoutProvider(config: Rec, providerId: string): Rec {
  const next = cloneConfig(config);
  const providers = asRecord(next.providers);
  delete providers[providerId];
  next.providers = providers;
  const active = { ...asRecord(next.active) };
  let activeChanged = false;
  for (const capability of ["asr", "llm"] as const) {
    const selection = readSelection(active[capability]);
    if (selection?.provider === providerId) {
      active[capability] = null;
      activeChanged = true;
    }
  }
  if (activeChanged) next.active = active;
  return next;
}

/** Write one credential field where the registry declares it. */
export function withCredential(
  config: Rec,
  providerId: string,
  scope: CredentialScope,
  key: string,
  value: string,
): Rec {
  const next = cloneConfig(config);
  const provider = ensureProvider(next, providerId);
  if (scope === "shared") {
    provider.credentials = { ...asRecord(provider.credentials), [key]: value };
  } else {
    const capability = ensureCapability(provider, scope);
    capability.credentials = { ...asRecord(capability.credentials), [key]: value };
  }
  return next;
}

/** Select a model for a capability, or clear the selection with null. */
export function withActiveSelection(
  config: Rec,
  capability: CapabilityKind,
  selection: ModelSelection | null,
): Rec {
  const next = cloneConfig(config);
  const active: Rec = { asr: null, llm: null, ...asRecord(next.active) };
  active[capability] = selection
    ? { provider: selection.provider, model_id: selection.model_id }
    : null;
  next.active = active;
  return next;
}

/** Append a model entry to a provider's capability, preserving order. */
export function withAddedModel(
  config: Rec,
  providerId: string,
  capability: CapabilityKind,
  entry: ModelEntry,
): Rec {
  const next = cloneConfig(config);
  const provider = ensureProvider(next, providerId);
  const block = ensureCapability(provider, capability);
  const models = Array.isArray(block.models) ? [...block.models] : [];
  models.push(cleanEntry(entry));
  block.models = models;
  return next;
}

/** Replace one model entry by id (appending when absent), preserving its position. */
export function withModelEntry(
  config: Rec,
  providerId: string,
  capability: CapabilityKind,
  entry: ModelEntry,
): Rec {
  const next = cloneConfig(config);
  const provider = ensureProvider(next, providerId);
  const block = ensureCapability(provider, capability);
  const models = Array.isArray(block.models) ? [...block.models] : [];
  const cleaned = cleanEntry(entry);
  const index = models.findIndex((raw) => asRecord(raw).id === entry.id);
  if (index === -1) models.push(cleaned);
  else models[index] = cleaned;
  block.models = models;
  return next;
}

const LLM_PARAM_KEYS = ["reasoning_effort", "temperature", "max_tokens", "top_p"] as const;

/**
 * Update one saved LLM model entry with only the fields the dialog edits,
 * leaving parameters this build does not know, and an explicit empty params
 * object, as they were.
 */
export function withLlmEntryEdit(config: Rec, providerId: string, entry: LlmModelEntry): Rec {
  const next = cloneConfig(config);
  const provider = asRecord(asRecord(next.providers)[providerId]);
  const block = asRecord(provider.llm);
  const models = Array.isArray(block.models) ? [...block.models] : [];
  const index = models.findIndex((raw) => asRecord(raw).id === entry.id);
  // A removed entry is not brought back by an edit that outlived it.
  if (index === -1) return next;
  const raw = asRecord(models[index]);
  const updated: Rec = { ...raw };
  const beforeName = typeof raw.name === "string" ? raw.name : undefined;
  if (entry.name !== beforeName) {
    if (entry.name !== undefined) updated.name = entry.name;
    else delete updated.name;
  }
  const beforeRequest = typeof raw.request_model === "string" ? raw.request_model : undefined;
  if (entry.request_model !== beforeRequest) {
    if (entry.request_model !== undefined) updated.request_model = entry.request_model;
    else delete updated.request_model;
  }
  const rawParams =
    raw.params && typeof raw.params === "object" && !Array.isArray(raw.params)
      ? { ...(raw.params as Rec) }
      : {};
  // The backend alone records the automatic step; the page never sends it.
  const hadAutoStep = "auto_reasoning_effort" in rawParams;
  if (hadAutoStep) delete rawParams.auto_reasoning_effort;
  const editedParams = asRecord(entry.params);
  const baseline = normalizeParams(rawParams) ?? {};
  let paramsEdited = false;
  for (const key of LLM_PARAM_KEYS) {
    const before = baseline[key];
    const after = editedParams[key];
    if (after !== before) {
      paramsEdited = true;
      if (after === undefined) delete rawParams[key];
      else rawParams[key] = after;
    }
  }
  if (paramsEdited || hadAutoStep) {
    if (Object.keys(rawParams).length > 0) updated.params = rawParams;
    else delete updated.params;
  }
  models[index] = updated;
  block.models = models;
  return next;
}

/** Clear the request model and all parameters of a saved LLM model entry, keeping its name. */
export function withLlmEntryReset(config: Rec, providerId: string, modelId: string): Rec {
  const next = cloneConfig(config);
  const provider = ensureProvider(next, providerId);
  const block = ensureCapability(provider, "llm");
  if (!Array.isArray(block.models)) return next;
  block.models = block.models.map((raw) => {
    const rec = asRecord(raw);
    if (rec.id !== modelId) return raw;
    const updated: Rec = { ...rec };
    delete updated.request_model;
    delete updated.params;
    return updated;
  });
  return next;
}

/** Set or clear the params of one model entry. */
export function withModelParams(
  config: Rec,
  providerId: string,
  capability: CapabilityKind,
  modelId: string,
  params: Rec | undefined,
): Rec {
  const next = cloneConfig(config);
  const provider = ensureProvider(next, providerId);
  const block = ensureCapability(provider, capability);
  if (!Array.isArray(block.models)) return next;
  block.models = block.models.map((raw) => {
    const rec = asRecord(raw);
    if (rec.id !== modelId) return raw;
    const updated = { ...rec };
    if (params && typeof params === "object" && Object.keys(params).length > 0) {
      updated.params = params;
    } else {
      delete updated.params;
    }
    return updated;
  });
  return next;
}

/** Set or clear the upstream request model of one model entry. */
export function withModelRequestModel(
  config: Rec,
  providerId: string,
  capability: CapabilityKind,
  modelId: string,
  requestModel: string | undefined,
): Rec {
  const next = cloneConfig(config);
  const provider = ensureProvider(next, providerId);
  const block = ensureCapability(provider, capability);
  if (!Array.isArray(block.models)) return next;
  const trimmed = requestModel?.trim() ?? "";
  block.models = block.models.map((raw) => {
    const rec = asRecord(raw);
    if (rec.id !== modelId) return raw;
    const updated = { ...rec };
    if (trimmed) updated.request_model = trimmed;
    else delete updated.request_model;
    return updated;
  });
  return next;
}

/**
 * Remove a model from a provider's capability: drop the entry (its params and
 * cache along with it) and clear the selection when it pointed at the model.
 */
export function withRemovedModel(
  config: Rec,
  providerId: string,
  capability: CapabilityKind,
  modelId: string,
): Rec {
  const next = cloneConfig(config);
  const provider = ensureProvider(next, providerId);
  const block = ensureCapability(provider, capability);
  if (Array.isArray(block.models)) {
    block.models = block.models.filter((raw) => asRecord(raw).id !== modelId);
  }
  if (isModelActive(next, capability, providerId, modelId)) {
    const active = { ...asRecord(next.active) };
    active[capability] = null;
    next.active = active;
  }
  return next;
}
