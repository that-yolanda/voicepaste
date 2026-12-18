import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { AsrModelConfigModal } from "@/settings/components/models/ModelConfigModal";
import type { AsrDefaults } from "@/settings/lib/model";
import { ProviderDetailPage } from "@/settings/pages/models/ProviderDetailPage";
import type { RegistryModel, RegistryProvider } from "@/settings/types/models";
import registry from "../../../registry.json";

type Rec = Record<string, unknown>;
const rec = (value: unknown): Rec =>
  (value && typeof value === "object" ? (value as Rec) : {}) as Rec;

const mocks = vi.hoisted(() => ({
  config: {} as Record<string, unknown>,
  runtime: {} as Record<string, unknown>,
  save: vi.fn(),
  refresh: vi.fn(),
  replace: vi.fn(),
  runCommand: vi.fn(),
  listModels: vi.fn(),
  listAsrModels: vi.fn(),
  deleteModel: vi.fn(),
  deleteLocalAsrModel: vi.fn(),
  downloadModel: vi.fn(),
  registryChange: vi.fn(),
  testModel: vi.fn(),
  cancelTest: vi.fn(),
  recordStep: vi.fn(),
  openExternal: vi.fn().mockResolvedValue(undefined),
  downloadedChange: vi.fn(),
  onBack: vi.fn(),
}));
vi.mock("@/settings/SettingsProvider", () => ({
  useSettings: () => ({
    settings: { parsedConfig: mocks.config, runtime: mocks.runtime },
    refresh: mocks.refresh,
    replaceConfig: mocks.replace,
    runConfigCommand: mocks.runCommand,
  }),
}));
vi.mock("@/settings/bridge", () => ({
  saveConfigObject: mocks.save,
  openExternalUrl: mocks.openExternal,
  deleteModel: mocks.deleteModel,
  deleteLocalAsrModel: mocks.deleteLocalAsrModel,
  downloadModel: mocks.downloadModel,
  listLlmModels: mocks.listModels,
  listAsrModels: mocks.listAsrModels,
  testModel: mocks.testModel,
  cancelModelTest: mocks.cancelTest,
  recordAutoReasoningStep: mocks.recordStep,
}));
const models = registry.models as RegistryModel[];
const providers = registry.providers as RegistryProvider[];
const bytedance = providers.find((p) => p.id === "bytedance") as RegistryProvider;
const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
const local = providers.find((p) => p.id === "local_asr") as RegistryProvider;
const openrouter = providers.find((p) => p.id === "openrouter") as RegistryProvider;
const vad = models.find((m) => m.id === "silero-vad") as RegistryModel;
const defaults = {
  ...registry.defaults.asr,
  vad: { ...registry.defaults.vad, threshold: 0.7 },
} as AsrDefaults;

/** Keys of every model entry in `config`, as the runtime revision map spells them. */
function modelKeys(config: Rec): string[] {
  const keys: string[] = [];
  for (const [providerId, provider] of Object.entries(rec(config.providers))) {
    for (const capability of ["asr", "llm"]) {
      const block = rec(rec(provider)[capability]);
      const entries = Array.isArray(block.models) ? (block.models as Rec[]) : [];
      for (const entry of entries) {
        if (typeof entry.id === "string" && entry.id) {
          keys.push(`${capability}:${providerId}:${entry.id}`);
        }
      }
    }
  }
  return keys;
}

let revisionCounter = 0;

/** Backend-like revisions: existing tokens stay, new entries get a fresh one. */
function nextRevisions(config: Rec): Record<string, number> {
  const revisions: Record<string, number> = {};
  for (const [key, value] of Object.entries(rec(rec(mocks.runtime.modelRevisions)))) {
    if (typeof value === "number") revisions[key] = value;
  }
  for (const key of modelKeys(config)) {
    if (revisions[key] === undefined) revisionCounter += 1;
    if (revisions[key] === undefined) revisions[key] = revisionCounter;
  }
  return revisions;
}

function ensureRuntimeRevisions() {
  mocks.runtime = { ...mocks.runtime, modelRevisions: nextRevisions(mocks.config) };
}

function detailNode(provider: RegistryProvider, registryModels = models) {
  return (
    <ProviderDetailPage
      provider={provider}
      providers={providers}
      models={registryModels}
      asrDefaults={defaults}
      downloaded={[
        vad.id,
        ...registryModels
          .filter((m) => m.provider === "local_asr" && m.category === "asr")
          .map((m) => m.id),
      ]}
      downloadProgress={{}}
      onDownloadedChange={mocks.downloadedChange}
      onRegistryChange={mocks.registryChange}
      onBack={mocks.onBack}
    />
  );
}
function detail(provider: RegistryProvider, registryModels = models) {
  return render(detailNode(provider, registryModels));
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.save.mockReset().mockResolvedValue(undefined);
  mocks.refresh.mockReset().mockResolvedValue(undefined);
  mocks.runCommand.mockReset().mockImplementation(async (command: () => Promise<unknown>) => {
    await command();
    await mocks.refresh();
  });
  mocks.downloadedChange.mockReset().mockResolvedValue(undefined);
  mocks.registryChange.mockReset().mockImplementation(async () => models);
  mocks.deleteModel.mockReset().mockResolvedValue(undefined);
  mocks.deleteLocalAsrModel.mockReset().mockResolvedValue(undefined);
  mocks.downloadModel.mockReset().mockResolvedValue(undefined);
  mocks.config = {
    config_version: 2,
    app: {},
    audio: {
      asr_defaults: {
        rate: 48000,
        num_threads: 7,
        vad: { threshold: 0.7, min_speech_duration: 0.3 },
      },
    },
    providers: {},
    active: { asr: null, llm: null },
  };
  // Whole-config saves as the settings provider runs them: one at a time, and
  // each built from the config the one before it loaded.
  let queue: Promise<unknown> = Promise.resolve();
  mocks.replace.mockImplementation((build: (current: Rec) => unknown) => {
    const pending = queue.then(async () => {
      const next = build(mocks.config) as Rec;
      const revisions = nextRevisions(next);
      const result = {
        ok: true,
        parsedConfig: next,
        runtime: { ...rec(mocks.runtime), modelRevisions: revisions },
      };
      await mocks.save(next);
      mocks.runtime = { ...mocks.runtime, modelRevisions: revisions };
      await mocks.refresh();
      return result;
    });
    queue = pending.catch(() => {});
    return pending;
  });
  mocks.listModels.mockReset().mockResolvedValue({ data: [{ id: "model-a" }] });
  mocks.listAsrModels.mockReset().mockResolvedValue({ data: [] });
  mocks.testModel.mockReset().mockResolvedValue({ output: "Hello", elapsed_ms: 1000 });
  mocks.cancelTest.mockReset().mockResolvedValue(undefined);
  mocks.recordStep.mockReset().mockResolvedValue(true);
  mocks.runtime = {};
  revisionCounter = 0;
});
afterEach(cleanup);

/** A request that answers only once `answer` is called. */
function pendingAnswer<T>() {
  let answer: ((value: T) => void) | undefined;
  const promise = new Promise<T>((resolve) => {
    answer = resolve;
  });
  return { promise, answer: (value: T) => answer?.(value) };
}

/** Let every pending promise continuation run before looking at what it did. */
const settleAnswers = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

/** Let saves land: the config takes them and the page re-renders. */
function letSavesApply(view: ReturnType<typeof detail>, provider: RegistryProvider) {
  mocks.save.mockImplementation(async (next) => {
    mocks.config = next;
  });
  mocks.refresh.mockImplementation(async () => {
    view.rerender(detailNode(provider));
  });
}

/** Let the backend record reasoning steps, as it does after a detection. */
function letBackendRecord(view: ReturnType<typeof detail>, provider: RegistryProvider) {
  letSavesApply(view, provider);
  mocks.recordStep.mockImplementation(
    async (providerId: string, entryId: string, _modelId: string | null, step: string | null) => {
      const providersMap = { ...rec(mocks.config.providers) };
      const providerCfg = { ...rec(providersMap[providerId]) };
      const llm = { ...rec(providerCfg.llm) };
      const entries = Array.isArray(llm.models) ? (llm.models as Rec[]) : [];
      llm.models = entries.map((entry) => {
        if (entry.id !== entryId) return entry;
        const params = { ...rec(entry.params) };
        if (step) params.auto_reasoning_effort = step;
        else delete params.auto_reasoning_effort;
        return { ...entry, params: Object.keys(params).length > 0 ? params : undefined };
      });
      providerCfg.llm = llm;
      providersMap[providerId] = providerCfg;
      mocks.config = { ...mocks.config, providers: providersMap };
    },
  );
}

/** Hold the next save until the returned function is called. */
function holdNextSave() {
  let written: (() => void) | undefined;
  const held = new Promise<void>((resolve) => {
    written = resolve;
  });
  mocks.save.mockImplementationOnce(async (next) => {
    await held;
    mocks.config = next;
  });
  return () => written?.();
}

type SavedEntry = {
  id: string;
  name?: string;
  request_model?: string;
  params?: Record<string, unknown>;
};

/**
 * Open the saved LLM models of a provider, then the first one's dialog; saves
 * update the config and re-render.
 */
function openSavedLlmModel(
  view: ReturnType<typeof detail>,
  params?: Record<string, unknown>,
  provider: RegistryProvider = bytedance,
  entries: SavedEntry[] = [{ id: "chosen", params }],
) {
  const providerEntries = entries.map((entry) => ({
    ...entry,
    params: entry.params && Object.keys(entry.params).length > 0 ? entry.params : undefined,
  }));
  mocks.config = {
    ...mocks.config,
    providers: {
      ...rec(mocks.config.providers),
      [provider.id]: { llm: { models: providerEntries } },
    },
    active: {
      asr: null,
      llm: { provider: "deepseek", model_id: "elsewhere" },
    },
  };
  ensureRuntimeRevisions();
  letSavesApply(view, provider);
  // A provider that only does LLM shows its models without tabs; nothing else
  // would render the models just put into the config.
  const llmTab = screen.queryByRole("tab", { name: "大语言" });
  if (llmTab) fireEvent.click(llmTab);
  else view.rerender(detailNode(provider));
  fireEvent.click(screen.getByRole("button", { name: `配置 ${entries[0].id}` }));
  return () => within(screen.getByRole("dialog"));
}

/** The reasoning field of an LLM model dialog. */
function reasoningField(dialog: ReturnType<typeof within>) {
  return dialog.getByRole("textbox", { name: "推理" });
}

/** Leave the reasoning field with `text` typed, which is what commits it. */
function typeTier(field: HTMLElement, text: string) {
  fireEvent.change(field, { target: { value: text } });
  fireEvent.blur(field);
}

