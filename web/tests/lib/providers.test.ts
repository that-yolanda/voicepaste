import { describe, expect, test } from "vitest";
import {
  activeAsrSelection,
  activeLlmSelection,
  addedProviderIds,
  allVisibleAsrModels,
  allVisibleLlmModels,
  asrModelViews,
  asrRequestModel,
  capabilityUrl,
  catalogAutoStep,
  catalogProviders,
  credentialDefault,
  credentialFields,
  credentialScopeOf,
  credentialValues,
  customModelId,
  isModelActive,
  llmModelViews,
  modelRevision,
  openRouterAsrModel,
  selectableAsrModels,
  toModelEntry,
  viewBaseRequestId,
  viewRequestId,
  visibleProviders,
  withActiveSelection,
  withAddedModel,
  withAddedProvider,
  withCredential,
  withLlmEntryEdit,
  withLlmEntryReset,
  withModelEntry,
  withModelParams,
  withModelRequestModel,
  withoutProvider,
  withReasoningEffort,
  withRemovedModel,
} from "@/settings/lib/providers";
import {
  parseReasoningEffort,
  type RegistryModel,
  type RegistryProvider,
} from "@/settings/types/models";

type Rec = Record<string, unknown>;
const rec = (value: unknown): Rec => (value && typeof value === "object" ? (value as Rec) : {});

const PROVIDERS: RegistryProvider[] = [
  {
    id: "bytedance",
    name: "火山引擎",
    kind: "online",
    capabilities: ["asr", "llm"],
    credentials: {
      asr: {
        fields: [
          { key: "url", default: "wss://openspeech.bytedance.com/api/v3/sauc" },
          { key: "api_key", type: "password" },
        ],
      },
      llm: {
        fields: [
          { key: "url", default: "https://ark.cn-beijing.volces.com/api/v3" },
          { key: "api_key", type: "password" },
        ],
      },
    },
  },
  {
    id: "qwen",
    name: "千问",
    kind: "online",
    capabilities: ["asr", "llm"],
    credentials: {
      shared: { fields: [{ key: "api_key", type: "password" }] },
      asr: {
        fields: [{ key: "url", default: "wss://maas.qianwenaiapi.com/api-ws/v1/inference" }],
      },
      llm: {
        fields: [{ key: "url", default: "https://maas.qianwenaiapi.com/compatible-mode/v1" }],
      },
    },
  },
  {
    id: "elevenlabs",
    name: "ElevenLabs",
    kind: "online",
    capabilities: ["asr"],
    credentials: { asr: { fields: [{ key: "api_key", type: "password" }] } },
  },
  { id: "local_asr", name: "本地语音识别模型", kind: "local", capabilities: ["asr"] },
  {
    id: "openrouter",
    name: "OpenRouter",
    kind: "online",
    capabilities: ["asr", "llm"],
    credentials: {
      shared: {
        fields: [
          { key: "url", default: "https://openrouter.ai/api/v1" },
          { key: "api_key", type: "password" },
        ],
      },
    },
  },
  { id: "deepseek", name: "DeepSeek", kind: "online", capabilities: ["llm"] },
];

const MODELS: RegistryModel[] = [
  {
    id: "doubao-streaming",
    provider: "bytedance",
    type: "online",
    category: "asr",
    engine: "volcengine",
    name: "豆包流式",
  },
  {
    id: "qwen-asr-message",
    provider: "qwen",
    type: "online",
    category: "asr",
    engine: "qwen-asr",
    name: "Qwen Message",
    request_model: "qwen-audio-3.1-asr-flash-message",
  },
  {
    id: "sherpa-sense-voice",
    provider: "local_asr",
    type: "offline",
    category: "asr",
    engine: "sherpa-onnx",
    name: "SenseVoice",
  },
  {
    id: "doubao-seed-1-6",
    provider: "bytedance",
    type: "online",
    category: "llm",
    name: "Doubao-Seed-1.6",
    request_model: "doubao-seed-1-6-250615",
  },
  {
    id: "doubao-seed-1-6-flash",
    provider: "bytedance",
    type: "online",
    category: "llm",
    name: "Doubao-Seed-1.6-flash",
    request_model: "doubao-seed-1-6-flash-250715",
  },
  {
    id: "deepseek-flash",
    provider: "deepseek",
    type: "online",
    category: "llm",
    name: "DeepSeek Flash",
  },
];

