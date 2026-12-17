/** ASR/LLM model registry types (registry.json). */

export type ModelCategory = "asr" | "vad" | "punctuation" | "llm";

export interface RegistryModel {
  id: string;
  /** Owning provider id (see RegistryProvider.id). Absent in legacy data. */
  provider?: string;
  name: string;
  /** English fallbacks; rendered when the UI language is English. */
  name_en?: string;
  type: "online" | "offline";
  category?: ModelCategory;
  engine?: string;
  description?: string;
  description_en?: string;
  languages?: string[];
  mem_size?: number;
  file_size?: number;
  capabilities?: Record<string, boolean>;
  /** The model asked for upstream, when it differs from the entry id. */
  request_model?: string;
  default_config?: Record<string, unknown>;
  architecture?: string;
  streaming?: boolean;
  /** True for user-added entries (online catalog); only those can be deleted. */
  custom?: boolean;
}

/** Capability a provider offers. */
export type CapabilityKind = "asr" | "llm";

/** One credential input declared by the registry for a scope. */
export interface CredentialField {
  key: string;
  type?: "text" | "password";
  /** Value the provider falls back to when the field is unset or blank. */
  default?: string;
}

/** Credential fields for one scope. */
export interface CredentialSpec {
  fields: CredentialField[];
}

/** Provider entry: display metadata, capabilities and credential declarations. */
export interface RegistryProvider {
  id: string;
  name: string;
  name_en?: string;
  kind: "online" | "local";
  capabilities: CapabilityKind[];
  docs_url?: string;
  /** Scope-keyed declarations: shared (provider-wide) | asr | llm. */
  credentials?: Partial<Record<"shared" | "asr" | "llm", CredentialSpec>>;
}

/** Manual reasoning tier for a polishing model, weakest first. */
export const REASONING_EFFORTS = [
  "none",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
] as const;
export type ReasoningEffort = (typeof REASONING_EFFORTS)[number];

/**
 * Step the automatic reasoning mode works with besides "off": `low` asks for
 * the lowest tier, `on` for reasoning without a tier (SiliconFlow) and
 * `default` sends no reasoning parameter. Never a manual choice.
 */
export const AUTO_REASONING_STEPS = ["low", "on", "default"] as const;
export type AutoReasoningStep = (typeof AUTO_REASONING_STEPS)[number];

/** The step an automatic mode starts from: "off", or one of the steps above. */
export type AutoReasoningDecision = "none" | AutoReasoningStep;

export function isReasoningEffort(value: unknown): value is ReasoningEffort {
  return typeof value === "string" && (REASONING_EFFORTS as readonly string[]).includes(value);
}

export function isAutoReasoningStep(value: unknown): value is AutoReasoningStep {
  return typeof value === "string" && (AUTO_REASONING_STEPS as readonly string[]).includes(value);
}

/** The tier a manual entry names, ignoring surrounding space and letter case. */
export function parseReasoningEffort(text: string): ReasoningEffort | undefined {
  const value = text.trim().toLowerCase();
  return isReasoningEffort(value) ? value : undefined;
}

/** One entry of a provider's online model list. Only OpenRouter describes reasoning. */
export interface RemoteModel {
  id: string;
  name?: string;
  /** OpenRouter: `{ mandatory, supported_efforts, default_effort, default_enabled }`. */
  reasoning?: unknown;
}

/** Per-model LLM inference parameter overrides (only user-set values). */
export interface LlmModelParams {
  /** Manual tier. Absent means the backend decides automatically. */
  reasoning_effort?: ReasoningEffort;
  temperature?: number;
  max_tokens?: number;
  top_p?: number;
  /**
   * Step the automatic mode starts from. The backend records it after a
   * polish; the settings page sends it only in the save that follows a
   * detection it ran itself, so a stale page never overwrites a newer value.
   */
  auto_reasoning_effort?: AutoReasoningStep;
}

/** One model the user added to a provider in config.yaml. */
export interface ModelEntry<P = unknown> {
  id: string;
  name?: string;
  /** The model asked for upstream, when it is not the catalog's own choice. */
  request_model?: string;
  /** Only the settings that differ from the catalog defaults. */
  params?: P;
}

/** One entry of a provider's LLM model list in config.yaml. */
export type LlmModelEntry = ModelEntry<LlmModelParams>;

/**
 * What one reasoning detection request or catalog decision was started for.
 * Sent back unchanged with its result so the backend writes only to the entry
 * and endpoint it observed.
 */
export interface ReasoningStepContext {
  /** Normalized base address the request was sent to. */
  baseUrl: string;
  /** Stored automatic step seen when the request began. */
  expected?: AutoReasoningStep;
  /** Lifecycle token of the saved entry the request was started for. */
  revision?: number;
  /** True when the step came from a provider catalog lookup, not a live probe. */
  fromCatalog?: boolean;
  /** Opaque credential revision of the catalog lookup that produced the step. */
  credentialRevision?: number;
}

/** The step one provider catalog lookup settled on, with its opaque source. */
export interface CatalogReasoningResult {
  step: AutoReasoningDecision;
  credentialRevision?: number;
}

/** Where an online LLM model list was fetched from, as reported by the backend. */
export interface LlmModelListSource {
  url?: string;
  credentialRevision?: number | null;
  configRevision?: number;
}