/** Change the request string of the saved model and leave the field, which saves it. */
function rebind(dialog: () => ReturnType<typeof within>, modelId: string) {
  const id = dialog().getByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: modelId } });
  fireEvent.blur(id);
}

/** Start adding a custom LLM model of a provider, with all that "add" requires filled in. */
function openNewLlmModel(
  id = "new-model",
  name = "New LLM",
  provider: RegistryProvider = bytedance,
) {
  const view = detail(provider);
  if (screen.queryByRole("tab", { name: "大语言" })) {
    fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  }
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(screen.getByRole("button", { name: "添加自定义模型" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), { target: { value: id } });
  fireEvent.change(screen.getByRole("textbox", { name: "显示名称" }), { target: { value: name } });
  return Object.assign(() => within(screen.getByRole("dialog")), { view });
}

/** Pick `entry` from OpenRouter's model list, which adds it and opens it. */
async function addFromCatalog(
  entry: { id: string; reasoning?: unknown },
  source?: { url?: string; credentialRevision?: number },
) {
  mocks.listModels.mockResolvedValue({ data: [entry], ...(source ? { source } : {}) });
  if (screen.queryByRole("tab", { name: "大语言" })) {
    fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  }
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(await screen.findByRole("button", { name: entry.id }));
}

const GONE = () => expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

/* ======================================================================
   Provider shell, credentials and tabs
   ====================================================================== */

test("openrouter add-model auto-fetches the online ASR catalog", async () => {
  mocks.listAsrModels.mockResolvedValue({
    data: [{ id: "qwen/qwen3-asr-1.7b", name: "Qwen3 ASR 1.7B · $0.00045/min" }],
  });
  detail(openrouter);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listAsrModels).toHaveBeenCalledWith("openrouter"));
});

test("refreshes settings when the OpenRouter catalog clears the selected model", async () => {
  mocks.listAsrModels.mockResolvedValueOnce({ data: [], selectionCleared: true });
  detail(openrouter);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalledOnce());
});

test("Volcengine exposes distinct ASR and LLM addresses with catalog defaults", async () => {
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  const asrUrl = screen.getByPlaceholderText("wss://openspeech.bytedance.com/api/v3/sauc");
  expect(asrUrl).toHaveValue("");
  fireEvent.change(asrUrl, { target: { value: "wss://example.com/sauc" } });
  fireEvent.blur(asrUrl);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(
    rec(rec(rec(mocks.save.mock.calls.at(-1)?.[0].providers).bytedance).asr).credentials,
  ).toEqual({ url: "wss://example.com/sauc" });

  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  const llmUrl = screen.getByPlaceholderText("https://ark.cn-beijing.volces.com/api/v3");
  expect(llmUrl).toHaveValue("");
  fireEvent.change(llmUrl, { target: { value: "https://example.com/v1" } });
  fireEvent.blur(llmUrl);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(rec(saved.providers).bytedance).llm).credentials).toEqual({
    url: "https://example.com/v1",
  });
  expect(rec(rec(rec(saved.providers).bytedance).asr).credentials).toEqual({
    url: "wss://example.com/sauc",
  });
});

test("an explicitly emptied credential is stored as an empty value", async () => {
  mocks.config.providers = {
    bytedance: { asr: { credentials: { url: "wss://example.com/sauc" } } },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  const asrUrl = screen.getByDisplayValue("wss://example.com/sauc");
  fireEvent.change(asrUrl, { target: { value: "" } });
  fireEvent.blur(asrUrl);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(
    rec(rec(rec(mocks.save.mock.calls.at(-1)?.[0].providers).bytedance).asr).credentials,
  ).toEqual({ url: "" });
});

test("Doubao shows v2 API key fields for new users and keeps the legacy auth mode", async () => {
  detail(bytedance);
  expect(screen.queryByText("鉴权方式")).not.toBeInTheDocument();
  expect(screen.queryByText("App ID")).not.toBeInTheDocument();
  expect(screen.queryByText("Access Token")).not.toBeInTheDocument();
  cleanup();

  mocks.config.providers = {
    bytedance: { asr: { credentials: { app_id: "app", auth_mode: "legacy" } } },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  expect(screen.getByText("鉴权方式")).toBeInTheDocument();
  expect(screen.getByText("App ID")).toBeInTheDocument();
  expect(screen.getByText("Access Token")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "新版" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(
    rec(rec(rec(mocks.save.mock.calls.at(-1)?.[0].providers).bytedance).asr).credentials,
  ).toEqual({ app_id: "app", auth_mode: "v2" });
});

test("Qwen shares its key across capabilities while each URL belongs to its tab", async () => {
  const asrEndpoint = "wss://maas.qianwenaiapi.com/api-ws/v1/inference";
  const llmEndpoint = "https://maas.qianwenaiapi.com/compatible-mode/v1";
  mocks.config.providers = {
    qwen: {
      credentials: { api_key: "qwen-shared-key" },
      asr: { credentials: { url: "wss://asr.example/inference" } },
    },
  };
  const view = detail(qwen);
  letSavesApply(view, qwen);
  expect(screen.getByDisplayValue("qwen-shared-key")).toHaveAttribute("type", "password");
  const asrUrl = screen.getByDisplayValue("wss://asr.example/inference");
  expect(screen.getByPlaceholderText(asrEndpoint)).toBeInTheDocument();
  fireEvent.focus(screen.getByRole("button", { name: "URL说明" }));
  expect(screen.getByRole("tooltip")).toHaveTextContent("平台、地域和业务空间");
  fireEvent.change(asrUrl, { target: { value: "wss://custom.example/asr" } });
  fireEvent.blur(asrUrl);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  let saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(saved.providers).qwen)).toMatchObject({
    credentials: { api_key: "qwen-shared-key" },
    asr: { credentials: { url: "wss://custom.example/asr" } },
  });
  expect(rec(rec(rec(saved.providers).qwen).llm)).toEqual({});

  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  // The shared key is shown once, independent of the selected tab.
  expect(screen.getAllByDisplayValue("qwen-shared-key")).toHaveLength(1);
  const llmUrl = screen.getByPlaceholderText(llmEndpoint);
  expect(llmUrl).toHaveValue("");
  fireEvent.focus(screen.getByRole("button", { name: "URL说明" }));
  expect(screen.getByRole("tooltip")).toHaveTextContent("配置教程");
  fireEvent.change(llmUrl, { target: { value: "https://relay.example/v1" } });
  fireEvent.blur(llmUrl);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(saved.providers).qwen)).toMatchObject({
    credentials: { api_key: "qwen-shared-key" },
    asr: { credentials: { url: "wss://custom.example/asr" } },
    llm: { credentials: { url: "https://relay.example/v1" } },
  });
});

test("the panel reads from provider-wide actions and key down to each tab", () => {
  const before = (a: Element, b: Element) =>
    expect(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  mocks.config.providers = {
    qwen: {
      credentials: { api_key: "qwen-shared-key" },
      asr: { credentials: { url: "wss://asr.example/inference" } },
    },
  };
  const view = detail(qwen);
  const remove = screen.getByRole("button", { name: "移除" });
  const key = screen.getByDisplayValue("qwen-shared-key");
  const tabs = screen.getByRole("tablist");
  before(screen.getByRole("button", { name: /配置教程|申请 API Key/ }), tabs);
  before(remove, key);
  before(key, tabs);
  before(tabs, screen.getByDisplayValue("wss://asr.example/inference"));
  view.unmount();

  // Without shared fields the actions come straight before the tabs.
  detail(bytedance);
  const doubaoTabs = screen.getByRole("tablist");
  before(screen.getByRole("button", { name: "移除" }), doubaoTabs);
  const regions = document.querySelectorAll('[aria-label="接入凭证"]');
  expect(regions).toHaveLength(1);
  before(doubaoTabs, regions[0]);
});

test("shared API keys are saved under the provider's shared credentials", async () => {
  const provider: RegistryProvider = {
    ...bytedance,
    capabilities: ["llm"],
    credentials: {
      shared: { fields: [{ key: "api_key", type: "password" }] },
    },
  };
  const view = detail(provider);
  letSavesApply(view, provider);
  const input = view.container.querySelector('input[type="password"]') as HTMLInputElement;
  fireEvent.change(input, { target: { value: "shared-test-key" } });
  fireEvent.blur(input);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  expect(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance)).toEqual({
    credentials: { api_key: "shared-test-key" },
  });
});

test("provider help follows the selected capability", () => {
  detail(bytedance);
  fireEvent.click(screen.getByRole("button", { name: "配置教程" }));
  expect(mocks.openExternal).toHaveBeenLastCalledWith("https://voicepaste.dev/docs/api/volcengine");
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "配置教程" }));
  expect(mocks.openExternal).toHaveBeenLastCalledWith(
    "https://voicepaste.dev/docs/api/volcengine#text-models",
  );
});

