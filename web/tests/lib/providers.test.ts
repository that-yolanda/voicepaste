import { describe, expect, test } from "vitest";
import {
  addedProviderIds,
  allVisibleLlmModels,
  asRecord,
  asrCredentialValues,
  catalogAutoStep,
  catalogProviders,
  DEFAULT_ADDED_PROVIDERS,
  deriveAddedProviders,
  llmCredentialValues,
  presetRequestId,
  resolveDefaultLlmModel,
  viewBaseRequestId,
  viewRequestId,
  visibleAsrModels,
  visibleLlmModels,
  visibleProviders,
  withAddedProvider,
  withAsrCredential,
  withAsrModelVisible,
  withAutoReasoningStep,
  withDefaultLlmModel,
  withLlmCredential,
  withLlmModels,
  withoutAutoReasoningSteps,
  withoutProvider,
  withReasoningEffort,
} from "@/settings/lib/providers";
import {
  parseReasoningEffort,
  type RegistryModel,
  type RegistryProvider,
} from "@/settings/types/models";

const rec = (value: unknown): Record<string, Record<string, unknown>> =>
  (value && typeof value === "object" ? (value as never) : {}) as never;

const PROVIDERS: RegistryProvider[] = [
  {
    id: "bytedance",
    name: "火山引擎",
    kind: "online",
    capabilities: ["asr", "llm"],
    credentials: {
      asr: { fields: [{ key: "url" }, { key: "api_key", type: "password" }] },
      llm: { fields: [{ key: "url" }, { key: "api_key", type: "password" }] },
    },
  },
  { id: "elevenlabs", name: "ElevenLabs", kind: "online", capabilities: ["asr"] },
  { id: "local_asr", name: "本地语音识别模型", kind: "local", capabilities: ["asr"] },
  { id: "deepseek", name: "DeepSeek", kind: "online", capabilities: ["llm"] },
  { id: "ollama", name: "Ollama", kind: "local", capabilities: ["llm"] },
];

const MODELS: RegistryModel[] = [
  {
    id: "doubao-streaming",
    provider: "bytedance",
    type: "online",
    category: "asr",
    name: "豆包流式",
  },
  {
    id: "elevenlabs-realtime",
    provider: "elevenlabs",
    type: "online",
    category: "asr",
    name: "Scribe v2",
  },
  {
    id: "sherpa-sense-voice",
    provider: "local_asr",
    type: "offline",
    category: "asr",
    name: "SenseVoice",
  },
  {
    id: "doubao-seed-1-6",
    provider: "bytedance",
    type: "online",
    category: "llm",
    name: "Doubao-Seed-1.6",
    default_config: { model_id: "doubao-seed-1-6-250615" },
  },
  {
    id: "doubao-seed-1-6-flash",
    provider: "bytedance",
    type: "online",
    category: "llm",
    name: "Doubao-Seed-1.6-flash",
    default_config: { model_id: "doubao-seed-1-6-flash-250715" },
  },
  {
    id: "deepseek-flash",
    provider: "deepseek",
    type: "online",
    category: "llm",
    name: "DeepSeek Flash",
    default_config: { model_id: "deepseek-flash" },
  },
  {
    id: "ollama-qwen",
    provider: "ollama",
    type: "online",
    category: "llm",
    name: "Qwen",
    default_config: { model_id: "qwen3.5:4b" },
  },
];

const FRESH_CONFIG = {};