const config = (providers: Rec, active: Rec = {}): Rec => ({ providers, active });

describe("provider visibility", () => {
  test("added providers are the keys of providers", () => {
    expect(addedProviderIds({})).toEqual([]);
    expect(addedProviderIds(config({ qwen: {}, bytedance: {} }))).toEqual(["qwen", "bytedance"]);
  });

  test("visible providers follow the registry order; the rest are the catalog", () => {
    const cfg = config({ deepseek: {}, bytedance: {} });
    expect(visibleProviders(cfg, PROVIDERS).map((p) => p.id)).toEqual(["bytedance", "deepseek"]);
    expect(catalogProviders(cfg, PROVIDERS).map((p) => p.id)).toEqual([
      "qwen",
      "elevenlabs",
      "local_asr",
      "openrouter",
    ]);
  });

  test("a fresh config shows no providers in either list", () => {
    expect(visibleProviders({}, PROVIDERS)).toEqual([]);
    expect(catalogProviders({}, PROVIDERS).map((p) => p.id)).toEqual(PROVIDERS.map((p) => p.id));
  });
});

describe("credential declarations and values", () => {
  test("fields and defaults come from the registry", () => {
    const qwen = PROVIDERS.find((p) => p.id === "qwen") as RegistryProvider;
    expect(credentialFields(qwen, "shared").map((f) => f.key)).toEqual(["api_key"]);
    expect(credentialFields(qwen, "asr").map((f) => f.key)).toEqual(["url"]);
    expect(credentialDefault(qwen, "asr", "url")).toBe(
      "wss://maas.qianwenaiapi.com/api-ws/v1/inference",
    );
    expect(credentialDefault(qwen, "shared", "api_key")).toBe("");
    expect(credentialScopeOf(qwen, "asr", "api_key")).toBe("shared");
    expect(credentialScopeOf(qwen, "asr", "url")).toBe("asr");
    expect(credentialScopeOf(qwen, "asr", "missing")).toBeUndefined();
  });

  test("values are read from each scope's own block, keeping explicit empty strings", () => {
    const cfg = config({
      qwen: {
        credentials: { api_key: "shared-key" },
        asr: { credentials: { url: "" } },
        llm: { credentials: { url: "https://relay.example/v1" } },
      },
    });
    expect(credentialValues(cfg, "qwen", "shared")).toEqual({ api_key: "shared-key" });
    expect(credentialValues(cfg, "qwen", "asr")).toEqual({ url: "" });
    expect(credentialValues(cfg, "qwen", "llm")).toEqual({ url: "https://relay.example/v1" });
    expect(credentialValues(cfg, "bytedance", "asr")).toEqual({});
  });
});

