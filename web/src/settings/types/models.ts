/** ASR/LLM model registry types (registry.json v21). */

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
  /** Default chat-completions endpoint (LLM capability). */
  default_llm_url?: string;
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
 * Step the backend's automatic reasoning chain last succeeded on. `on` asks
 * the provider to enable reasoning without a tier; `default` sends no
 * reasoning parameter. Both are internal to the backend and never a manual
 * choice.
 */
export const AUTO_REASONING_STEPS = ["low", "on", "default"] as const;
export type AutoReasoningStep = (typeof AUTO_REASONING_STEPS)[number];

export function isReasoningEffort(value: unknown): value is ReasoningEffort {
  return typeof value === "string" && (REASONING_EFFORTS as readonly string[]).includes(value);
}

export function isAutoReasoningStep(value: unknown): value is AutoReasoningStep {
  return typeof value === "string" && (AUTO_REASONING_STEPS as readonly string[]).includes(value);
}

/** Per-model LLM inference parameter overrides (only user-set values). */
export interface LlmModelParams {
  /** Manual tier. Absent means the backend decides automatically. */
  reasoning_effort?: ReasoningEffort;
  temperature?: number;
  max_tokens?: number;
  top_p?: number;
}

/** One entry of a provider's positive LLM model list in config.yaml. */
export interface LlmModelEntry {
  id: string;
  name?: string;
  /** Overrides the request model string for preset entries. */
  model_id?: string;
  params?: LlmModelParams;
}