test("removing a provider clears its config and selections without selecting another", async () => {
  mocks.config.providers = {
    bytedance: { asr: { models: [{ id: "doubao-streaming" }] } },
    deepseek: { llm: { models: [{ id: "deepseek-flash" }] } },
  };
  mocks.config.active = {
    asr: { provider: "bytedance", model_id: "doubao-streaming" },
    llm: { provider: "bytedance", model_id: "other" },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  fireEvent.click(screen.getByRole("button", { name: "移除" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText(/已下载的本地模型文件会保留/)).toBeInTheDocument();
  fireEvent.click(dialog.getByRole("button", { name: "移除" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  const saved = mocks.save.mock.calls[0][0];
  expect(rec(saved.providers)).not.toHaveProperty("bytedance");
  expect(rec(saved.providers)).toHaveProperty("deepseek");
  expect(rec(saved.active)).toEqual({ asr: null, llm: null });
  await waitFor(() => expect(mocks.onBack).toHaveBeenCalledOnce());
});

/* ======================================================================
   ASR models
   ====================================================================== */

test.each([
  { button: "添加模型", useModel: false },
  { button: "添加并使用模型", useModel: true },
])("manual ASR $button saves the draft and returns to the list", async ({ button, useModel }) => {
  const added: RegistryModel = {
    id: "openrouter-vendor-new",
    category: "asr",
    provider: "openrouter",
    type: "online",
    engine: "openrouter",
    name: "New ASR",
    request_model: "vendor/new",
    custom: true,
    default_config: { language: "", temperature: 0 },
  };
  mocks.listAsrModels.mockResolvedValue({ data: [] });
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  mocks.registryChange.mockImplementation(async () => {
    view.rerender(detailNode(openrouter, [...models, added]));
    return [...models, added];
  });
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(screen.getByRole("button", { name: "添加自定义模型" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), {
    target: { value: "vendor/new" },
  });
  fireEvent.change(screen.getByRole("textbox", { name: "显示名称" }), {
    target: { value: "New ASR" },
  });
  fireEvent.change(screen.getByRole("textbox", { name: "语言" }), { target: { value: "en" } });
  fireEvent.change(screen.getByRole("spinbutton", { name: "采样温度" }), {
    target: { value: "0.4" },
  });
  const action = within(screen.getByRole("dialog")).getByRole("button", { name: button });
  if (!useModel) {
    mocks.save.mockRejectedValueOnce("Cannot save model");
    fireEvent.click(action);
    expect(await screen.findByText("Cannot save model")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Model ID" })).toHaveValue("vendor/new");
    expect(mocks.registryChange).not.toHaveBeenCalled();
  }
  fireEvent.click(action);
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(rec(saved.providers).openrouter).asr).models).toEqual([
    {
      id: "openrouter-vendor-new",
      name: "New ASR",
      request_model: "vendor/new",
      params: { language: "en", temperature: 0.4 },
    },
  ]);
  expect(saved.active).toEqual(
    useModel
      ? {
          asr: { provider: "openrouter", model_id: "openrouter-vendor-new" },
          llm: null,
        }
      : { asr: null, llm: null },
  );
  expect(screen.getByRole("button", { name: "配置 New ASR" })).toBeInTheDocument();
  expect(!!screen.queryByText("当前使用")).toBe(useModel);
});

test("adding a catalog ASR model saves the entry and reloads the registry", async () => {
  const added: RegistryModel = {
    id: "openrouter-qwen-qwen3-asr-1.7b",
    category: "asr",
    provider: "openrouter",
    type: "online",
    engine: "openrouter",
    name: "qwen/qwen3-asr-1.7b",
    request_model: "qwen/qwen3-asr-1.7b",
    custom: true,
    default_config: { language: "", temperature: 0 },
  };
  mocks.listAsrModels.mockResolvedValue({ data: [{ id: "qwen/qwen3-asr-1.7b" }] });
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  mocks.registryChange.mockImplementation(async () => {
    view.rerender(detailNode(openrouter, [...models, added]));
    return [...models, added];
  });
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(await screen.findByRole("button", { name: "qwen/qwen3-asr-1.7b" }));

  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).openrouter).asr).models).toEqual([
    {
      id: "openrouter-qwen-qwen3-asr-1.7b",
      name: "qwen/qwen3-asr-1.7b",
      request_model: "qwen/qwen3-asr-1.7b",
    },
  ]);
  expect(mocks.registryChange).toHaveBeenCalledOnce();
  expect(screen.getByRole("heading", { name: "模型配置" })).toBeInTheDocument();
});

test("removing a catalog ASR model removes the entry and clears its selection", async () => {
  const added: RegistryModel = {
    id: "openrouter-vendor-new",
    category: "asr",
    provider: "openrouter",
    type: "online",
    engine: "openrouter",
    name: "New ASR",
    request_model: "vendor/new",
    custom: true,
    default_config: { language: "", temperature: 0 },
  };
  mocks.config.providers = {
    openrouter: {
      asr: {
        models: [{ id: added.id, name: "New ASR", request_model: "vendor/new" }],
      },
    },
  };
  mocks.config.active = {
    asr: { provider: "openrouter", model_id: added.id },
    llm: null,
  };
  const view = render(detailNode(openrouter, [...models, added]));
  letSavesApply(view, openrouter);
  mocks.registryChange.mockImplementation(async () => {
    view.rerender(detailNode(openrouter, models));
    return models;
  });
  fireEvent.click(screen.getByRole("button", { name: "配置 New ASR" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "移除" }));

  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  const saved = mocks.save.mock.calls[0][0];
  expect(rec(rec(rec(saved.providers).openrouter).asr).models).toEqual([]);
  expect(rec(saved.active)).toEqual({ asr: null, llm: null });
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "配置 New ASR" })).not.toBeInTheDocument(),
  );
  expect(mocks.registryChange).toHaveBeenCalled();
  expect(mocks.deleteModel).not.toHaveBeenCalled();
});

test("removing a local ASR model asks the backend to delete files and entry together", async () => {
  const localModel = models.find(
    (model) => model.provider === "local_asr" && model.category === "asr",
  ) as RegistryModel;
  mocks.config.providers = {
    local_asr: { asr: { models: [{ id: localModel.id, params: { use_itn: false } }] } },
  };
  mocks.config.active = {
    asr: { provider: "local_asr", model_id: localModel.id },
    llm: null,
  };
  const view = render(detailNode(local, models));
  letSavesApply(view, local);
  fireEvent.click(screen.getByRole("button", { name: `配置 ${localModel.name}` }));
  fireEvent.click(screen.getByRole("button", { name: "删除模型文件" }));
  await waitFor(() =>
    expect(mocks.deleteLocalAsrModel).toHaveBeenCalledWith("local_asr", localModel.id),
  );
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalled());
  expect(mocks.deleteModel).not.toHaveBeenCalled();
  expect(mocks.save).not.toHaveBeenCalled();
  expect(mocks.downloadedChange).toHaveBeenCalled();
});

test("a failed local model deletion leaves the entry and selection to the backend", async () => {
  const localModel = models.find(
    (model) => model.provider === "local_asr" && model.category === "asr",
  ) as RegistryModel;
  mocks.deleteLocalAsrModel.mockRejectedValueOnce("Cannot delete the model");
  mocks.config.providers = {
    local_asr: { asr: { models: [{ id: localModel.id }] } },
  };
  mocks.config.active = {
    asr: { provider: "local_asr", model_id: localModel.id },
    llm: null,
  };
  render(detailNode(local, models));
  fireEvent.click(screen.getByRole("button", { name: `配置 ${localModel.name}` }));
  fireEvent.click(screen.getByRole("button", { name: "删除模型文件" }));
  expect(await screen.findByText("Cannot delete the model")).toBeInTheDocument();
  expect(mocks.deleteLocalAsrModel).toHaveBeenCalledWith("local_asr", localModel.id);
  expect(mocks.save).not.toHaveBeenCalled();
  expect(mocks.refresh).not.toHaveBeenCalled();
  expect(mocks.downloadedChange).not.toHaveBeenCalled();
});

test("OpenRouter request model is edited as the entry's request_model", async () => {
  const added: RegistryModel = {
    id: "openrouter-vendor-new",
    category: "asr",
    provider: "openrouter",
    type: "online",
    engine: "openrouter",
    name: "Custom ASR",
    request_model: "vendor/new",
    custom: true,
    default_config: { language: "", temperature: 0 },
  };
  mocks.config.providers = {
    openrouter: {
      asr: {
        models: [{ id: added.id, name: "Custom ASR", request_model: "vendor/new" }],
      },
    },
  };
  const view = render(detailNode(openrouter, [...models, added]));
  letSavesApply(view, openrouter);
  fireEvent.click(screen.getByRole("button", { name: "配置 Custom ASR" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.queryByText("显示名称")).not.toBeInTheDocument();
  const id = dialog.getByRole("textbox", { name: "Model ID" });
  expect(id).toHaveValue("vendor/new");
  fireEvent.change(id, { target: { value: "vendor/other" } });
  fireEvent.blur(id);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).openrouter).asr).models).toEqual([
    { id: added.id, name: "Custom ASR", request_model: "vendor/other" },
  ]);
  // Clearing the slug is ignored: the entry must keep naming the model it asks for.
  fireEvent.change(id, { target: { value: "" } });
  fireEvent.blur(id);
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(screen.getByRole("textbox", { name: "Model ID" })).toHaveValue("vendor/other");
});