describe("ASR model list", () => {
  test("entries resolve against the catalog in config order", () => {
    const cfg = config({
      qwen: {
        asr: { models: [{ id: "qwen-asr-message", params: { enable_ddc: false } }] },
      },
    });
    const views = asrModelViews(cfg, "qwen", MODELS);
    expect(views.map((v) => v.model.id)).toEqual(["qwen-asr-message"]);
    expect(views[0].model.engine).toBe("qwen-asr");
    expect(views[0].model.request_model).toBe("qwen-audio-3.1-asr-flash-message");
    expect(views[0].entry.params).toEqual({ enable_ddc: false });
  });

  test("an entry's name and request_model override the catalog's", () => {
    const cfg = config({
      qwen: {
        asr: {
          models: [{ id: "qwen-asr-message", name: "我的千问", request_model: "custom-qwen" }],
        },
      },
    });
    const [view] = asrModelViews(cfg, "qwen", MODELS);
    expect(view.model.name).toBe("我的千问");
    expect(view.model.name_en).toBe("我的千问");
    expect(view.model.request_model).toBe("custom-qwen");
    expect(asrRequestModel(view.model)).toBe("custom-qwen");
  });

  test("an OpenRouter entry is described by its request_model", () => {
    const entry = {
      id: customModelId("OpenAI/Whisper-Large-V3"),
      name: "Whisper",
      request_model: "OpenAI/Whisper-Large-V3",
    };
    const cfg = config({ openrouter: { asr: { models: [entry] } } });
    const [view] = asrModelViews(cfg, "openrouter", MODELS);
    expect(view.model.id).toBe("openrouter-openai-whisper-large-v3");
    expect(view.model.engine).toBe("openrouter");
    expect(view.model.custom).toBe(true);
    expect(view.model.request_model).toBe("OpenAI/Whisper-Large-V3");
    expect(view.model.default_config).toEqual({ language: "", temperature: 0 });
    expect(openRouterAsrModel(entry).id).toBe(view.model.id);
  });

  test("entries unknown to the catalog are skipped", () => {
    const cfg = config({ bytedance: { asr: { models: [{ id: "ghost" }] } } });
    expect(asrModelViews(cfg, "bytedance", MODELS)).toEqual([]);
  });

  test("only visible providers contribute; local models need their files", () => {
    const cfg = config({
      local_asr: { asr: { models: [{ id: "sherpa-sense-voice" }] } },
      qwen: { asr: { models: [{ id: "qwen-asr-message" }] } },
    });
    expect(allVisibleAsrModels(cfg, PROVIDERS, MODELS).map(({ model }) => model.id)).toEqual([
      "qwen-asr-message",
      "sherpa-sense-voice",
    ]);
    expect(selectableAsrModels(cfg, PROVIDERS, MODELS, []).map(({ model }) => model.id)).toEqual([
      "qwen-asr-message",
    ]);
    expect(
      selectableAsrModels(cfg, PROVIDERS, MODELS, ["sherpa-sense-voice"]).map(
        ({ model }) => model.id,
      ),
    ).toEqual(["qwen-asr-message", "sherpa-sense-voice"]);
  });
});