describe("provider visibility", () => {
  test("fresh config shows the default set only", () => {
    expect(addedProviderIds(FRESH_CONFIG)).toEqual([...DEFAULT_ADDED_PROVIDERS]);
    expect(visibleProviders(FRESH_CONFIG, PROVIDERS).map((p) => p.id)).toEqual([
      "bytedance",
      "local_asr",
    ]);
    expect(catalogProviders(FRESH_CONFIG, PROVIDERS).map((p) => p.id)).toEqual([
      "elevenlabs",
      "deepseek",
      "ollama",
    ]);
  });

  test("explicit added list is the truth", () => {
    const config = { model_providers: { added: ["bytedance", "deepseek"] } };
    expect(addedProviderIds(config)).toEqual(["bytedance", "deepseek"]);
  });

  test("legacy config derivation keeps configured providers visible", () => {
    // Old user: llm.provider = deepseek with key, ASR on elevenlabs.
    const config = {
      llm: {
        provider: "deepseek",
        deepseek: { url: "", api_key: "sk-x", models: [{ id: "deepseek-flash" }] },
      },
      audio: { provider: "elevenlabs-realtime", "elevenlabs-realtime": { api_key: "k" } },
    };
    const derived = new Set(deriveAddedProviders(config, MODELS));
    expect(derived.has("deepseek")).toBe(true);
    expect(derived.has("elevenlabs")).toBe(true);
    expect(derived.has("local_asr")).toBe(true);
  });

  test("canonical asr credentials imply the provider is in use", () => {
    const config = { audio: { credentials: { elevenlabs: { api_key: "k" } } } };
    expect(deriveAddedProviders(config)).toContain("elevenlabs");
  });
});