test("selecting an ASR model writes the provider and model pair", async () => {
  mocks.config.providers = {
    bytedance: { asr: { models: [{ id: "doubao-streaming" }] } },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  fireEvent.click(screen.getByRole("button", { name: /配置 豆包/ }));
  fireEvent.click(screen.getByRole("button", { name: "使用模型" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(mocks.save.mock.calls.at(-1)?.[0].active).asr).toEqual({
    provider: "bytedance",
    model_id: "doubao-streaming",
  });
});

test("Doubao recognition mode is a model param; the provider address stays a base", async () => {
  mocks.config.providers = {
    bytedance: {
      asr: {
        credentials: { url: "wss://example.test/sauc" },
        models: [{ id: "doubao-streaming" }],
      },
    },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  expect(screen.getByDisplayValue("wss://example.test/sauc")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /配置 豆包/ }));
  const mode = screen.getByRole("combobox", { name: "识别方式" });
  expect(mode).toHaveValue("bigmodel_async");
  fireEvent.change(mode, { target: { value: "bigmodel_nostream" } });
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  const qwenBlock = rec(rec(rec(mocks.save.mock.calls.at(-1)?.[0].providers).bytedance).asr);
  expect(rec(qwenBlock.credentials).url).toBe("wss://example.test/sauc");
  expect(rec(rec(qwenBlock.models as Rec[])[0]).params).toEqual({
    recognition_mode: "bigmodel_nostream",
  });
  // Sentence recognition shows the language selector and hides live-only refinements.
  expect(screen.getByText("识别语言")).toBeInTheDocument();
  expect(screen.queryByText("两遍识别")).not.toBeInTheDocument();
});

test("Doubao resource ID remains editable in the model modal", () => {
  const onConfigChange = vi.fn();
  render(
    <AsrModelConfigModal
      model={models.find((m) => m.id === "doubao-streaming") as RegistryModel}
      asrDefaults={null}
      userConfig={{}}
      onClose={vi.fn()}
      onConfigChange={onConfigChange}
      onReset={vi.fn()}
      onRemove={vi.fn()}
      removeLabel="remove"
    />,
  );
  const option = screen.getByRole("option", { name: /volc.seedasr.sauc.concurrent/ });
  fireEvent.change(option.closest("select") as HTMLSelectElement, {
    target: { value: "volc.seedasr.sauc.concurrent" },
  });
  expect(onConfigChange).toHaveBeenCalledWith("doubao-streaming", {
    resource_id: "volc.seedasr.sauc.concurrent",
  });
});

test("Qwen model reset clears params while keeping provider credentials and other models", async () => {
  mocks.config.providers = {
    qwen: {
      credentials: { api_key: "qwen-shared-key" },
      asr: {
        credentials: { url: "wss://custom.example/asr" },
        models: [
          { id: "qwen-asr-message", params: { intermediate_result_enabled: false } },
          { id: "qwen-asr-streaming" },
        ],
      },
    },
  };
  mocks.config.active = {
    asr: { provider: "bytedance", model_id: "doubao-streaming" },
    llm: null,
  };
  const view = detail(qwen);
  letSavesApply(view, qwen);
  fireEvent.click(screen.getByRole("button", { name: "配置 Qwen ASR 3.1 Message" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText("实时中间结果")).toBeInTheDocument();
  expect(dialog.getByText("语义顺滑")).toBeInTheDocument();
  expect(dialog.queryByText("识别语言提示")).not.toBeInTheDocument();
  fireEvent.click(dialog.getByRole("button", { name: "恢复默认" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(saved.providers).qwen)).toMatchObject({
    credentials: { api_key: "qwen-shared-key" },
    asr: {
      credentials: { url: "wss://custom.example/asr" },
      models: [{ id: "qwen-asr-message" }, { id: "qwen-asr-streaming" }],
    },
  });
  expect(rec(saved.active).asr).toEqual({ provider: "bytedance", model_id: "doubao-streaming" });
});

test("editing Qwen settings keeps explicit values and only patches declared params", async () => {
  mocks.config.providers = {
    qwen: {
      asr: {
        models: [
          {
            id: "qwen-asr-message",
            params: { enable_ddc: false, intermediate_result_enabled: true },
          },
        ],
      },
    },
  };
  const view = detail(qwen);
  letSavesApply(view, qwen);
  fireEvent.click(screen.getByRole("button", { name: "配置 Qwen ASR 3.1 Message" }));
  const dialog = within(screen.getByRole("dialog"));
  const toggles = dialog.getAllByRole("checkbox");
  // enable_ddc is the second declared toggle and starts off from the saved value.
  expect(toggles[1]).not.toBeChecked();
  fireEvent.click(toggles[2]);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  const entry = rec(rec(rec(saved.providers).qwen).asr).models as Rec[];
  expect(rec(entry[0]).params).toMatchObject({
    enable_ddc: false,
    intermediate_result_enabled: true,
    keep_dialect: true,
  });
  expect(rec(entry[0]).params).not.toHaveProperty("disfluency_removal_enabled");
});

test("Qwen LLM credentials use the LLM URL field and stay independent from ASR", async () => {
  const audioSnapshot = {
    asr_defaults: {
      rate: 48000,
      num_threads: 7,
      vad: { threshold: 0.7, min_speech_duration: 0.3 },
    },
  };
  mocks.config.providers = {
    qwen: {
      credentials: { api_key: "qwen-shared-key" },
      asr: { credentials: { url: "wss://asr.example/inference" } },
      llm: { credentials: { url: "https://llm.example/v1" } },
    },
  };
  mocks.config.active = {
    asr: { provider: "qwen", model_id: "qwen-asr-message" },
    llm: { provider: "deepseek", model_id: "elsewhere" },
  };
  const view = detail(qwen);
  letSavesApply(view, qwen);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  expect(screen.getByDisplayValue("https://llm.example/v1")).toBeInTheDocument();
  expect(
    screen.getByPlaceholderText("https://maas.qianwenaiapi.com/compatible-mode/v1"),
  ).toBeInTheDocument();
  fireEvent.focus(screen.getByRole("button", { name: "URL说明" }));
  expect(screen.getByRole("tooltip")).toHaveTextContent("配置教程");
  const url = screen.getByDisplayValue("https://llm.example/v1");
  fireEvent.change(url, {
    target: { value: "https://workspace.cn-beijing.maas.aliyuncs.com/compatible-mode/v1" },
  });
  fireEvent.blur(url);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(saved.providers).qwen).llm).toEqual({
    credentials: {
      url: "https://workspace.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
    },
  });
  expect(rec(rec(saved.providers).qwen).asr).toEqual({
    credentials: { url: "wss://asr.example/inference" },
  });
  expect(rec(saved.active).llm).toEqual({ provider: "deepseek", model_id: "elsewhere" });
  expect(saved.audio).toEqual(audioSnapshot);
});

test("an LLM catalog response from an old address is discarded after the URL changes", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://a.example/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  const lookup = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => lookup.promise);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());

  const url = screen.getByDisplayValue("https://a.example/v1");
  fireEvent.change(url, { target: { value: "https://b.example/v1" } });
  fireEvent.blur(url);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());

  lookup.answer({
    data: [{ id: "old/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  await settleAnswers();
  expect(screen.queryByText("old/model")).not.toBeInTheDocument();
});

test("an LLM catalog response from an old key is discarded after the key changes", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://a.example/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  const lookup = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => lookup.promise);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());

  const key = screen.getByDisplayValue("key-a");
  fireEvent.change(key, { target: { value: "key-b" } });
  fireEvent.blur(key);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());

  lookup.answer({ data: [{ id: "old/model", reasoning: { mandatory: false } }] });
  await settleAnswers();
  expect(screen.queryByText("old/model")).not.toBeInTheDocument();
});

test("an LLM catalog result whose backend source differs is discarded", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://a.example/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  mocks.runtime = { credentialRevisions: { "llm:openrouter": 7 } };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  mocks.listModels.mockResolvedValueOnce({
    data: [{ id: "old/model" }],
    source: { url: "https://b.example/v1", credentialRevision: 7 },
  });
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());
  await settleAnswers();
  expect(screen.queryByText("old/model")).not.toBeInTheDocument();
});

test("an old LLM catalog cache is discarded after the URL changes", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://a.example/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  mocks.listModels.mockResolvedValueOnce({ data: [{ id: "old/model" }] });
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await screen.findByText("old/model");
  fireEvent.click(screen.getByRole("button", { name: "Close modal" }));

  const url = screen.getByDisplayValue("https://a.example/v1");
  fireEvent.change(url, { target: { value: "https://b.example/v1" } });
  fireEvent.blur(url);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());

  const nextList = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => nextList.promise);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledTimes(2));
  expect(screen.queryByText("old/model")).not.toBeInTheDocument();
  nextList.answer({ data: [{ id: "new/model" }] });
  expect(await screen.findByText("new/model")).toBeInTheDocument();
});

test("an old LLM catalog cache is discarded after the key changes", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://a.example/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  mocks.listModels.mockResolvedValueOnce({ data: [{ id: "old/model" }] });
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await screen.findByText("old/model");
  fireEvent.click(screen.getByRole("button", { name: "Close modal" }));

  const key = screen.getByDisplayValue("key-a");
  fireEvent.change(key, { target: { value: "key-b" } });
  fireEvent.blur(key);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());

  const nextList = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => nextList.promise);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledTimes(2));
  expect(screen.queryByText("old/model")).not.toBeInTheDocument();
});

test("an existing model's detection ignores the previous address's catalog", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://a.example/v1", api_key: "key-a" },
      llm: { models: [{ id: "chosen", request_model: "vendor/old" }] },
    },
  };
  mocks.config.active = { asr: null, llm: { provider: "openrouter", model_id: "chosen" } };
  mocks.runtime = { modelRevisions: { "llm:openrouter:chosen": 5 } };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  mocks.listModels.mockResolvedValueOnce({
    data: [{ id: "other/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await screen.findByText("other/model");
  fireEvent.click(screen.getByRole("button", { name: "Close modal" }));

  const url = screen.getByDisplayValue("https://a.example/v1");
  fireEvent.change(url, { target: { value: "https://b.example/v1" } });
  fireEvent.blur(url);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  mocks.runtime = { ...rec(mocks.runtime), credentialRevisions: { "llm:openrouter": 2 } };

  mocks.listModels.mockResolvedValueOnce({
    data: [{ id: "vendor/new", reasoning: { mandatory: false } }],
    source: { url: "https://b.example/v1", credentialRevision: 2 },
  });
  fireEvent.click(screen.getByRole("button", { name: "配置 chosen" }));
  const dialog = () => within(screen.getByRole("dialog"));
  rebind(dialog, "vendor/new");
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  expect(mocks.testModel).not.toHaveBeenCalled();
  expect(mocks.recordStep.mock.calls[0].slice(0, 4)).toEqual([
    "openrouter",
    "chosen",
    "vendor/new",
    null,
  ]);
});

test("Qwen LLM discovers and saves models through the add-model flow", async () => {
  mocks.config.providers = {
    qwen: { credentials: { api_key: "qwen-shared-key" } },
  };
  mocks.listModels.mockResolvedValue({ data: [{ id: "qwen3.8-flash", name: "Flash" }] });
  const view = detail(qwen);
  letSavesApply(view, qwen);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(await screen.findByRole("button", { name: "Flash" }));
  expect(mocks.listModels).toHaveBeenCalledWith("qwen");
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(rec(saved.providers).qwen).llm).models).toEqual([
    { id: "qwen3.8-flash", name: "Flash" },
  ]);
  expect(rec(rec(saved.providers).qwen).credentials).toEqual({ api_key: "qwen-shared-key" });
});

test("Qwen LLM tests a saved model without switching the active provider", async () => {
  mocks.config.providers = {
    qwen: {
      credentials: { api_key: "qwen-shared-key" },
      llm: { models: [{ id: "qwen3.8-flash", name: "Flash" }] },
    },
  };
  mocks.config.active = {
    asr: null,
    llm: { provider: "deepseek", model_id: "elsewhere" },
  };
  const view = detail(qwen);
  letSavesApply(view, qwen);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "配置 Flash" }));
  fireEvent.click(screen.getByRole("button", { name: "测试" }));
  await waitFor(() =>
    expect(mocks.testModel).toHaveBeenCalledWith(
      expect.objectContaining({
        providers: expect.objectContaining({
          qwen: expect.objectContaining({ credentials: { api_key: "qwen-shared-key" } }),
        }),
        active: expect.objectContaining({
          llm: { provider: "deepseek", model_id: "elsewhere" },
        }),
      }),
      "qwen",
      "qwen3.8-flash",
      "llm",
      expect.any(String),
    ),
  );
  expect(mocks.save).not.toHaveBeenCalled();
});