describe("LLM model list", () => {
  test("entries keep config order and read name, request_model and params", () => {
    const cfg = config({
      bytedance: {
        llm: {
          models: [
            { id: "doubao-seed-1-6", params: { temperature: 0.4 } },
            { id: "my-model", name: "我的模型", request_model: "vendor/my-model" },
          ],
        },
      },
    });
    const views = llmModelViews(cfg, "bytedance", MODELS);
    expect(views.map((v) => v.id)).toEqual(["doubao-seed-1-6", "my-model"]);
    expect(views[0].preset?.id).toBe("doubao-seed-1-6");
    expect(views[0].params?.temperature).toBe(0.4);
    expect(views[1].preset).toBeUndefined();
    expect(views[1].name).toBe("我的模型");
    expect(views[1].request_model).toBe("vendor/my-model");
  });

  test("a provider without llm models has none", () => {
    expect(llmModelViews(config({ bytedance: {} }), "bytedance", MODELS)).toEqual([]);
    expect(allVisibleLlmModels(config({ bytedance: {} }), PROVIDERS, MODELS)).toEqual([]);
  });

  test("a manual reasoning tier is kept and an unknown one is dropped", () => {
    const cfg = config({
      bytedance: {
        llm: {
          models: [
            { id: "a", params: { reasoning_effort: "low", temperature: 0.4 } },
            { id: "b", params: { reasoning_effort: "ultra" } },
            { id: "c", params: { reasoning_effort: true } },
          ],
        },
      },
    });
    const views = llmModelViews(cfg, "bytedance", MODELS);
    expect(views[0].params).toEqual({ reasoning_effort: "low", temperature: 0.4 });
    expect(views[1].params).toBeUndefined();
    expect(views[2].params).toBeUndefined();
  });

  test("the recorded automatic step is exposed for display but never sent back", () => {
    const cfg = config({
      bytedance: {
        llm: {
          models: [
            { id: "a", params: { auto_reasoning_effort: "low", temperature: 0.2 } },
            { id: "b", params: { auto_reasoning_effort: "max" } },
          ],
        },
      },
    });
    const views = llmModelViews(cfg, "bytedance", MODELS);
    expect(views[0].autoReasoningStep).toBe("low");
    expect(views[0].params).toEqual({ temperature: 0.2 });
    expect(toModelEntry(views[0])).toEqual({ id: "a", params: { temperature: 0.2 } });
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
    expect(withReasoningEffort({ reasoning_effort: "high", temperature: 0.2 }, undefined)).toEqual({
      temperature: 0.2,
    });
    expect(withReasoningEffort({ reasoning_effort: "high" }, undefined)).toBeUndefined();
    expect(withReasoningEffort(undefined, undefined)).toBeUndefined();
  });

  test("the request string falls back to the preset's catalog choice, not to the override", () => {
    const [preset] = llmModelViews(
      config({ bytedance: { llm: { models: [{ id: "doubao-seed-1-6" }] } } }),
      "bytedance",
      MODELS,
    );
    expect(viewBaseRequestId(preset)).toBe("doubao-seed-1-6-250615");
    expect(viewBaseRequestId({ ...preset, request_model: "other-model" })).toBe(
      "doubao-seed-1-6-250615",
    );
    expect(viewRequestId({ ...preset, request_model: "other-model" })).toBe("other-model");
    // Without a preset the entry's id is what the provider is asked for.
    const own = { id: "vendor/own", request_model: "other-model" };
    expect(viewBaseRequestId(own)).toBe("vendor/own");
    expect(viewRequestId(own)).toBe("other-model");
  });

  test("a preset without a catalog request_model falls back to its id", () => {
    const own = { id: "deepseek-flash", preset: MODELS[5] };
    expect(viewBaseRequestId(own)).toBe("deepseek-flash");
  });

  test("all visible LLM models cross visible providers in registry order", () => {
    const cfg = config({
      deepseek: { llm: { models: [{ id: "deepseek-flash" }] } },
      bytedance: { llm: { models: [{ id: "doubao-seed-1-6" }] } },
    });
    expect(allVisibleLlmModels(cfg, PROVIDERS, MODELS).map(({ model }) => model.id)).toEqual([
      "doubao-seed-1-6",
      "deepseek-flash",
    ]);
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
    ["mandatory, no tiers to choose", { mandatory: true }, "default"],
    ["mandatory, any tier accepted", { mandatory: true, supported_efforts: null }, "low"],
    [
      "mandatory, no low",
      { mandatory: true, supported_efforts: ["xhigh", "high", "medium"] },
      "default",
    ],
    ["a list without off", { mandatory: false, supported_efforts: ["high"] }, "default"],
  ])("the catalog decides the automatic step from %s", (_name, reasoning, expected) => {
    expect(catalogAutoStep(reasoning)).toBe(expected);
  });

  test("a typed tier ignores case and surrounding space", () => {
    expect(parseReasoningEffort(" Low ")).toBe("low");
    expect(parseReasoningEffort("XHIGH")).toBe("xhigh");
    expect(parseReasoningEffort("on")).toBeUndefined();
    expect(parseReasoningEffort("default")).toBeUndefined();
    expect(parseReasoningEffort("ultra")).toBeUndefined();
    expect(parseReasoningEffort("")).toBeUndefined();
  });
});

describe("active selections", () => {
  test("read only a complete {provider, model_id} pair", () => {
    const cfg = config(
      { qwen: {}, bytedance: {} },
      {
        asr: { provider: "qwen", model_id: "qwen-asr-message" },
        llm: null,
      },
    );
    expect(activeAsrSelection(cfg)).toEqual({ provider: "qwen", model_id: "qwen-asr-message" });
    expect(activeLlmSelection(cfg)).toBeNull();
    expect(isModelActive(cfg, "asr", "qwen", "qwen-asr-message")).toBe(true);
    expect(isModelActive(cfg, "asr", "bytedance", "qwen-asr-message")).toBe(false);
    expect(isModelActive(cfg, "llm", "qwen", "qwen-asr-message")).toBe(false);
    expect(activeAsrSelection({ active: { asr: { provider: "qwen", model_id: "" } } })).toBeNull();
    expect(activeAsrSelection({ active: { asr: { provider: "" } } })).toBeNull();
    expect(activeAsrSelection({})).toBeNull();
  });
});