describe("llm model lists", () => {
  test("absent list shows all presets", () => {
    const views = visibleLlmModels({}, "bytedance", MODELS);
    expect(views.map((v) => v.id)).toEqual(["doubao-seed-1-6", "doubao-seed-1-6-flash"]);
    expect(presetRequestId(views[0].preset as RegistryModel)).toBe("doubao-seed-1-6-250615");
  });

  test("present list is the truth, custom entries included", () => {
    const llm = {
      bytedance: {
        models: [
          { id: "doubao-seed-1-6", params: { temperature: 0.4 } },
          { id: "my-model", name: "我的模型" },
        ],
      },
    };
    const views = visibleLlmModels(llm, "bytedance", MODELS);
    expect(views).toHaveLength(2);
    expect(views[0].params?.temperature).toBe(0.4);
    expect(views[1].preset).toBeUndefined();
    expect(views[1].name).toBe("我的模型");
  });

  test("empty list hides presets", () => {
    const views = visibleLlmModels({ bytedance: { models: [] } }, "bytedance", MODELS);
    expect(views).toEqual([]);
  });

  test("a manual reasoning tier is kept and an unknown one is dropped", () => {
    const llm = {
      bytedance: {
        models: [
          { id: "a", params: { reasoning_effort: "low", temperature: 0.4 } },
          { id: "b", params: { reasoning_effort: "ultra" } },
          { id: "c", params: { reasoning_effort: true } },
        ],
      },
    };
    const views = visibleLlmModels(llm, "bytedance", MODELS);
    expect(views[0].params).toEqual({ reasoning_effort: "low", temperature: 0.4 });
    // Nothing valid is left to send, so no parameters are carried at all.
    expect(views[1].params).toBeUndefined();
    expect(views[2].params).toBeUndefined();
  });

  test("the recorded automatic step is exposed for display but never sent back", () => {
    const llm = {
      bytedance: {
        models: [
          { id: "a", params: { auto_reasoning_effort: "low", temperature: 0.2 } },
          { id: "b", params: { auto_reasoning_effort: "max" } },
        ],
      },
    };
    const views = visibleLlmModels(llm, "bytedance", MODELS);
    expect(views[0].autoReasoningStep).toBe("low");
    expect(views[0].params).toEqual({ temperature: 0.2 });
    expect(views[1].autoReasoningStep).toBeUndefined();
    expect(views[1].params).toBeUndefined();
  });

  test("a chosen reasoning tier replaces the recorded one and keeps the other parameters", () => {
    expect(withReasoningEffort({ temperature: 0.2 }, "high")).toEqual({
      temperature: 0.2,
      reasoning_effort: "high",
    });
    expect(withReasoningEffort({ reasoning_effort: "high" }, "low")).toEqual({
      reasoning_effort: "low",
    });
    // Back to automatic removes the tier and nothing else.
    expect(withReasoningEffort({ reasoning_effort: "high", temperature: 0.2 }, undefined)).toEqual({
      temperature: 0.2,
    });
    // Nothing valid is left to send, so no parameters are carried at all.
    expect(withReasoningEffort({ reasoning_effort: "high" }, undefined)).toBeUndefined();
    expect(withReasoningEffort(undefined, undefined)).toBeUndefined();
  });

  test("a manual tier drops a recorded step, whichever way the mode goes", () => {
    expect(withReasoningEffort({ auto_reasoning_effort: "low" }, "high")).toEqual({
      reasoning_effort: "high",
    });
    expect(withReasoningEffort({ auto_reasoning_effort: "low" }, undefined)).toBeUndefined();
  });

  test("a detected step is stored unless the detection settled on off or nothing", () => {
    expect(withAutoReasoningStep({ temperature: 0.2 }, "low")).toEqual({
      temperature: 0.2,
      auto_reasoning_effort: "low",
    });
    expect(withAutoReasoningStep({ temperature: 0.2 }, "default")).toEqual({
      temperature: 0.2,
      auto_reasoning_effort: "default",
    });
    // Off is where the backend starts anyway; an unknown step is not a result.
    expect(withAutoReasoningStep({ temperature: 0.2 }, "none")).toEqual({ temperature: 0.2 });
    expect(withAutoReasoningStep({ auto_reasoning_effort: "low" }, "none")).toBeUndefined();
    expect(withAutoReasoningStep({ auto_reasoning_effort: "on" }, "ultra")).toBeUndefined();
  });

  test("an ordinary save leaves recorded steps out and touches nothing else", () => {
    const recorded = {
      id: "a",
      model_id: "vendor/a",
      params: { auto_reasoning_effort: "low", temperature: 0.2 },
    };
    const config = {
      app: { theme: "dark" },
      llm: {
        provider: "bytedance",
        bytedance: {
          api_key: "secret",
          models: [
            recorded,
            { id: "b", params: { auto_reasoning_effort: "default" } },
            { id: "c", params: { reasoning_effort: "high" } },
            { id: "d" },
          ],
        },
        qwen: { models: [{ id: "q", params: { auto_reasoning_effort: "on" } }] },
        // Old custom gateways and sections without models keep their shape.
        custom_openai: { url: "https://example.test/v1", models: [{ id: "g" }] },
      },
    };
    expect(withoutAutoReasoningSteps(config)).toEqual({
      app: { theme: "dark" },
      llm: {
        provider: "bytedance",
        bytedance: {
          api_key: "secret",
          models: [
            { id: "a", model_id: "vendor/a", params: { temperature: 0.2 } },
            { id: "b" },
            { id: "c", params: { reasoning_effort: "high" } },
            { id: "d" },
          ],
        },
        qwen: { models: [{ id: "q" }] },
        custom_openai: { url: "https://example.test/v1", models: [{ id: "g" }] },
      },
    });
    // The loaded config is not modified in place, and one without steps is returned as is.
    expect(recorded.params.auto_reasoning_effort).toBe("low");
    const plain = { app: {}, llm: { bytedance: { models: [{ id: "a" }] } } };
    expect(withoutAutoReasoningSteps(plain)).toBe(plain);
    expect(withoutAutoReasoningSteps({})).toEqual({});
  });

  test("the request string falls back to the preset's default, not to the override", () => {
    const [preset] = visibleLlmModels({}, "bytedance", MODELS);
    // A preset asks for its default model, which need not be its own id.
    expect(viewBaseRequestId(preset)).toBe("doubao-seed-1-6-250615");
    expect(viewBaseRequestId({ ...preset, modelIdOverride: "other-model" })).toBe(
      "doubao-seed-1-6-250615",
    );
    // Without a preset the entry's id is what the provider is asked for.
    const own = { id: "vendor/own", modelIdOverride: "other-model" };
    expect(viewBaseRequestId(own)).toBe("vendor/own");
    expect(viewRequestId(own)).toBe("other-model");
  });

  test.each([
    ["nothing at all", undefined, undefined],
    ["no reasoning field", {}, undefined],
    ["off allowed", { mandatory: false }, "none"],
    ["off listed", { mandatory: false, supported_efforts: ["high", "low", "none"] }, "none"],
    ["off allowed, any tier accepted", { mandatory: false, supported_efforts: null }, "none"],
    [
      "mandatory, low supported",
      { mandatory: true, supported_efforts: ["max", "high", "low"] },
      "low",
    ],
    // No list means the model has no tiers to choose from, so none is asked for.
    ["mandatory, no tiers to choose", { mandatory: true }, "default"],
    ["mandatory, any tier accepted", { mandatory: true, supported_efforts: null }, "low"],
    [
      "mandatory, no low",
      { mandatory: true, supported_efforts: ["xhigh", "high", "medium"] },
      "default",
    ],
    ["a list without off", { mandatory: false, supported_efforts: ["high"] }, "default"],
    [
      "values the app does not know",
      { mandatory: true, supported_efforts: ["ultra", "low"] },
      "low",
    ],
  ])("the catalog decides the automatic step from %s", (_name, reasoning, expected) => {
    expect(catalogAutoStep(reasoning)).toBe(expected);
  });

  test("a typed tier ignores case and surrounding space", () => {
    expect(parseReasoningEffort(" Low ")).toBe("low");
    expect(parseReasoningEffort("XHIGH")).toBe("xhigh");
    // Anything else is not a tier, including what only the automatic mode uses.
    expect(parseReasoningEffort("on")).toBeUndefined();
    expect(parseReasoningEffort("default")).toBeUndefined();
    expect(parseReasoningEffort("ultra")).toBeUndefined();
    expect(parseReasoningEffort("")).toBeUndefined();
  });

  test("default resolution mirrors backend priority", () => {
    // default_model wins
    const withDefault = {
      default_model: "doubao-seed-1-6-flash",
      bytedance: { models: [{ id: "doubao-seed-1-6" }, { id: "doubao-seed-1-6-flash" }] },
    };
    expect(resolveDefaultLlmModel(withDefault, "bytedance", MODELS)?.id).toBe(
      "doubao-seed-1-6-flash",
    );
    const stale = {
      default_model: "removed-model",
      model: "stale-root-model",
      bytedance: { model: "stale-provider-model" },
    };
    expect(resolveDefaultLlmModel(stale, "bytedance", MODELS)?.id).toBe("doubao-seed-1-6");
    expect(visibleLlmModels(stale, "bytedance", MODELS).map((model) => model.id)).toEqual([
      "doubao-seed-1-6",
      "doubao-seed-1-6-flash",
    ]);
  });
});

