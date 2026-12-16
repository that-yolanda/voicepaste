/** Full application config shape (maps to config.yaml format 2). */

import type { ModelEntry } from "@/settings/types/models";

export interface AppConfig {
  hotkey?: string | number[];
  hotkey_mode?: "toggle" | "hold";
  voice_hotkey?: string;
  remove_trailing_period?: boolean;
  keep_clipboard?: boolean;
  keep_recordings?: boolean;
  language?: string;
  theme?: "light" | "dark" | "system";
  overlay_style?: "liquid" | "liquid-standard" | "vibrancy";
  beta_updates?: boolean;
  sound?: {
    enabled?: boolean;
    start_sound?: string;
    end_sound?: string;
  };
}

export interface CapabilityConfig {
  credentials?: Record<string, unknown>;
  models?: ModelEntry<Record<string, unknown>>[];
}

export interface ProviderConfig {
  credentials?: Record<string, unknown>;
  asr?: CapabilityConfig;
  llm?: CapabilityConfig;
}

export interface ModelSelection {
  provider: string;
  model_id: string;
}

export interface ActiveConfig {
  asr?: ModelSelection | null;
  llm?: ModelSelection | null;
}

export interface AudioConfig {
  asr_defaults?: {
    rate?: number;
    channel?: number;
    stream_simulate?: boolean;
    hotword_llm_mode?: "auto" | "disabled" | "force";
    hotword_replace?: boolean;
    num_threads?: number;
    provider?: "cpu" | "cuda" | "coreml";
    punctuation_mode?: "auto" | "disabled" | "force";
    vad?: {
      threshold?: number;
      min_silence_duration?: number;
      min_speech_duration?: number;
      max_speech_duration?: number;
    };
  };
}

export interface ParsedConfig {
  config_version?: number;
  app?: AppConfig;
  audio?: AudioConfig;
  providers?: Record<string, ProviderConfig>;
  active?: ActiveConfig;
  [key: string]: unknown;
}