describe("config patches", () => {
  test("adding a provider creates an empty entry and leaves the original untouched", () => {
    const original = config({ bytedance: { llm: { models: [{ id: "doubao-seed-1-6" }] } } });
    const next = withAddedProvider(original, "qwen");
    expect(rec(next.providers).qwen).toEqual({});
    expect(rec(rec(next.providers).bytedance)).toEqual({
      llm: { models: [{ id: "doubao-seed-1-6" }] },
    });
    expect(rec(next).active).toEqual({});
    expect(rec(original.providers)).not.toHaveProperty("qwen");
  });

  test("adding an existing provider changes nothing", () => {
    const original = config({ qwen: { credentials: { api_key: "k" } } });
    expect(withAddedProvider(original, "qwen")).toEqual(original);
  });

  test("credentials are written in their declared scope only", () => {
    const base = config({
      qwen: { credentials: { api_key: "k" }, asr: { credentials: { url: "u" } } },
    });
    const shared = withCredential(base, "qwen", "shared", "api_key", "");
    expect(credentialValues(shared, "qwen", "shared")).toEqual({ api_key: "" });
    expect(credentialValues(shared, "qwen", "asr")).toEqual({ url: "u" });
    const asr = withCredential(base, "qwen", "asr", "url", "");
    expect(credentialValues(asr, "qwen", "asr")).toEqual({ url: "" });
    expect(credentialValues(asr, "qwen", "shared")).toEqual({ api_key: "k" });
    const llm = withCredential(asr, "qwen", "llm", "url", "https://relay.example/v1");
    expect(credentialValues(llm, "qwen", "llm")).toEqual({ url: "https://relay.example/v1" });
    expect(credentialValues(llm, "qwen", "shared")).toEqual({ api_key: "k" });
    expect(rec(rec(asr.providers).qwen)).not.toHaveProperty("llm");
    expect(rec(rec(shared.providers).qwen)).not.toHaveProperty("llm");
  });

  test("writing a credential to a provider that is not added creates its entry", () => {
    const next = withCredential({}, "elevenlabs", "asr", "api_key", "k");
    expect(credentialValues(next, "elevenlabs", "asr")).toEqual({ api_key: "k" });
    expect(addedProviderIds(next)).toEqual(["elevenlabs"]);
  });

  test("selecting writes the pair; clearing writes null and keeps the other capability", () => {
    const base = config({}, { asr: { provider: "qwen", model_id: "qwen-asr-message" }, llm: null });
    const llm = withActiveSelection(base, "llm", {
      provider: "bytedance",
      model_id: "doubao-seed-1-6",
    });
    expect(rec(llm.active)).toEqual({
      asr: { provider: "qwen", model_id: "qwen-asr-message" },
      llm: { provider: "bytedance", model_id: "doubao-seed-1-6" },
    });
    const cleared = withActiveSelection(llm, "asr", null);
    expect(rec(cleared.active)).toEqual({
      asr: null,
      llm: { provider: "bytedance", model_id: "doubao-seed-1-6" },
    });
    const fresh = withActiveSelection({}, "asr", { provider: "qwen", model_id: "m" });
    expect(rec(fresh.active)).toEqual({ asr: { provider: "qwen", model_id: "m" }, llm: null });
  });

  test("adding or editing a model keeps order, other entries and explicit empty params", () => {
    const base = config({
      qwen: {
        asr: {
          models: [{ id: "first", params: { language: "" } }, { id: "second" }],
        },
      },
    });
    const added = withAddedModel(base, "qwen", "asr", { id: "third" });
    expect(rec(rec(rec(added.providers).qwen).asr).models).toEqual([
      { id: "first", params: { language: "" } },
      { id: "second" },
      { id: "third" },
    ]);
    const edited = withModelEntry(added, "qwen", "asr", {
      id: "first",
      name: "First",
      request_model: "vendor/first",
      params: { language: "" },
    });
    expect(rec(rec(rec(edited.providers).qwen).asr).models).toEqual([
      { id: "first", name: "First", request_model: "vendor/first", params: { language: "" } },
      { id: "second" },
      { id: "third" },
    ]);
  });

  test("model params and request_model can be set and cleared independently", () => {
    const base = config({
      openrouter: {
        asr: { models: [{ id: "openrouter-a", request_model: "a", params: { temperature: 0.2 } }] },
      },
    });
    const patched = withModelParams(base, "openrouter", "asr", "openrouter-a", {
      language: "",
      temperature: 0.5,
    });
    expect(rec(rec(rec(patched.providers).openrouter).asr).models).toEqual([
      { id: "openrouter-a", request_model: "a", params: { language: "", temperature: 0.5 } },
    ]);
    const clearedParams = withModelParams(patched, "openrouter", "asr", "openrouter-a", undefined);
    expect(rec(rec(rec(clearedParams.providers).openrouter).asr).models).toEqual([
      { id: "openrouter-a", request_model: "a" },
    ]);
    const emptyParams = withModelParams(clearedParams, "openrouter", "asr", "openrouter-a", {});
    expect(rec(rec(rec(emptyParams.providers).openrouter).asr).models).toEqual([
      { id: "openrouter-a", request_model: "a" },
    ]);
    const renamed = withModelRequestModel(
      base,
      "openrouter",
      "asr",
      "openrouter-a",
      "  vendor/b  ",
    );
    expect(rec(rec(rec(renamed.providers).openrouter).asr).models).toEqual([
      { id: "openrouter-a", request_model: "vendor/b", params: { temperature: 0.2 } },
    ]);
    const clearedModel = withModelRequestModel(renamed, "openrouter", "asr", "openrouter-a", " ");
    expect(rec(rec(rec(clearedModel.providers).openrouter).asr).models).toEqual([
      { id: "openrouter-a", params: { temperature: 0.2 } },
    ]);
  });

  test("removing a model drops its entry and params and clears only its own selection", () => {
    const base = config(
      {
        bytedance: {
          asr: { models: [{ id: "doubao-streaming", params: { language: "" } }] },
          llm: { models: [{ id: "doubao-seed-1-6" }, { id: "doubao-seed-1-6-flash" }] },
        },
        deepseek: { llm: { models: [{ id: "deepseek-flash" }] } },
      },
      {
        asr: { provider: "bytedance", model_id: "doubao-streaming" },
        llm: { provider: "bytedance", model_id: "doubao-seed-1-6" },
      },
    );
    const removedAsr = withRemovedModel(base, "bytedance", "asr", "doubao-streaming");
    expect(rec(rec(rec(removedAsr.providers).bytedance).asr).models).toEqual([]);
    expect(rec(removedAsr.active)).toEqual({
      asr: null,
      llm: { provider: "bytedance", model_id: "doubao-seed-1-6" },
    });
    const removedOther = withRemovedModel(base, "bytedance", "llm", "doubao-seed-1-6-flash");
    expect(rec(removedOther.active)).toEqual(rec(base.active));
    expect(rec(rec(rec(removedOther.providers).bytedance).llm).models).toEqual([
      { id: "doubao-seed-1-6" },
    ]);
    const removedLast = withRemovedModel(base, "deepseek", "llm", "deepseek-flash");
    expect(rec(rec(rec(removedLast.providers).deepseek).llm).models).toEqual([]);
    expect(rec(rec(removedLast.providers).deepseek)).toHaveProperty("llm");
  });

  test("removing a provider clears all of its config and its selections, selecting nothing else", () => {
    const base = config(
      {
        bytedance: { credentials: {}, asr: { models: [{ id: "doubao-streaming" }] } },
        deepseek: { llm: { models: [{ id: "deepseek-flash" }] } },
      },
      {
        asr: { provider: "bytedance", model_id: "doubao-streaming" },
        llm: { provider: "deepseek", model_id: "deepseek-flash" },
      },
    );
    const next = withoutProvider(base, "bytedance");
    expect(rec(next.providers)).not.toHaveProperty("bytedance");
    expect(rec(next.providers)).toHaveProperty("deepseek");
    expect(rec(next.active)).toEqual({
      asr: null,
      llm: { provider: "deepseek", model_id: "deepseek-flash" },
    });
    const other = withoutProvider(base, "deepseek");
    expect(rec(other.active)).toEqual({
      asr: { provider: "bytedance", model_id: "doubao-streaming" },
      llm: null,
    });
  });

  test("removing a provider leaves selections of other providers and a missing active object alone", () => {
    const base = { providers: { qwen: {}, bytedance: {} } };
    const next = withoutProvider(base, "qwen");
    expect(next).toEqual({ providers: { bytedance: {} } });
    const activeElsewhere = config(
      { qwen: {}, bytedance: {} },
      { asr: { provider: "bytedance", model_id: "doubao-streaming" }, llm: null },
    );
    expect(rec(withoutProvider(activeElsewhere, "qwen").active)).toEqual({
      asr: { provider: "bytedance", model_id: "doubao-streaming" },
      llm: null,
    });
  });
});