describe("asr model visibility", () => {
  test("absent list shows all provider presets", () => {
    expect(visibleAsrModels({}, "bytedance", MODELS).map((m) => m.id)).toEqual([
      "doubao-streaming",
    ]);
  });

  test("present list filters", () => {
    const audio = { models: ["elevenlabs-realtime"] };
    expect(visibleAsrModels(audio, "bytedance", MODELS)).toEqual([]);
    expect(visibleAsrModels(audio, "elevenlabs", MODELS).map((m) => m.id)).toEqual([
      "elevenlabs-realtime",
    ]);
  });

  test("custom entries stay visible even when the whitelist excludes them", () => {
    // A user-added catalog model must appear right after `add_asr_model`,
    // without a second click through the whitelist restore path.
    const audio = { models: ["elevenlabs-realtime"] };
    const custom: RegistryModel = {
      ...MODELS.find((m) => m.provider === "bytedance"),
      custom: true,
    } as RegistryModel;
    const all = [...MODELS, custom];
    expect(visibleAsrModels(audio, "bytedance", all).map((m) => m.id)).toEqual([custom.id]);
  });
});

describe("credentials", () => {
  test("asr values layer canonical over legacy", () => {
    const config = {
      audio: {
        provider: "doubao-streaming",
        "doubao-streaming": { api_key: "legacy", language: "ja" },
        credentials: { bytedance: { api_key: "canon" } },
      },
    };
    const values = asrCredentialValues(config, "bytedance", MODELS);
    expect(values.api_key).toBe("canon");
    expect(values.language).toBe("ja");
  });

  test("llm values fall back to top-level legacy fields", () => {
    const config = { llm: { deepseek: {}, url: "https://top", api_key: "top-key" } };
    expect(llmCredentialValues(config, "deepseek")).toEqual({
      url: "https://top",
      api_key: "top-key",
    });
  });
});