test("VAD reads shared values, writes there and resets without losing other defaults", async () => {
  detail(local);
  fireEvent.click(screen.getByRole("button", { name: "配置 Silero VAD" }));
  const threshold = screen
    .getAllByRole("spinbutton")
    .find((input) => (input as HTMLInputElement).value === "0.7") as HTMLElement;
  fireEvent.change(threshold, { target: { value: "0.6" } });
  fireEvent.blur(threshold);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  expect(rec(rec(mocks.save.mock.calls.at(-1)?.[0].audio).asr_defaults)).toEqual({
    rate: 48000,
    num_threads: 7,
    vad: { threshold: 0.6, min_speech_duration: 0.3 },
  });
  fireEvent.click(screen.getByRole("button", { name: "恢复默认" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  expect(rec(rec(mocks.save.mock.calls.at(-1)?.[0].audio).asr_defaults)).toEqual({
    rate: 48000,
    num_threads: 7,
  });
});

test("model information shows capabilities above languages without opening configuration", () => {
  mocks.config.providers = {
    qwen: { asr: { models: [{ id: "qwen-asr-message" }] } },
  };
  mocks.config.active = {
    asr: { provider: "qwen", model_id: "qwen-asr-message" },
    llm: null,
  };
  detail(qwen);
  fireEvent.focus(screen.getAllByRole("button", { name: "模型信息" })[0]);
  const tooltip = screen.getByRole("tooltip");
  expect(tooltip).toHaveTextContent("支持语言");
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

/* ======================================================================
   LLM models
   ====================================================================== */

test("the model footer can set the active LLM model without another save", async () => {
  mocks.config.providers = {
    bytedance: { llm: { models: [{ id: "chosen" }] } },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "配置 chosen" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.queryByRole("button", { name: /关闭|close/i })).not.toBeInTheDocument();
  const reset = dialog.getByRole("button", { name: "恢复默认" });
  const useModel = dialog.getByRole("button", { name: "使用模型" });
  expect(reset.previousElementSibling).toBe(dialog.getByRole("button", { name: "测试" }));
  expect(reset.parentElement).toContainElement(useModel);
  expect(dialog.queryByRole("button", { name: "保存" })).not.toBeInTheDocument();
  fireEvent.click(useModel);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(mocks.save.mock.calls.at(-1)?.[0].active).llm).toEqual({
    provider: "bytedance",
    model_id: "chosen",
  });
  fireEvent.click(screen.getByRole("button", { name: "Close modal" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(mocks.save).toHaveBeenCalledOnce();
});

test("model ID help opens a toast and redundant model hints are absent", () => {
  mocks.config.providers = {
    bytedance: { llm: { models: [{ id: "chosen" }] } },
  };
  detail(bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "配置 chosen" }));
  const description = "实际请求使用的模型标识。留空使用添加时的 Model ID 或预置值。";
  expect(screen.queryByText(description)).not.toBeInTheDocument();
  expect(screen.queryByText("推理参数")).not.toBeInTheDocument();
  expect(screen.queryByText(/仅显式设置的参数/)).not.toBeInTheDocument();
  const help = screen.getByRole("button", { name: "Model ID说明" });
  expect(
    screen.getByText("Model ID", { exact: true }).closest(".section-item-label"),
  ).toContainElement(help);
  expect(
    screen.getByRole("textbox", { name: "Model ID" }).closest(".section-item-action"),
  ).not.toContainElement(help);
  fireEvent.click(help);
  expect(screen.getByRole("dialog")).not.toContainElement(screen.getByText(description));
});

test("other dialogs close through the backdrop without a header close button", () => {
  detail(bytedance);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  expect(
    within(screen.getByRole("dialog")).queryByRole("button", { name: "Close modal" }),
  ).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Close modal" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

test("LLM test uses the latest edited snapshot without switching the active model", async () => {
  mocks.config.providers = {
    bytedance: { llm: { models: [{ id: "chosen" }] } },
  };
  mocks.config.active = {
    asr: null,
    llm: { provider: "deepseek", model_id: "elsewhere" },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "配置 chosen" }));
  const id = screen.getByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: "actual-request-model" } });
  fireEvent.blur(id);
  const testButton = screen.getByRole("button", { name: "测试" });
  fireEvent.click(testButton);
  const result = await screen.findByText("模型请求成功");
  expect(screen.queryByText("Hello")).not.toBeInTheDocument();
  expect(screen.getByRole("dialog")).not.toContainElement(result);
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.objectContaining({
      providers: expect.objectContaining({
        bytedance: expect.objectContaining({
          llm: expect.objectContaining({
            models: [
              expect.objectContaining({ id: "chosen", request_model: "actual-request-model" }),
            ],
          }),
        }),
      }),
      active: expect.objectContaining({
        llm: { provider: "deepseek", model_id: "elsewhere" },
      }),
    }),
    "bytedance",
    "chosen",
    "llm",
    expect.any(String),
  );
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

test("model test failures appear in a toast outside the dialog", async () => {
  mocks.testModel.mockRejectedValueOnce(new Error("test connection failed"));
  mocks.config.providers = {
    bytedance: { asr: { models: [{ id: "doubao-streaming" }] } },
  };
  mocks.config.active = {
    asr: { provider: "bytedance", model_id: "doubao-streaming" },
    llm: null,
  };
  detail(bytedance);
  fireEvent.click(screen.getByRole("button", { name: /配置 豆包/ }));
  fireEvent.click(screen.getByRole("button", { name: "测试" }));
  const error = await screen.findByText(/test connection failed/);
  expect(screen.getByRole("dialog")).not.toContainElement(error);
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

test("closing a model dialog cancels its pending test and ignores late results", async () => {
  let finish!: (result: { output: string; elapsed_ms: number }) => void;
  mocks.testModel.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  mocks.config.providers = {
    bytedance: { asr: { models: [{ id: "doubao-streaming" }] } },
  };
  mocks.config.active = {
    asr: { provider: "bytedance", model_id: "doubao-streaming" },
    llm: null,
  };
  detail(bytedance);
  fireEvent.click(screen.getByRole("button", { name: /配置 豆包/ }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.queryByRole("button", { name: "当前使用" })).not.toBeInTheDocument();
  expect(dialog.getByText("当前使用")).toHaveClass("text-accent");
  fireEvent.click(screen.getByRole("button", { name: "测试" }));
  expect(screen.getByRole("button", { name: "测试中…" })).toBeDisabled();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(mocks.cancelTest).toHaveBeenCalledWith(mocks.testModel.mock.calls.at(-1)?.[4]);
  finish({ output: "late", elapsed_ms: 1000 });
  await waitFor(() => expect(screen.queryByText("late")).not.toBeInTheDocument());
});

test("ASR can be selected in its dialog while undownloaded models cannot be selected or tested", async () => {
  const model = models.find(
    (m) => m.provider === "local_asr" && m.category === "asr",
  ) as RegistryModel;
  render(
    <AsrModelConfigModal
      model={model}
      asrDefaults={defaults}
      userConfig={{}}
      onClose={vi.fn()}
      onConfigChange={vi.fn()}
      onReset={vi.fn()}
      onRemove={vi.fn()}
      removeLabel="移除"
      onSetDefault={vi.fn()}
      defaultDisabled
      testTarget={{
        providerId: "local_asr",
        modelId: model.id,
        capability: "asr",
        getConfig: () => mocks.config,
        showToast: vi.fn(),
        disabled: true,
      }}
    />,
  );
  expect(screen.getByRole("button", { name: "使用模型" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "测试" })).toBeDisabled();
});

test("LLM usage badge requires both the selected provider and model", () => {
  mocks.config.providers = {
    bytedance: { llm: { models: [{ id: "chosen" }, { id: "other" }] } },
    deepseek: { llm: { models: [{ id: "chosen" }] } },
  };
  mocks.config.active = {
    asr: null,
    llm: { provider: "bytedance", model_id: "chosen" },
  };
  detail(providers.find((p) => p.id === "deepseek") as RegistryProvider);
  expect(screen.queryByText("当前使用")).not.toBeInTheDocument();
  cleanup();
  detail(bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  expect(screen.getAllByText("当前使用")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "配置 chosen" })).toHaveTextContent("当前使用");
  expect(screen.getByRole("button", { name: "配置 other" })).not.toHaveTextContent("当前使用");
});

test("ASR usage badge follows the selected model and provider", () => {
  mocks.config.providers = {
    bytedance: { asr: { models: [{ id: "doubao-streaming" }] } },
    elevenlabs: { asr: { models: [{ id: "elevenlabs-realtime" }] } },
  };
  mocks.config.active = {
    asr: { provider: "bytedance", model_id: "doubao-streaming" },
    llm: null,
  };
  detail(bytedance);
  expect(screen.getAllByText("当前使用")).toHaveLength(1);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  expect(screen.queryByRole("button", { name: "测试" })).not.toBeInTheDocument();
  cleanup();
  detail(providers.find((p) => p.id === "elevenlabs") as RegistryProvider);
  expect(screen.queryByText("当前使用")).not.toBeInTheDocument();
});

test("adding a built-in ASR model again starts from catalog defaults and opens its dialog", async () => {
  mocks.config.providers = { bytedance: { asr: { models: [] } } };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  const speechModel = models.find(
    (model) => model.provider === "bytedance" && model.category === "asr",
  ) as RegistryModel;
  fireEvent.click(screen.getByRole("button", { name: new RegExp(speechModel.name) }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).asr).models).toEqual([
    { id: speechModel.id },
  ]);
  expect(await screen.findByRole("heading", { name: "模型配置" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "测试" }));
  await waitFor(() =>
    expect(mocks.testModel).toHaveBeenCalledWith(
      expect.anything(),
      "bytedance",
      speechModel.id,
      "asr",
      expect.any(String),
    ),
  );
  fireEvent.click(screen.getByRole("button", { name: "使用模型" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "使用模型" })).toBeNull());
  expect(within(screen.getByRole("dialog")).getByText("当前使用")).toBeInTheDocument();
});

test("opening the LLM model dialog fetches models and refresh retries errors with a toast", async () => {
  detail(bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  expect(mocks.listModels).toHaveBeenCalledWith("bytedance");
  expect(await screen.findByText("model-a")).toBeInTheDocument();
  mocks.listModels.mockRejectedValueOnce(new Error("refresh failed"));
  fireEvent.click(screen.getByRole("button", { name: "刷新模型列表" }));
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledTimes(2));
  expect(await screen.findByText(/refresh failed/)).toBeInTheDocument();
  expect(screen.getByText("model-a")).toBeInTheDocument();
});

test("custom model is saved only after configuration and duplicate IDs are rejected", async () => {
  mocks.config.providers = {
    bytedance: { llm: { models: [{ id: "existing" }] } },
  };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await screen.findByText("model-a");
  const custom = screen.getByRole("button", { name: "添加自定义模型" });
  expect(
    custom.compareDocumentPosition(screen.getByRole("button", { name: "model-a" })) &
      Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  fireEvent.click(custom);
  expect(
    within(screen.getByRole("dialog")).queryByRole("button", { name: "移除" }),
  ).not.toBeInTheDocument();
  const add = within(screen.getByRole("dialog")).getByRole("button", { name: "添加模型" });
  expect(add).toBeDisabled();
  fireEvent.change(screen.getByRole("textbox", { name: "显示名称" }), {
    target: { value: "Test model" },
  });
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), {
    target: { value: "existing" },
  });
  fireEvent.click(add);
  expect(await screen.findByText("该模型 ID 已添加")).toBeInTheDocument();
  expect(mocks.save).not.toHaveBeenCalled();
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), {
    target: { value: "new-model" },
  });
  fireEvent.change(screen.getByRole("spinbutton", { name: "温度" }), { target: { value: "0.5" } });
  expect(screen.getByRole("spinbutton", { name: "最大输出长度" })).toHaveAttribute(
    "placeholder",
    "8000",
  );
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功")).toBeInTheDocument();
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.objectContaining({
      providers: expect.objectContaining({
        bytedance: expect.objectContaining({
          llm: expect.objectContaining({
            models: [
              { id: "existing" },
              {
                id: "new-model",
                name: "Test model",
                params: { temperature: 0.5 },
              },
            ],
          }),
        }),
      }),
    }),
    "bytedance",
    "new-model",
    "llm",
    expect.any(String),
  );
  expect(mocks.save).not.toHaveBeenCalled();
  fireEvent.click(add);
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.save).toHaveBeenCalledOnce();
  const saved = mocks.save.mock.calls[0][0];
  expect(rec(saved.active).llm).toBeNull();
  expect(rec(rec(rec(saved.providers).bytedance).llm).models).toEqual([
    { id: "existing" },
    {
      id: "new-model",
      name: "Test model",
      params: { temperature: 0.5 },
    },
  ]);
});