test("customModelId mirrors the backend's slug sanitizing", () => {
  expect(customModelId("openai/whisper-large-v3")).toBe("openrouter-openai-whisper-large-v3");
  expect(customModelId(" Qwen/Qwen3-ASR:free ")).toBe("openrouter-qwen-qwen3-asr-free");
  expect(customModelId("--A_B--")).toBe("openrouter-a-b");
});

describe("credential URL and model revision helpers", () => {
  test("capabilityUrl normalizes the base address like the backend request URL", () => {
    const base = {
      providers: {
        bytedance: {
          llm: { credentials: { url: " https://relay.example/v1/ ", api_key: "k" } },
        },
        qwen: { credentials: { api_key: "k" } },
        openrouter: { credentials: { url: "https://openrouter.ai/api/v1/" } },
      },
    };
    expect(capabilityUrl(base, PROVIDERS[0], "llm")).toBe("https://relay.example/v1");
    expect(capabilityUrl({}, PROVIDERS[0], "llm")).toBe("https://ark.cn-beijing.volces.com/api/v3");
    // A blank stored value falls back to the catalog default.
    expect(capabilityUrl(base, PROVIDERS[1], "llm")).toBe(
      "https://maas.qianwenaiapi.com/compatible-mode/v1",
    );
    expect(capabilityUrl(base, PROVIDERS[4], "asr")).toBe("https://openrouter.ai/api/v1");
    expect(capabilityUrl(base, PROVIDERS[3], "asr")).toBe("");
  });

  test("modelRevision reads the token of one entry from runtime data", () => {
    const runtime = { modelRevisions: { "llm:bytedance:chosen": 4, "asr:qwen:m": "7" } };
    expect(modelRevision(runtime, "llm", "bytedance", "chosen")).toBe(4);
    expect(modelRevision(runtime, "asr", "qwen", "m")).toBeUndefined();
    expect(modelRevision(runtime, "llm", "bytedance", "missing")).toBeUndefined();
    expect(modelRevision(undefined, "llm", "bytedance", "chosen")).toBeUndefined();
  });
});