describe("config patches", () => {
  test("adding preserves an active legacy ASR provider", () => {
    const next = withAddedProvider(
      { audio: { provider: "elevenlabs-realtime" } },
      "deepseek",
      MODELS,
    );
    expect(asRecord(next.model_providers).added).toContain("elevenlabs");
  });

  test("editing models preserves the saved selection including a custom model", () => {
    const entries = [{ id: "doubao-seed-1-6-flash" }, { id: "custom-model" }];
    for (const { id } of entries) {
      const config = {
        llm: { provider: "bytedance", default_model: id, bytedance: { models: entries } },
      };
      const next = withLlmModels(config, "bytedance", [...entries].reverse(), MODELS);
      expect(asRecord(next.llm).default_model).toBe(id);
    }
  });

  test("editing another provider preserves the implicit bytedance default", () => {
    const config = {
      llm: {
        default_model: "doubao-seed-1-6-flash",
        deepseek: { models: [{ id: "deepseek-flash" }] },
      },
    };
    const next = withLlmModels(config, "deepseek", [{ id: "deepseek-flash" }], MODELS);
    expect(asRecord(next.llm).default_model).toBe("doubao-seed-1-6-flash");
  });

  test("custom provider reads canonical section first and migrates legacy on writes", () => {
    const legacy = {
      llm: {
        provider: "openai_compatible",
        openai_compatible: { url: "old", api_key: "secret", models: [{ id: "custom-model" }] },
      },
    };
    expect(addedProviderIds(legacy, MODELS)).toContain("custom_openai");
    expect(resolveDefaultLlmModel(legacy.llm, "custom_openai", MODELS)?.id).toBe("custom-model");
    const migrated = withLlmCredential(legacy, "custom_openai", "url", "new");
    expect(asRecord(migrated.llm).provider).toBe("custom_openai");
    expect(asRecord(migrated.llm).openai_compatible).toBeUndefined();
    expect(llmCredentialValues(migrated, "custom_openai")).toEqual({
      url: "new",
      api_key: "secret",
    });
    const both = {
      llm: {
        openai_compatible: { url: "old", api_key: "old" },
        custom_openai: { url: "", api_key: "" },
      },
    };
    expect(llmCredentialValues(both, "custom_openai")).toEqual({ url: "", api_key: "" });
    expect(visibleLlmModels(both.llm, "custom_openai", MODELS)).toEqual([]);
    const top = {
      llm: {
        provider: "openai_compatible",
        url: "top-url",
        api_key: "top-key",
        openai_compatible: {},
      },
    };
    const cleared = withLlmCredential(top, "custom_openai", "url", "");
    expect(llmCredentialValues(cleared, "custom_openai")).toEqual({ url: "", api_key: "top-key" });
    expect(asRecord(cleared.llm)).not.toHaveProperty("url");
    expect(asRecord(cleared.llm)).not.toHaveProperty("api_key");
    const partial = {
      llm: {
        provider: "openai_compatible",
        url: "top-url",
        api_key: "top-key",
        custom_openai: null,
        openai_compatible: { url: "legacy-url", api_key: "", models: [{ id: "custom-model" }] },
      },
    };
    expect(llmCredentialValues(partial, "custom_openai")).toEqual({
      url: "legacy-url",
      api_key: "top-key",
    });
    const migratedPartial = withLlmCredential(partial, "custom_openai", "url", "edited");
    expect(asRecord(asRecord(migratedPartial.llm).custom_openai)).toEqual({
      url: "edited",
      api_key: "top-key",
      models: [{ id: "custom-model" }],
    });
    const canonical = {
      llm: {
        provider: "custom_openai",
        url: "top-url",
        api_key: "top-key",
        openai_compatible: { url: "legacy-url", api_key: "legacy-key" },
        custom_openai: { url: "", api_key: "" },
      },
    };
    expect(llmCredentialValues(canonical, "custom_openai")).toEqual({ url: "", api_key: "" });
    const editedCanonical = withLlmCredential(canonical, "custom_openai", "url", "edited");
    expect(llmCredentialValues(editedCanonical, "custom_openai")).toEqual({
      url: "edited",
      api_key: "",
    });
  });

  test("removing a provider clears only its declared legacy secrets and active top-level fields", () => {
    const config = {
      llm: {
        provider: "openai_compatible",
        url: "top",
        api_key: "top-secret",
        openai_compatible: { api_key: "old" },
        custom_openai: { api_key: "new" },
        deepseek: { api_key: "keep" },
      },
      audio: {
        "doubao-streaming": { api_key: "remove", url: "remove", language: "keep" },
        "elevenlabs-realtime": { api_key: "keep" },
      },
      model_providers: {
        added: ["custom_openai", "bytedance", "deepseek"],
        credentials: { custom_openai: { api_key: "new" }, openai_compatible: { api_key: "old" } },
      },
    };
    const custom = withoutProvider(config, "custom_openai", PROVIDERS, MODELS);
    expect(asRecord(custom.llm)).not.toHaveProperty("api_key");
    expect(asRecord(custom.llm)).not.toHaveProperty("openai_compatible");
    expect(asRecord(custom.llm)).not.toHaveProperty("custom_openai");
    expect(asRecord(asRecord(custom.llm).deepseek).api_key).toBe("keep");
    expect(asRecord(asRecord(custom.model_providers).credentials)).toEqual({});
    const asr = withoutProvider(config, "bytedance", PROVIDERS, MODELS);
    expect(asRecord(asRecord(asr.audio)["doubao-streaming"])).toEqual({ language: "keep" });
    expect(asRecord(asRecord(asr.audio)["elevenlabs-realtime"]).api_key).toBe("keep");
    expect(asRecord(asr.llm).api_key).toBe("top-secret");
  });

  test("removing the selected ASR model or its provider clears the selection", () => {
    const config = {
      audio: { provider: "doubao-streaming" },
      model_providers: { added: ["bytedance", "local_asr"] },
    };
    expect(
      asRecord(withAsrModelVisible(config, "doubao-streaming", false, MODELS).audio).provider,
    ).toBe("");
    expect(
      asRecord(withAsrModelVisible(config, "sherpa-sense-voice", false, MODELS).audio).provider,
    ).toBe("doubao-streaming");
    expect(asRecord(withoutProvider(config, "bytedance", PROVIDERS, MODELS).audio).provider).toBe(
      "",
    );
  });

  test("missing ASR selection stays unset when removing Doubao", () => {
    const config = { audio: {}, model_providers: { added: ["bytedance", "elevenlabs"] } };
    expect(asRecord(withoutProvider(config, "bytedance", PROVIDERS, MODELS).audio).provider).toBe(
      undefined,
    );
    expect(
      asRecord(withAsrModelVisible(config, "doubao-streaming", false, MODELS).audio).provider,
    ).toBeUndefined();
    const explicitEmpty = { ...config, audio: { provider: "" } };
    expect(
      asRecord(withAsrModelVisible(explicitEmpty, "doubao-streaming", false, MODELS).audio)
        .provider,
    ).toBe("");
  });

  test("removing the implicit LLM provider clears its credentials and selects a remaining provider", () => {
    const next = withoutProvider(
      {
        llm: { default_model: "doubao-seed-1-6-flash", api_key: "bytedance-key" },
        model_providers: { added: ["bytedance", "deepseek"] },
      },
      "bytedance",
      PROVIDERS,
      MODELS,
    );
    expect(asRecord(next.llm)).toEqual({ provider: "deepseek", default_model: "" });
  });

  test("withAddedProvider appends and keeps the original untouched", () => {
    const config = { model_providers: { added: ["bytedance"] } };
    const next = withAddedProvider(config, "deepseek");
    expect(rec(next.model_providers).added).toEqual(["bytedance", "deepseek"]);
    expect(config.model_providers.added).toEqual(["bytedance"]);
  });

  test("adding a provider leaves its models empty and keeps existing models", () => {
    const config = {
      model_providers: { added: ["bytedance"] },
      audio: {},
      llm: { provider: "bytedance" },
    };
    const next = withAddedProvider(config, "elevenlabs", MODELS);
    expect(visibleAsrModels(rec(next.audio), "elevenlabs", MODELS)).toEqual([]);
    expect(visibleAsrModels(rec(next.audio), "bytedance", MODELS).length).toBeGreaterThan(0);
    const llmNext = withAddedProvider(config, "deepseek", MODELS);
    expect(visibleLlmModels(rec(llmNext.llm), "deepseek", MODELS)).toEqual([]);
    expect(visibleLlmModels(rec(llmNext.llm), "bytedance", MODELS).length).toBeGreaterThan(0);
  });

  test("withLlmModels writes the model list and retains credentials", () => {
    const config = { llm: { bytedance: { url: "u", models: [{ id: "old" }] } } };
    const next = withLlmModels(config, "bytedance", [{ id: "my-model" }]);
    expect(rec(next.llm).bytedance).not.toHaveProperty("model");
    expect(rec(next.llm).bytedance.models).toEqual([{ id: "my-model" }]);
    expect(rec(next.llm).bytedance.url).toBe("u");
  });

  test("withDefaultLlmModel writes provider and model together", () => {
    const next = withDefaultLlmModel(
      { llm: { provider: "bytedance" } },
      "deepseek",
      "deepseek-flash",
    );
    expect(rec(next.llm).provider).toBe("deepseek");
    expect(rec(next.llm).default_model).toBe("deepseek-flash");
  });

  test("hiding the selected preset clears the default", () => {
    const config = { audio: { provider: "doubao-streaming" } };
    const next = withAsrModelVisible(config, "doubao-streaming", false, MODELS);
    expect(rec(next.audio).models).not.toContain("doubao-streaming");
    expect(rec(next.audio).provider).toBe("");
  });

  test("removing a custom default leaves other available models unselected", () => {
    const customModels: RegistryModel[] = ["first", "second"].map((id) => ({
      id: `openrouter-${id}`,
      provider: "openrouter",
      type: "online",
      category: "asr",
      name: id,
      custom: true,
    }));
    const config = {
      model_providers: { added: ["openrouter"] },
      audio: { provider: customModels[0].id, models: [] },
    };
    const next = withAsrModelVisible(config, customModels[0].id, false, customModels);
    expect(asRecord(next.audio).provider).toBe("");
    const last = withAsrModelVisible(config, customModels[0].id, false, [customModels[0]]);
    expect(asRecord(last.audio).provider).toBe("");
  });

  test("withAsrCredential writes canonical and strips the legacy copy", () => {
    const config = {
      audio: { "doubao-streaming": { api_key: "legacy", language: "ja" } },
    };
    const next = withAsrCredential(config, "bytedance", "api_key", "new", MODELS);
    expect(asRecord(asRecord(asRecord(next.audio).credentials).bytedance).api_key).toBe("new");
    expect(asRecord(asRecord(next.audio)["doubao-streaming"]).api_key).toBeUndefined();
    expect(asRecord(asRecord(next.audio)["doubao-streaming"]).language).toBe("ja");
  });

  test("withoutProvider clears ASR and applies the LLM fallback", () => {
    const config = {
      llm: {
        provider: "deepseek",
        default_model: "deepseek-flash",
        deepseek: { url: "u", api_key: "k", models: [{ id: "deepseek-flash" }] },
      },
      audio: {
        provider: "doubao-streaming",
        credentials: { bytedance: { api_key: "k" } },
      },
      model_providers: { added: ["bytedance", "local_asr", "deepseek"] },
    };
    const next = withoutProvider(config, "bytedance", PROVIDERS, MODELS);
    // Provider gone from list
    expect(rec(next.model_providers).added).not.toContain("bytedance");
    // ASR credentials cleared
    expect(asRecord(asRecord(next.audio).credentials).bytedance).toBeUndefined();
    expect(rec(next.audio).provider).toBe("");

    const nextLlm = withoutProvider(config, "deepseek", PROVIDERS, MODELS);
    expect(rec(nextLlm.llm).deepseek).toBeUndefined();
    // LLM default falls back to bytedance (still visible)
    expect(rec(nextLlm.llm).provider).toBe("bytedance");
    expect(allVisibleLlmModels(nextLlm, PROVIDERS, MODELS).length).toBeGreaterThan(0);
  });

  test("removing the selected ASR provider does not select Doubao", () => {
    const config = {
      audio: { provider: "elevenlabs-realtime" },
      model_providers: { added: ["bytedance", "local_asr", "elevenlabs"] },
    };
    const next = withoutProvider(config, "elevenlabs", PROVIDERS, MODELS);
    expect(rec(next.audio).provider).toBe("");
    const other = withoutProvider(config, "bytedance", PROVIDERS, MODELS);
    expect(rec(other.audio).provider).toBe("elevenlabs-realtime");
  });
});