test.each([
  { button: "添加模型", selected: false },
  { button: "添加并使用模型", selected: true },
])("manual LLM $button applies only the requested selection", async ({ button, selected }) => {
  mocks.config.providers = { bytedance: { llm: { models: [] } } };
  const view = detail(bytedance);
  letSavesApply(view, bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(screen.getByRole("button", { name: "添加自定义模型" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), {
    target: { value: "new-model" },
  });
  fireEvent.change(screen.getByRole("textbox", { name: "显示名称" }), {
    target: { value: "New LLM" },
  });
  const form = within(screen.getByRole("dialog"));
  if (!selected) {
    mocks.save.mockRejectedValueOnce("Cannot save model");
    fireEvent.click(form.getByRole("button", { name: button }));
    expect(await screen.findByText("Cannot save model")).toBeInTheDocument();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  }
  fireEvent.click(form.getByRole("button", { name: button }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(rec(rec(rec(saved.providers).bytedance).llm).models).toEqual([
    { id: "new-model", name: "New LLM" },
  ]);
  expect(rec(saved.active).llm).toEqual(
    selected ? { provider: "bytedance", model_id: "new-model" } : null,
  );
  expect(!!screen.queryByText("当前使用")).toBe(selected);
  fireEvent.click(screen.getByRole("button", { name: "配置 New LLM" }));
  const edit = within(screen.getByRole("dialog"));
  expect(edit.queryByRole("button", { name: button })).not.toBeInTheDocument();
  expect(!!edit.queryByRole("button", { name: "使用模型" })).toBe(!selected);
});

test("closing a new custom model discards its draft", async () => {
  detail(bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(screen.getByRole("button", { name: "添加自定义模型" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), {
    target: { value: "draft" },
  });
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(mocks.save).not.toHaveBeenCalled();
});

/* ======================================================================
   Reasoning step detection and recording
   ====================================================================== */

test("adding a model finds its reasoning step with one request and stores it", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const dialog = openNewLlmModel();
  expect(reasoningField(dialog())).toHaveValue("none");
  expect(reasoningField(dialog())).toHaveAttribute("readonly");

  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));

  expect(await screen.findByText("推理检测结果：low")).toBeInTheDocument();
  await waitFor(GONE);
  expect(mocks.testModel).toHaveBeenCalledOnce();
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.objectContaining({
      providers: expect.objectContaining({
        bytedance: expect.objectContaining({
          llm: expect.objectContaining({
            models: [{ id: "new-model", name: "New LLM" }],
          }),
        }),
      }),
    }),
    "bytedance",
    "new-model",
    "llm",
    expect.any(String),
  );
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "new-model", name: "New LLM" },
  ]);
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "bytedance",
    "new-model",
    null,
    "low",
    expect.anything(),
  );
  expect(mocks.save.mock.invocationCallOrder[0]).toBeLessThan(
    mocks.recordStep.mock.invocationCallOrder[0],
  );
});

test("a detection that settles on off reports it but stores nothing", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "none",
  });
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  expect(await screen.findByText("推理检测结果：none")).toBeInTheDocument();
  await waitFor(GONE);
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "new-model", name: "New LLM" },
  ]);
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a failed detection still adds the model and says why", async () => {
  mocks.testModel.mockRejectedValueOnce(new Error("api key missing"));
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  expect(await screen.findByText(/api key missing/)).toBeInTheDocument();
  await waitFor(GONE);
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "new-model", name: "New LLM" },
  ]);
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a detection that takes too long is cancelled and the model is still added", async () => {
  vi.useFakeTimers();
  try {
    mocks.testModel.mockImplementationOnce(
      () =>
        new Promise(() => {
          /* never answers */
        }),
    );
    const dialog = openNewLlmModel();
    fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(9_999);
    });
    expect(screen.queryByText("推理检测超时，已跳过")).not.toBeInTheDocument();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(screen.getByText("推理检测超时，已跳过")).toBeInTheDocument();
    expect(mocks.cancelTest).toHaveBeenCalledWith(mocks.testModel.mock.calls.at(-1)?.[4]);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
      { id: "new-model", name: "New LLM" },
    ]);
    expect(mocks.recordStep).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});

test("a test made in the add dialog is reused instead of detected again", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：low）")).toBeInTheDocument();
  expect(reasoningField(dialog())).toHaveValue("low");
  expect(mocks.save).not.toHaveBeenCalled();
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(GONE);
  expect(mocks.testModel).toHaveBeenCalledOnce();
  expect(screen.queryByText("推理检测结果：low")).not.toBeInTheDocument();
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "bytedance",
    "new-model",
    null,
    "low",
    expect.anything(),
  );
});

test("a model added with a manual tier is not detected", async () => {
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));
  typeTier(reasoningField(dialog()), "High");
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(GONE);
  expect(mocks.testModel).not.toHaveBeenCalled();
  expect(mocks.recordStep).not.toHaveBeenCalled();
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "new-model", name: "New LLM", params: { reasoning_effort: "high" } },
  ]);
});

test.each([
  [
    "a tier can be asked for",
    { mandatory: true, supported_efforts: ["max", "high", "low"] },
    "low",
  ],
  ["allowed to switch reasoning off", { mandatory: false }, null],
])("an OpenRouter model from the list takes its step from the catalog: %s", async (_name, reasoning, recorded) => {
  mocks.runtime = { credentialRevisions: { "llm:openrouter": 1 } };
  const view = detail(openrouter);
  letBackendRecord(view, openrouter);
  await addFromCatalog(
    { id: "vendor/model", reasoning },
    { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  );
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).openrouter).llm).models).toEqual([
    { id: "vendor/model", name: "vendor/model" },
  ]);
  expect(mocks.recordStep).toHaveBeenCalledTimes(recorded ? 1 : 0);
  if (recorded) {
    expect(mocks.recordStep).toHaveBeenCalledWith(
      "openrouter",
      "vendor/model",
      null,
      recorded,
      expect.anything(),
    );
    await waitFor(() =>
      expect(reasoningField(within(screen.getByRole("dialog")))).toHaveValue(recorded),
    );
  }
  expect(mocks.testModel).not.toHaveBeenCalled();
  expect(screen.queryByText(/推理检测结果/)).not.toBeInTheDocument();
  await waitFor(() =>
    expect(reasoningField(within(screen.getByRole("dialog")))).toBeInTheDocument(),
  );
});

test("a custom new model keeps the catalog credential revision through its save", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  mocks.runtime = { credentialRevisions: { "llm:openrouter": 1 } };
  mocks.listModels.mockResolvedValue({
    data: [{ id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
    source: { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  });
  const dialog = openNewLlmModel("vendor/model", "Vendor Model", openrouter);
  letSavesApply(dialog.view, openrouter);
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  const context = mocks.recordStep.mock.calls[0][4];
  expect(context).toEqual(
    expect.objectContaining({
      baseUrl: "https://openrouter.ai/api/v1",
      fromCatalog: true,
      credentialRevision: 1,
      revision: expect.any(Number),
    }),
  );
  expect(JSON.stringify(context)).not.toContain("key-a");
});

test("a custom new model skips a catalog step when the saved key changed", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  mocks.runtime = { credentialRevisions: { "llm:openrouter": 1 } };
  mocks.listModels.mockResolvedValue({
    data: [{ id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
    source: { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  });
  mocks.replace.mockImplementationOnce(async (build: (current: Rec) => unknown) => {
    const next = build(mocks.config) as Rec;
    const providers = { ...rec(next.providers) };
    const openrouterCfg = { ...rec(providers.openrouter) };
    openrouterCfg.credentials = { ...rec(openrouterCfg.credentials), api_key: "key-b" };
    providers.openrouter = openrouterCfg;
    const saved = { ...next, providers };
    mocks.config = saved;
    mocks.runtime = {
      ...mocks.runtime,
      credentialRevisions: { "llm:openrouter": 2 },
      modelRevisions: nextRevisions(saved),
    };
    return { ok: true, parsedConfig: saved, runtime: mocks.runtime };
  });
  const dialog = openNewLlmModel("vendor/model", "Vendor Model", openrouter);
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.replace).toHaveBeenCalledOnce());
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a catalog lookup without a credential revision does not record a new model's step", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  mocks.listModels.mockResolvedValue({
    data: [{ id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  const dialog = openNewLlmModel("vendor/model", "Vendor Model", openrouter);
  letSavesApply(dialog.view, openrouter);
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.replace).toHaveBeenCalledOnce());
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a direct catalog add keeps the lookup credential revision", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  mocks.runtime = { credentialRevisions: { "llm:openrouter": 1 } };
  const view = detail(openrouter);
  letBackendRecord(view, openrouter);
  await addFromCatalog(
    { id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } },
    { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  );
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  const context = mocks.recordStep.mock.calls[0][4];
  expect(context).toEqual(
    expect.objectContaining({
      baseUrl: "https://openrouter.ai/api/v1",
      fromCatalog: true,
      credentialRevision: 1,
    }),
  );
  expect(JSON.stringify(context)).not.toContain("key-a");
});

test("a direct catalog add skips its step when the saved key changed", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  mocks.runtime = { credentialRevisions: { "llm:openrouter": 1 } };
  mocks.replace.mockImplementationOnce(async (build: (current: Rec) => unknown) => {
    const next = build(mocks.config) as Rec;
    const providers = { ...rec(next.providers) };
    const openrouterCfg = { ...rec(providers.openrouter) };
    openrouterCfg.credentials = { ...rec(openrouterCfg.credentials), api_key: "key-b" };
    providers.openrouter = openrouterCfg;
    const saved = { ...next, providers };
    mocks.config = saved;
    mocks.runtime = {
      ...mocks.runtime,
      credentialRevisions: { "llm:openrouter": 2 },
      modelRevisions: nextRevisions(saved),
    };
    return { ok: true, parsedConfig: saved, runtime: mocks.runtime };
  });
  detail(openrouter);
  await addFromCatalog(
    { id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } },
    { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  );
  await waitFor(() => expect(mocks.replace).toHaveBeenCalledOnce());
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a direct catalog lookup without a credential revision does not record a step", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [] },
    },
  };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  await addFromCatalog({
    id: "vendor/model",
    reasoning: { mandatory: true, supported_efforts: ["low"] },
  });
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a saved model's catalog detection skips a lookup without a credential revision", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [{ id: "chosen" }] },
    },
  };
  mocks.runtime = { modelRevisions: { "llm:openrouter:chosen": 5 } };
  mocks.listModels.mockResolvedValue({
    data: [{ id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  const dialog = openSavedLlmModel(view, undefined, openrouter);
  rebind(dialog, "vendor/model");
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a saved model's catalog detection carries the lookup credential revision", async () => {
  mocks.config.providers = {
    openrouter: {
      credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
      llm: { models: [{ id: "chosen" }] },
    },
  };
  mocks.runtime = {
    modelRevisions: { "llm:openrouter:chosen": 5 },
    credentialRevisions: { "llm:openrouter": 1 },
  };
  mocks.listModels.mockResolvedValue({
    data: [{ id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
    source: { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  });
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  const dialog = openSavedLlmModel(view, undefined, openrouter);
  rebind(dialog, "vendor/model");
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  expect(mocks.recordStep.mock.calls[0].slice(0, 4)).toEqual([
    "openrouter",
    "chosen",
    "vendor/model",
    "low",
  ]);
  expect(mocks.recordStep.mock.calls[0][4]).toEqual(
    expect.objectContaining({
      baseUrl: "https://openrouter.ai/api/v1",
      fromCatalog: true,
      credentialRevision: 1,
      revision: 5,
    }),
  );
  expect(JSON.stringify(mocks.recordStep.mock.calls[0][4])).not.toContain("key-a");
  expect(mocks.testModel).not.toHaveBeenCalled();
});

test("an OpenRouter model the catalog says nothing about is detected once it is added", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "none",
  });
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  await addFromCatalog({ id: "vendor/model" });
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(await screen.findByText("推理检测结果：none")).toBeInTheDocument();
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  expect(mocks.testModel).toHaveBeenCalledOnce();
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "openrouter",
    "vendor/model",
    null,
    null,
    expect.anything(),
  );
});

test("a test in automatic mode records the step it found without saving", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view);
  letBackendRecord(view, bytedance);
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：low）")).toBeInTheDocument();
  await waitFor(() => expect(reasoningField(dialog())).toHaveValue("low"));
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "bytedance",
    "chosen",
    null,
    "low",
    expect.anything(),
  );
  expect(mocks.save).not.toHaveBeenCalled();
});