describe("editing saved LLM entries without dropping private parameters", () => {
  const base = {
    providers: {
      qwen: {
        credentials: { api_key: "k" },
        llm: {
          models: [
            {
              id: "m1",
              name: "Old name",
              request_model: "vendor/old",
              extra_entry_field: "kept",
              params: {
                temperature: 0.2,
                unknown_option: true,
                auto_reasoning_effort: "low",
              },
            },
          ],
        },
      },
    },
  };

  test("a rename keeps unknown params and drops only the backend-owned step", () => {
    const view = llmModelViews(base, "qwen", [])[0];
    expect(view.params).toEqual({ temperature: 0.2 });
    expect(view.autoReasoningStep).toBe("low");
    const next = withLlmEntryEdit(base, "qwen", { ...toModelEntry(view), name: "New name" });
    expect(rec(rec(rec(rec(next.providers).qwen).llm).models as Rec[])[0]).toEqual({
      id: "m1",
      name: "New name",
      request_model: "vendor/old",
      extra_entry_field: "kept",
      params: { temperature: 0.2, unknown_option: true },
    });
  });

  test("an explicit empty params map survives a rename", () => {
    const empty = {
      providers: { qwen: { llm: { models: [{ id: "m1", params: {} }] } } },
    };
    const view = llmModelViews(empty, "qwen", [])[0];
    expect(view.params).toBeUndefined();
    const next = withLlmEntryEdit(empty, "qwen", { ...toModelEntry(view), name: "Renamed" });
    const entry = rec(rec(rec(rec(next.providers).qwen).llm).models as Rec[])[0];
    expect(entry).toEqual({ id: "m1", name: "Renamed", params: {} });
    expect(Object.hasOwn(entry, "params")).toBe(true);
  });

  test("changing a known parameter still keeps unknown ones", () => {
    const view = llmModelViews(base, "qwen", [])[0];
    const next = withLlmEntryEdit(base, "qwen", {
      ...toModelEntry(view),
      params: { ...view.params, temperature: 0.6 },
    });
    const entry = rec(rec(rec(rec(next.providers).qwen).llm).models as Rec[])[0];
    expect(rec(entry.params)).toEqual({ temperature: 0.6, unknown_option: true });
  });

  test("editing a missing LLM entry does not add it back", () => {
    const next = withLlmEntryEdit(base, "qwen", { id: "gone", name: "Old name" });
    expect(rec(rec(rec(rec(next.providers).qwen).llm).models as Rec[])).toEqual([
      {
        id: "m1",
        name: "Old name",
        request_model: "vendor/old",
        extra_entry_field: "kept",
        params: {
          temperature: 0.2,
          unknown_option: true,
          auto_reasoning_effort: "low",
        },
      },
    ]);
  });

  test("a rename keeps parameters the dialog cannot display", () => {
    const config = {
      providers: {
        qwen: {
          llm: {
            models: [
              {
                id: "m1",
                params: {
                  reasoning_effort: "ultra",
                  temperature: 0.2,
                  max_tokens: "800",
                  unknown_option: true,
                  auto_reasoning_effort: "low",
                },
              },
            ],
          },
        },
      },
    };
    const view = llmModelViews(config, "qwen", [])[0];
    expect(view.params).toEqual({ temperature: 0.2 });
    const next = withLlmEntryEdit(config, "qwen", { ...toModelEntry(view), name: "Renamed" });
    const entry = rec(rec(rec(rec(next.providers).qwen).llm).models as Rec[])[0];
    expect(entry).toEqual({
      id: "m1",
      name: "Renamed",
      params: {
        reasoning_effort: "ultra",
        temperature: 0.2,
        max_tokens: "800",
        unknown_option: true,
      },
    });
  });

  test("changing a known parameter keeps unshown values of other fields", () => {
    const config = {
      providers: {
        qwen: {
          llm: {
            models: [{ id: "m1", params: { reasoning_effort: "ultra", temperature: 0.2 } }],
          },
        },
      },
    };
    const view = llmModelViews(config, "qwen", [])[0];
    const next = withLlmEntryEdit(config, "qwen", {
      ...toModelEntry(view),
      params: { temperature: 0.6 },
    });
    const entry = rec(rec(rec(rec(next.providers).qwen).llm).models as Rec[])[0];
    expect(rec(entry.params)).toEqual({ reasoning_effort: "ultra", temperature: 0.6 });
  });

  test("reset clears request_model and params but keeps the name", () => {
    const next = withLlmEntryReset(base, "qwen", "m1");
    const entry = rec(rec(rec(rec(next.providers).qwen).llm).models as Rec[])[0];
    expect(entry).toEqual({ id: "m1", name: "Old name", extra_entry_field: "kept" });
    expect(Object.hasOwn(entry, "params")).toBe(false);
    expect(Object.hasOwn(entry, "request_model")).toBe(false);
  });

  test("an LLM custom id that names an ASR catalog entry has no LLM preset", () => {
    const config = {
      providers: { qwen: { llm: { models: [{ id: "qwen-asr-streaming" }] } } },
    };
    const presets: RegistryModel[] = [
      {
        id: "qwen-asr-streaming",
        provider: "qwen",
        type: "online",
        category: "asr",
        engine: "qwen-asr",
        name: "ASR",
        default_config: { language_hints: [] },
      },
    ];
    const view = llmModelViews(config, "qwen", presets)[0];
    expect(view.id).toBe("qwen-asr-streaming");
    expect(view.preset).toBeUndefined();
    expect(viewRequestId(view)).toBe("qwen-asr-streaming");
  });
});