test("a test that finds off again clears the recorded step", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "none",
  });
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view, { auto_reasoning_effort: "low" });
  letBackendRecord(view, bytedance);
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：none）")).toBeInTheDocument();
  await waitFor(() =>
    expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
      "bytedance",
      "chosen",
      null,
      null,
      expect.anything(),
    ),
  );
  await waitFor(() => expect(reasoningField(dialog())).toHaveValue("none"));
});

test("a test in manual mode sends the user's tier and records nothing", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "none",
  });
  const dialog = openSavedLlmModel(detail(bytedance), { reasoning_effort: "low" });
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：none）")).toBeInTheDocument();
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.objectContaining({
      providers: expect.objectContaining({
        bytedance: expect.objectContaining({
          llm: expect.objectContaining({
            models: [{ id: "chosen", params: { reasoning_effort: "low" } }],
          }),
        }),
      }),
    }),
    "bytedance",
    "chosen",
    "llm",
    expect.any(String),
  );
  expect(mocks.recordStep).not.toHaveBeenCalled();
  expect(mocks.save).not.toHaveBeenCalled();
  expect(reasoningField(dialog())).toHaveValue("low");
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-pressed", "true");
});

test("a custom gateway has no reasoning row, so its test records no step", async () => {
  const gateway = providers.find((p) => p.id === "custom_openai") as RegistryProvider;
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "default",
  });
  mocks.config.providers = { custom_openai: { llm: { models: [{ id: "gateway-model" }] } } };
  const view = detail(gateway);
  letSavesApply(view, gateway);
  fireEvent.click(screen.getByRole("button", { name: "配置 gateway-model" }));
  const dialog = () => within(screen.getByRole("dialog"));
  expect(dialog().queryByRole("textbox", { name: "推理" })).not.toBeInTheDocument();
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：default）")).toBeInTheDocument();
  expect(mocks.save).not.toHaveBeenCalled();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("changing the model ID in automatic mode replaces the recorded step", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "default",
  });
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view, { auto_reasoning_effort: "low" });
  letBackendRecord(view, bytedance);
  expect(reasoningField(dialog())).toHaveValue("low");
  rebind(dialog, "other-model");
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", request_model: "other-model" },
  ]);
  expect(mocks.save.mock.invocationCallOrder[0]).toBeLessThan(
    mocks.testModel.mock.invocationCallOrder[0],
  );
  expect(await screen.findByText("推理检测结果：default")).toBeInTheDocument();
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "bytedance",
    "chosen",
    "other-model",
    "default",
    expect.anything(),
  );
  await waitFor(() => expect(reasoningField(dialog())).toHaveValue("default"));
});

test("clearing the request string looks the model's own id up in the catalog", async () => {
  mocks.runtime = { credentialRevisions: { "llm:openrouter": 1 } };
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  mocks.listModels.mockResolvedValue({
    data: [{ id: "chosen", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
    source: { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  });
  const dialog = openSavedLlmModel(view, undefined, openrouter, [
    { id: "chosen", request_model: "vendor/override" },
  ]);
  letBackendRecord(view, openrouter);
  expect(dialog().getByRole("textbox", { name: "Model ID" })).toHaveValue("vendor/override");
  rebind(dialog, "");
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).openrouter).llm).models).toEqual([
    { id: "chosen" },
  ]);
  await waitFor(() =>
    expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
      "openrouter",
      "chosen",
      null,
      "low",
      expect.anything(),
    ),
  );
  expect(mocks.testModel).not.toHaveBeenCalled();
});

test("switching to manual keeps the shown step and typing another one saves it", async () => {
  const dialog = openSavedLlmModel(detail(bytedance));
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", params: { reasoning_effort: "none" } },
  ]);
  const field = reasoningField(dialog());
  expect(field).toHaveValue("none");
  expect(field).not.toHaveAttribute("readonly");
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-pressed", "true");
  typeTier(field, " High ");
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  expect(rec(rec(rec(mocks.save.mock.calls[1][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", params: { reasoning_effort: "high" } },
  ]);
  expect(reasoningField(dialog())).toHaveValue("high");
});

test("a typed value that is not one of the seven tiers is dropped with a hint", async () => {
  const dialog = openSavedLlmModel(detail(bytedance), { reasoning_effort: "low" });
  typeTier(reasoningField(dialog()), "ultra");
  expect(
    await screen.findByText("推理档位只能是：none, minimal, low, medium, high, xhigh, max"),
  ).toBeInTheDocument();
  expect(mocks.save).not.toHaveBeenCalled();
  expect(reasoningField(dialog())).toHaveValue("low");
});

test("switching back to automatic removes the manual tier", async () => {
  const dialog = openSavedLlmModel(detail(bytedance), {
    reasoning_effort: "high",
    temperature: 0.2,
  });
  expect(reasoningField(dialog())).toHaveValue("high");
  fireEvent.click(dialog().getByRole("button", { name: "自动" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", params: { temperature: 0.2 } },
  ]);
  expect(dialog().getByRole("button", { name: "自动" })).toHaveAttribute("aria-pressed", "true");
  expect(reasoningField(dialog())).toHaveValue("none");
  expect(reasoningField(dialog())).toHaveAttribute("readonly");
});

test.each([
  "low",
  "on",
  "default",
])("automatic mode shows the recorded step %s and never saves it", async (step) => {
  const dialog = openSavedLlmModel(detail(bytedance), {
    auto_reasoning_effort: step,
    temperature: 0.2,
  });
  expect(reasoningField(dialog())).toHaveValue(step);
  expect(reasoningField(dialog())).toHaveAttribute("readonly");
  const temperature = dialog().getByRole("spinbutton", { name: "温度" });
  fireEvent.change(temperature, { target: { value: "0.6" } });
  fireEvent.blur(temperature);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", params: { temperature: 0.6 } },
  ]);
});

test("a change made while another is still being saved keeps that one", async () => {
  const entries: SavedEntry[] = [{ id: "kept" }, { id: "removed" }];
  const dialog = openSavedLlmModel(detail(bytedance), undefined, bytedance, entries);
  const written = holdNextSave();
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  fireEvent.keyDown(window, { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: "配置 removed" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "移除" }));
  written();
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  expect(rec(rec(rec(mocks.save.mock.calls[1][0].providers).bytedance).llm).models).toEqual([
    { id: "kept", params: { reasoning_effort: "none" } },
  ]);
});

test("a catalog answer that arrives after the model was removed stores nothing", async () => {
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  const lookup = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => lookup.promise);
  const dialog = openSavedLlmModel(view, undefined, openrouter);
  rebind(dialog, "new-model");
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());
  fireEvent.click(dialog().getByRole("button", { name: "移除" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  lookup.answer({
    data: [{ id: "new-model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  await settleAnswers();
  expect(mocks.save).toHaveBeenCalledTimes(2);
  expect(rec(rec(rec(mocks.save.mock.calls[1][0].providers).openrouter).llm).models).toEqual([]);
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("renaming an LLM model keeps parameters the dialog does not edit", async () => {
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view, {
    temperature: 0.2,
    unknown_option: "kept",
    auto_reasoning_effort: "low",
  });
  const name = dialog().getByRole("textbox", { name: "显示名称" });
  fireEvent.change(name, { target: { value: "Renamed" } });
  fireEvent.blur(name);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", name: "Renamed", params: { temperature: 0.2, unknown_option: "kept" } },
  ]);
});

test("renaming an LLM model keeps a reasoning tier the dialog cannot display", async () => {
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view, {
    reasoning_effort: "ultra",
    temperature: 0.2,
  });
  const name = dialog().getByRole("textbox", { name: "显示名称" });
  fireEvent.change(name, { target: { value: "Renamed" } });
  fireEvent.blur(name);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    {
      id: "chosen",
      name: "Renamed",
      params: { reasoning_effort: "ultra", temperature: 0.2 },
    },
  ]);
});

test("adding a model binds its detected step to the revision its save returned", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(GONE);
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  expect(mocks.recordStep).toHaveBeenCalledWith(
    "bytedance",
    "new-model",
    null,
    "low",
    expect.objectContaining({
      baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
      revision: 1,
    }),
  );
});

test("a new model records nothing when its save returns no entry revision", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  mocks.replace.mockImplementationOnce(async (build: (current: Rec) => unknown) => {
    const next = build(mocks.config) as Rec;
    await mocks.save(next);
    return { ok: true, parsedConfig: next, runtime: {} };
  });
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(GONE);
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a new model's detection is not recorded after the saved address changes", async () => {
  mocks.config = {
    ...mocks.config,
    providers: {
      ...rec(mocks.config.providers),
      bytedance: { llm: { credentials: { url: "https://old.example/v1" }, models: [] } },
    },
  };
  const dialog = openNewLlmModel();
  const running = pendingAnswer<{ output: string; elapsed_ms: number; reasoning_step: string }>();
  mocks.testModel.mockReturnValueOnce(running.promise);
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.testModel).toHaveBeenCalledOnce());

  mocks.config = {
    ...mocks.config,
    providers: {
      ...rec(mocks.config.providers),
      bytedance: { llm: { credentials: { url: "https://new.example/v1" }, models: [] } },
    },
  };
  dialog.view.rerender(detailNode(bytedance));
  running.answer({ output: "Hello", elapsed_ms: 1000, reasoning_step: "low" });
  await waitFor(GONE);
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a detection with no revision for its saved entry records nothing", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view);
  mocks.runtime = {};
  view.rerender(detailNode(bytedance));
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：low）")).toBeInTheDocument();
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("catalog detection and a manual test keep their own request contexts", async () => {
  mocks.runtime = {
    modelRevisions: { "llm:openrouter:chosen": 5 },
    credentialRevisions: { "llm:openrouter": 1 },
  };
  const view = detail(openrouter);
  letBackendRecord(view, openrouter);
  const lookup = pendingAnswer<{
    data: unknown;
    source?: { url?: string; credentialRevision?: number };
  }>();
  mocks.listModels.mockImplementationOnce(() => lookup.promise);
  const dialog = openSavedLlmModel(view, undefined, openrouter);
  const request = pendingAnswer<{ output: string; elapsed_ms: number; reasoning_step: string }>();
  mocks.testModel.mockReturnValueOnce(request.promise);
  rebind(dialog, "new-model");
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());

  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  await waitFor(() => expect(mocks.testModel).toHaveBeenCalledOnce());
  // The runtime token moves on while both requests are still in flight. Their
  // results must carry the revision each request observed, not the newest one.
  mocks.runtime = {
    modelRevisions: { "llm:openrouter:chosen": 6 },
    credentialRevisions: { "llm:openrouter": 1 },
  };
  view.rerender(detailNode(openrouter));
  lookup.answer({
    data: [{ id: "new-model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
    source: { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  });
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledTimes(1));
  request.answer({ output: "Hello", elapsed_ms: 1000, reasoning_step: "low" });
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledTimes(2));

  for (const call of mocks.recordStep.mock.calls) {
    expect(call[0]).toBe("openrouter");
    expect(call[1]).toBe("chosen");
    expect(call[3]).toBe("low");
    expect(call[4]).toEqual(
      expect.objectContaining({
        baseUrl: "https://openrouter.ai/api/v1",
        revision: 5,
      }),
    );
  }
  const catalogCall = mocks.recordStep.mock.calls.find((call) => call[4]?.fromCatalog);
  const probeCall = mocks.recordStep.mock.calls.find((call) => !call[4]?.fromCatalog);
  expect(catalogCall?.[4]).toEqual(
    expect.objectContaining({ fromCatalog: true, credentialRevision: 1 }),
  );
  expect(probeCall?.[4]?.credentialRevision).toBeUndefined();
});

test("resetting a saved LLM model clears request model and parameters", async () => {
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view, undefined, bytedance, [
    {
      id: "chosen",
      request_model: "vendor/other",
      params: { temperature: 0.2, unknown_option: "kept" },
    },
  ]);
  fireEvent.click(dialog().getByRole("button", { name: "恢复默认" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen" },
  ]);
});

test("a detection sends the address, initial step and entry revision it started with", async () => {
  mocks.runtime = { modelRevisions: { "llm:bytedance:chosen": 9 } };
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view, { auto_reasoning_effort: "low" });
  letBackendRecord(view, bytedance);
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：low）")).toBeInTheDocument();
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  const call = mocks.recordStep.mock.calls[0];
  expect(call.slice(0, 4)).toEqual(["bytedance", "chosen", null, "low"]);
  expect(call[4]).toEqual({
    baseUrl: "https://ark.cn-beijing.volces.com/api/v3",
    expected: "low",
    revision: 9,
  });
});

test("a step recorded after one test does not cancel the next one", async () => {
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view);
  // The first answer is recorded at once. The reload that shows it comes late,
  // after a second test has begun: the recorded step is nothing a test reads.
  const reloaded = pendingAnswer<void>();
  mocks.refresh.mockImplementationOnce(async () => {
    await reloaded.promise;
    const providers = { ...rec(mocks.config.providers) };
    providers.bytedance = {
      llm: { models: [{ id: "chosen", params: { auto_reasoning_effort: "low" } }] },
    };
    mocks.config = { ...mocks.config, providers };
    view.rerender(detailNode(bytedance));
  });
  const second = pendingAnswer<{ output: string; elapsed_ms: number; reasoning_step: string }>();
  mocks.testModel.mockResolvedValueOnce({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  mocks.testModel.mockReturnValueOnce(second.promise);

  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(mocks.testModel).toHaveBeenCalledTimes(2);

  reloaded.answer();
  await settleAnswers();
  expect(mocks.cancelTest).not.toHaveBeenCalled();

  second.answer({ output: "Hello", elapsed_ms: 1000, reasoning_step: "low" });
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledTimes(2));
});

test("a test still running when the model ID changes records nothing for the new model", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "default",
  });
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view);
  letBackendRecord(view, bytedance);
  const running = pendingAnswer<{
    output: string;
    elapsed_ms: number;
    reasoning_step: string;
  }>();
  mocks.testModel.mockReturnValueOnce(running.promise);
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));

  const written = holdNextSave();
  rebind(dialog, "other-model");
  running.answer({ output: "Hello", elapsed_ms: 1000, reasoning_step: "low" });
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();

  written();
  await waitFor(() => expect(mocks.testModel).toHaveBeenCalledTimes(2));
  await waitFor(() =>
    expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
      "bytedance",
      "chosen",
      "other-model",
      "default",
      expect.anything(),
    ),
  );
});

test("a catalog lookup that does not answer does not hold up adding past ten seconds", async () => {
  vi.useFakeTimers();
  try {
    mocks.listModels.mockImplementation(
      () =>
        new Promise(() => {
          /* never answers */
        }),
    );
    const dialog = openNewLlmModel("new-model", "New LLM", openrouter);
    fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));

    await act(async () => {
      await vi.advanceTimersByTimeAsync(9_999);
    });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });

    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).openrouter).llm).models).toEqual([
      { id: "new-model", name: "New LLM" },
    ]);
    expect(mocks.testModel).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
  }
});

test("the catalog lookup and the request behind it share the ten seconds", async () => {
  vi.useFakeTimers();
  try {
    mocks.listModels.mockImplementation(
      () =>
        new Promise((resolve) => {
          setTimeout(() => resolve({ data: [{ id: "new-model" }] }), 6_000);
        }),
    );
    mocks.testModel.mockImplementation(
      () =>
        new Promise(() => {
          /* never answers */
        }),
    );
    const dialog = openNewLlmModel("new-model", "New LLM", openrouter);
    fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(6_000);
    });
    expect(mocks.testModel).toHaveBeenCalledOnce();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(3_999);
    });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });

    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(rec(rec(rec(mocks.save.mock.calls[0][0].providers).openrouter).llm).models).toEqual([
      { id: "new-model", name: "New LLM" },
    ]);
  } finally {
    vi.useRealTimers();
  }
});

test("a tier that could not be saved goes back to the saved one", async () => {
  const dialog = openSavedLlmModel(detail(bytedance), { reasoning_effort: "low" });
  mocks.save.mockRejectedValueOnce(new Error("write failed"));

  typeTier(reasoningField(dialog()), "high");
  expect(reasoningField(dialog())).toHaveValue("high");

  await waitFor(() => expect(reasoningField(dialog())).toHaveValue("low"));
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-pressed", "true");
});

test("a tier still being saved is kept by a later edit of the same model", async () => {
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view);
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  const written = holdNextSave();

  typeTier(reasoningField(dialog()), "high");
  expect(reasoningField(dialog())).toHaveValue("high");
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-pressed", "true");
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));

  const temperature = dialog().getByRole("spinbutton", { name: "温度" });
  fireEvent.change(temperature, { target: { value: "0.6" } });
  fireEvent.blur(temperature);

  written();
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(3));
  expect(rec(rec(rec(mocks.save.mock.calls[2][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", params: { reasoning_effort: "high", temperature: 0.6 } },
  ]);
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalledTimes(3));
  expect(reasoningField(dialog())).toHaveValue("high");
});

test("a tier chosen again stays while the earlier choice is still being saved", async () => {
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view);
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  const [letHighSave, letMaxSave] = [holdNextSave(), holdNextSave()];

  typeTier(reasoningField(dialog()), "high");
  typeTier(reasoningField(dialog()), "max");
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));

  letHighSave();
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(3));
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalledTimes(2));
  expect(reasoningField(dialog())).toHaveValue("max");

  letMaxSave();
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalledTimes(3));
  expect(reasoningField(dialog())).toHaveValue("max");
  expect(rec(rec(rec(mocks.save.mock.calls[2][0].providers).bytedance).llm).models).toEqual([
    { id: "chosen", params: { reasoning_effort: "max" } },
  ]);
});

test("a catalog answer for a model the entry no longer asks for is dropped", async () => {
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  const lookup = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => lookup.promise);
  const dialog = openSavedLlmModel(view, undefined, openrouter);
  rebind(dialog, "first-model");
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());
  rebind(dialog, "second-model");
  await waitFor(() => expect(mocks.testModel).toHaveBeenCalledOnce());

  lookup.answer({
    data: [{ id: "first-model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  await settleAnswers();

  expect(
    mocks.save.mock.calls.map(([next]) => rec(rec(rec(next.providers).openrouter).llm).models),
  ).toEqual([
    [{ id: "chosen", request_model: "first-model" }],
    [{ id: "chosen", request_model: "second-model" }],
  ]);
  expect(mocks.recordStep).not.toHaveBeenCalled();
});
