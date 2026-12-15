import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { AsrModelConfigModal } from "@/settings/components/models/ModelConfigModal";
import type { AsrDefaults } from "@/settings/lib/model";
import { ProviderDetailPage } from "@/settings/pages/models/ProviderDetailPage";
import type { RegistryModel, RegistryProvider } from "@/settings/types/models";
import registry from "../../../registry.json";

const mocks = vi.hoisted(() => ({
  config: {} as Record<string, unknown>,
  save: vi.fn(),
  refresh: vi.fn(),
  replace: vi.fn(),
  listModels: vi.fn(),
  listAsrModels: vi.fn(),
  addAsrModel: vi.fn(),
  removeAsrModel: vi.fn(),
  registryChange: vi.fn(),
  testModel: vi.fn(),
  cancelTest: vi.fn(),
  recordStep: vi.fn(),
  openExternal: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("@/settings/SettingsProvider", () => ({
  useSettings: () => ({
    settings: { parsedConfig: mocks.config },
    refresh: mocks.refresh,
    replaceConfig: mocks.replace,
  }),
}));
vi.mock("@/settings/bridge", () => ({
  saveConfigObject: mocks.save,
  openExternalUrl: mocks.openExternal,
  deleteModel: vi.fn(),
  downloadModel: vi.fn(),
  listLlmModels: mocks.listModels,
  listAsrModels: mocks.listAsrModels,
  addAsrModel: mocks.addAsrModel,
  removeAsrModel: mocks.removeAsrModel,
  testModel: mocks.testModel,
  cancelModelTest: mocks.cancelTest,
  recordAutoReasoningStep: mocks.recordStep,
}));
const models = registry.models as RegistryModel[];
const providers = registry.providers as RegistryProvider[];
const bytedance = providers.find((p) => p.id === "bytedance") as RegistryProvider;
const local = providers.find((p) => p.id === "local_asr") as RegistryProvider;
const vad = models.find((m) => m.id === "silero-vad") as RegistryModel;
const defaults = {
  ...registry.defaults.asr,
  vad: { ...registry.defaults.vad, threshold: 0.7 },
} as AsrDefaults;
function detailNode(provider: RegistryProvider, registryModels = models) {
  return (
    <ProviderDetailPage
      provider={provider}
      providers={providers}
      models={registryModels}
      asrDefaults={defaults}
      downloaded={[vad.id]}
      downloadProgress={{}}
      onDownloadedChange={vi.fn()}
      onRegistryChange={mocks.registryChange}
      onBack={vi.fn()}
    />
  );
}
function detail(provider: RegistryProvider) {
  return render(detailNode(provider));
}
beforeEach(() => {
  vi.clearAllMocks();
  mocks.save.mockReset().mockResolvedValue(undefined);
  mocks.refresh.mockReset().mockResolvedValue(undefined);
  mocks.config = {
    audio: {
      provider: "",
      models: [],
      asr_defaults: {
        rate: 48000,
        num_threads: 7,
        vad: { threshold: 0.7, min_speech_duration: 0.3 },
      },
    },
  };
  mocks.refresh.mockResolvedValue(undefined);
  // Whole-config saves as the settings provider runs them: one at a time, and
  // each built from the config the one before it loaded.
  let queue = Promise.resolve();
  mocks.replace.mockImplementation((build: (current: Record<string, unknown>) => unknown) => {
    const pending = queue.then(async () => {
      await mocks.save(build(mocks.config));
      await mocks.refresh();
    });
    queue = pending.catch(() => {});
    return pending;
  });
  mocks.listModels.mockReset();
  mocks.listModels.mockResolvedValue({ data: [{ id: "model-a" }] });
  mocks.addAsrModel.mockReset();
  mocks.registryChange.mockReset();
  mocks.testModel.mockResolvedValue({ output: "Hello", elapsed_ms: 1000 });
  mocks.cancelTest.mockResolvedValue(undefined);
  mocks.recordStep.mockReset().mockResolvedValue(true);
});
afterEach(cleanup);

test("openrouter add-model auto-fetches the online ASR catalog", async () => {
  mocks.listAsrModels.mockResolvedValue({
    data: [{ id: "qwen/qwen3-asr-1.7b", name: "Qwen3 ASR 1.7B · $0.00045/min" }],
  });
  const openrouter = providers.find((p) => p.id === "openrouter") as RegistryProvider;
  detail(openrouter);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listAsrModels).toHaveBeenCalledWith("openrouter"));
});

test("refreshes settings when the OpenRouter catalog clears the selected model", async () => {
  mocks.listAsrModels.mockResolvedValueOnce({ data: [], selectionCleared: true });
  const openrouter = providers.find((p) => p.id === "openrouter") as RegistryProvider;
  detail(openrouter);
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalledOnce());
});

test.each([
  { button: "添加模型", useModel: false },
  { button: "添加并使用模型", useModel: true },
])("manual ASR $button saves the draft and returns to the list", async ({ button, useModel }) => {
  const openrouter = providers.find((p) => p.id === "openrouter") as RegistryProvider;
  const added: RegistryModel = {
    id: "openrouter-vendor-new",
    category: "asr",
    provider: "openrouter",
    type: "online",
    name: "New ASR",
    custom: true,
    default_config: { model: "vendor/new" },
  };
  mocks.config.audio = { provider: "doubao-streaming" };
  mocks.listAsrModels.mockResolvedValue({ data: [] });
  const view = detail(openrouter);
  mocks.addAsrModel.mockImplementation(async () => {
    if (useModel) mocks.config.audio = { provider: added.id };
    return { ok: true, id: added.id };
  });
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
    mocks.addAsrModel.mockRejectedValueOnce("Cannot add model");
    fireEvent.click(action);
    expect(await screen.findByText("Cannot add model")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Model ID" })).toHaveValue("vendor/new");
    expect(mocks.registryChange).not.toHaveBeenCalled();
  }
  fireEvent.click(action);
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.addAsrModel).toHaveBeenCalledWith("openrouter", "vendor/new", "New ASR", {
    useModel,
    language: "en",
    temperature: 0.4,
  });
  expect(screen.getByRole("button", { name: "配置 New ASR" })).toBeInTheDocument();
  expect(!!screen.queryByText("当前使用")).toBe(useModel);
});

test("adding a catalog ASR model reloads the config alongside the registry", async () => {
  const openrouter = providers.find((p) => p.id === "openrouter") as RegistryProvider;
  const added: RegistryModel = {
    id: "openrouter-qwen-qwen3-asr-1-7b",
    category: "asr",
    provider: "openrouter",
    type: "online",
    name: "Qwen3 ASR 1.7B",
    custom: true,
    default_config: { model: "qwen/qwen3-asr-1.7b" },
  };
  mocks.listAsrModels.mockResolvedValue({ data: [{ id: "qwen/qwen3-asr-1.7b" }] });
  mocks.addAsrModel.mockResolvedValue({ ok: true, id: added.id });
  const view = detail(openrouter);
  mocks.registryChange.mockImplementation(async () => {
    view.rerender(detailNode(openrouter, [...models, added]));
    return [...models, added];
  });
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(await screen.findByRole("button", { name: "qwen/qwen3-asr-1.7b" }));

  // The model is stored in config.yaml, so the config is reloaded as well.
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalled());
  expect(mocks.addAsrModel).toHaveBeenCalledWith(
    "openrouter",
    "qwen/qwen3-asr-1.7b",
    "qwen/qwen3-asr-1.7b",
  );
  expect(screen.getByRole("heading", { name: "模型配置" })).toBeInTheDocument();
});

test("removing a catalog ASR model removes it from the configured models", async () => {
  const openrouter = providers.find((p) => p.id === "openrouter") as RegistryProvider;
  const added: RegistryModel = {
    id: "openrouter-vendor-new",
    category: "asr",
    provider: "openrouter",
    type: "online",
    name: "New ASR",
    custom: true,
    default_config: { model: "vendor/new" },
  };
  mocks.config.audio = { provider: added.id };
  mocks.removeAsrModel.mockResolvedValue({ ok: true });
  const view = render(detailNode(openrouter, [...models, added]));
  mocks.registryChange.mockImplementation(async () => {
    view.rerender(detailNode(openrouter, models));
    return models;
  });
  fireEvent.click(screen.getByRole("button", { name: "配置 New ASR" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "移除" }));

  await waitFor(() => expect(mocks.removeAsrModel).toHaveBeenCalledWith(added.id));
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "配置 New ASR" })).not.toBeInTheDocument(),
  );
  expect(mocks.refresh).toHaveBeenCalled();
});

test("the model footer can set the LLM provider and model without another save", async () => {
  mocks.config.llm = { provider: "deepseek", bytedance: { models: [{ id: "chosen" }] } };
  detail(bytedance);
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
  expect(mocks.save.mock.calls.at(-1)?.[0].llm).toMatchObject({
    provider: "bytedance",
    default_model: "chosen",
  });
  fireEvent.click(screen.getByRole("button", { name: "Close modal" }));
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  expect(mocks.save).toHaveBeenCalledOnce();
});

test("model ID help opens a toast and redundant model hints are absent", () => {
  mocks.config.llm = { provider: "bytedance", bytedance: { models: [{ id: "chosen" }] } };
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

test("ASR can be selected in its dialog while undownloaded models cannot be selected or tested", async () => {
  mocks.config.audio = { provider: "elevenlabs-realtime", models: ["doubao-streaming"] };
  detail(bytedance);
  fireEvent.click(screen.getByRole("button", { name: /配置 豆包/ }));
  fireEvent.click(screen.getByRole("button", { name: "使用模型" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(mocks.save.mock.calls.at(-1)?.[0].audio.provider).toBe("doubao-streaming");
  cleanup();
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

test("LLM test uses the latest edited model snapshot without switching the active model", async () => {
  mocks.config.llm = { provider: "deepseek", bytedance: { models: [{ id: "chosen" }] } };
  detail(bytedance);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "配置 chosen" }));
  const id = screen.getByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: "actual-request-model" } });
  fireEvent.blur(id);
  const testButton = screen.getByRole("button", { name: "测试" });
  expect(
    within(screen.getByRole("dialog"))
      .getByRole("button", { name: "移除" })
      .compareDocumentPosition(testButton) & Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  fireEvent.click(testButton);
  const result = await screen.findByText("模型请求成功");
  expect(screen.queryByText("Hello")).not.toBeInTheDocument();
  expect(screen.getByRole("dialog")).not.toContainElement(result);
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.objectContaining({
      llm: expect.objectContaining({
        provider: "deepseek",
        bytedance: expect.objectContaining({
          models: [expect.objectContaining({ id: "chosen", model_id: "actual-request-model" })],
        }),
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
  mocks.config.audio = { provider: "doubao-streaming", models: ["doubao-streaming"] };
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
  mocks.config.audio = { provider: "doubao-streaming", models: ["doubao-streaming"] };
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

test("LLM usage badge requires both the selected provider and model", () => {
  mocks.config.llm = {
    provider: "bytedance",
    default_model: "chosen",
    bytedance: { models: [{ id: "chosen" }, { id: "other" }] },
    deepseek: { models: [{ id: "chosen" }] },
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

test("ASR usage badge follows the selected model and provider tests are absent", () => {
  mocks.config.audio = { provider: "doubao-streaming", models: ["doubao-streaming"] };
  detail(bytedance);
  expect(screen.getAllByText("当前使用")).toHaveLength(1);
  expect(screen.queryByRole("button", { name: "测试" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  expect(screen.queryByRole("button", { name: "测试" })).not.toBeInTheDocument();
  cleanup();
  detail(providers.find((p) => p.id === "elevenlabs") as RegistryProvider);
  expect(screen.queryByText("当前使用")).not.toBeInTheDocument();
});

test("Volcengine exposes distinct ASR and LLM addresses with their defaults", async () => {
  detail(bytedance);
  const url = screen.getByRole("textbox");
  expect(url).toHaveValue("wss://openspeech.bytedance.com/api/v3/sauc");
  expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
  fireEvent.change(url, { target: { value: "wss://example.com/sauc" } });
  fireEvent.blur(url);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(mocks.save.mock.calls.at(-1)?.[0].audio.credentials.bytedance.url_base).toBe(
    "wss://example.com/sauc",
  );
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  const llmUrl = screen.getByRole("textbox");
  expect(llmUrl).toHaveValue("https://ark.cn-beijing.volces.com/api/v3");
  fireEvent.change(llmUrl, { target: { value: "https://example.com/v1" } });
  fireEvent.blur(llmUrl);
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  expect(mocks.save.mock.calls.at(-1)?.[0].llm.bytedance.url).toBe("https://example.com/v1");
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
  mocks.config.llm = { provider: "bytedance", bytedance: { models: [{ id: "existing" }] } };
  detail(bytedance);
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
      llm: expect.objectContaining({
        bytedance: expect.objectContaining({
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
    "bytedance",
    "new-model",
    "llm",
    expect.any(String),
  );
  expect(mocks.save).not.toHaveBeenCalled();
  fireEvent.click(add);
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(mocks.save.mock.calls[0][0].llm.default_model).toBe("existing");
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
    { id: "existing" },
    {
      id: "new-model",
      name: "Test model",
      params: { temperature: 0.5 },
    },
  ]);
});

type SavedEntry = {
  id: string;
  model_id?: string;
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
  mocks.config.llm = {
    provider: "deepseek",
    [provider.id]: { models: entries },
  };
  letSavesApply(view, provider);
  // A provider that only does LLM shows its models without tabs; nothing else
  // would render the models just put into the config.
  const llmTab = screen.queryByRole("tab", { name: "大语言" });
  if (llmTab) fireEvent.click(llmTab);
  else view.rerender(detailNode(provider));
  fireEvent.click(screen.getByRole("button", { name: `配置 ${entries[0].id}` }));
  return () => within(screen.getByRole("dialog"));
}

/** A request that answers only once `answer` is called. */
function pendingAnswer<T>() {
  let answer: ((value: T) => void) | undefined;
  const promise = new Promise<T>((resolve) => {
    answer = resolve;
  });
  return { promise, answer: (value: T) => answer?.(value) };
}

/** Change the request string of the saved model and leave the field, which saves it. */
function rebind(dialog: () => ReturnType<typeof within>, modelId: string) {
  const id = dialog().getByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: modelId } });
  fireEvent.blur(id);
}

/** Let every pending promise continuation run before looking at what it did. */
const settleAnswers = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

/** The reasoning field of an LLM model dialog. */
function reasoningField(dialog: ReturnType<typeof within>) {
  return dialog.getByRole("textbox", { name: "推理" });
}

/** Leave the reasoning field with `text` typed, which is what commits it. */
function typeTier(field: HTMLElement, text: string) {
  fireEvent.change(field, { target: { value: text } });
  fireEvent.blur(field);
}

/** Let saves land: the config takes them and the page re-renders. */
function letSavesApply(view: ReturnType<typeof detail>, provider: RegistryProvider) {
  mocks.save.mockImplementation(async (next) => {
    mocks.config = next;
  });
  mocks.refresh.mockImplementation(async () => {
    view.rerender(detailNode(provider));
  });
}

/**
 * Let the backend record reasoning steps, as it does after a detection: what
 * is recorded is what the next load of the config returns.
 */
function letBackendRecord(view: ReturnType<typeof detail>, provider: RegistryProvider) {
  letSavesApply(view, provider);
  mocks.recordStep.mockImplementation(
    async (providerId: string, entryId: string, _modelId: string | null, step: string | null) => {
      const llm = { ...(mocks.config.llm as Record<string, unknown>) };
      const section = { ...(llm[providerId] as { models: SavedEntry[] }) };
      section.models = section.models.map((entry) => {
        if (entry.id !== entryId) return entry;
        const params = { ...entry.params };
        if (step) params.auto_reasoning_effort = step;
        else delete params.auto_reasoning_effort;
        return { ...entry, params: Object.keys(params).length > 0 ? params : undefined };
      });
      llm[providerId] = section;
      mocks.config = { ...mocks.config, llm };
    },
  );
}

/** Start adding a custom LLM model of a provider, with all that "add" requires filled in. */
function openNewLlmModel(
  id = "new-model",
  name = "New LLM",
  provider: RegistryProvider = bytedance,
) {
  detail(provider);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(screen.getByRole("button", { name: "添加自定义模型" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), { target: { value: id } });
  fireEvent.change(screen.getByRole("textbox", { name: "显示名称" }), { target: { value: name } });
  return () => within(screen.getByRole("dialog"));
}

const openrouter = providers.find((p) => p.id === "openrouter") as RegistryProvider;

/** Pick `entry` from OpenRouter's model list, which adds it and opens it. */
async function addFromCatalog(entry: { id: string; reasoning?: unknown }) {
  mocks.listModels.mockResolvedValue({ data: [entry] });
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(await screen.findByRole("button", { name: entry.id }));
}

const GONE = () => expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

test("adding a model finds its reasoning step with one request and stores it", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const dialog = openNewLlmModel();
  // Automatic starts read-only at "off", where the backend's chain starts.
  expect(reasoningField(dialog())).toHaveValue("none");
  expect(reasoningField(dialog())).toHaveAttribute("readonly");

  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));

  expect(await screen.findByText("推理检测结果：low")).toBeInTheDocument();
  await waitFor(GONE);
  expect(mocks.testModel).toHaveBeenCalledOnce();
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.objectContaining({
      llm: expect.objectContaining({
        bytedance: expect.objectContaining({
          models: [{ id: "new-model", name: "New LLM" }],
        }),
      }),
    }),
    "bytedance",
    "new-model",
    "llm",
    expect.any(String),
  );
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
    { id: "new-model", name: "New LLM" },
  ]);
  // The step is the backend's to record, and only once the model exists.
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith("bytedance", "new-model", null, "low");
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
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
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
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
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
    expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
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
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith("bytedance", "new-model", null, "low");
});

test("a step found before the model id changed is detected again for the new model", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const dialog = openNewLlmModel("first-model");

  fireEvent.click(dialog().getByRole("button", { name: "测试" }));
  expect(await screen.findByText("模型请求成功（本次请求：low）")).toBeInTheDocument();

  const id = dialog().getByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: "second-model" } });
  expect(reasoningField(dialog())).toHaveValue("none");

  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));

  await waitFor(GONE);
  expect(mocks.testModel).toHaveBeenCalledTimes(2);
  expect(mocks.testModel.mock.calls[1].slice(1, 4)).toEqual(["bytedance", "second-model", "llm"]);
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "bytedance",
    "second-model",
    null,
    "low",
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
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
    { id: "new-model", name: "New LLM", params: { reasoning_effort: "high" } },
  ]);
});

test("the dialog cannot close while a detection is settling the step", async () => {
  const pending = pendingAnswer<{ output: string; elapsed_ms: number; reasoning_step: string }>();
  mocks.testModel.mockImplementationOnce(() => pending.promise);
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(dialog().getByRole("button", { name: "测试中…" })).toBeDisabled());

  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  expect(mocks.cancelTest).not.toHaveBeenCalled();

  pending.answer({ output: "Hello", elapsed_ms: 1000, reasoning_step: "default" });
  expect(await screen.findByText("推理检测结果：default")).toBeInTheDocument();
  await waitFor(GONE);
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "bytedance",
    "new-model",
    null,
    "default",
  );
});

test("the form is locked while the step of a new model is being settled", async () => {
  const pending = pendingAnswer<{ output: string; elapsed_ms: number; reasoning_step: string }>();
  mocks.testModel.mockImplementationOnce(() => pending.promise);
  const dialog = openNewLlmModel();
  fireEvent.click(dialog().getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(dialog().getByRole("button", { name: "测试中…" })).toBeDisabled());

  // Nothing can change the entry that is about to be added.
  expect(dialog().getByRole("textbox", { name: "Model ID" })).toBeDisabled();
  expect(dialog().getByRole("textbox", { name: "显示名称" })).toBeDisabled();
  expect(dialog().getByRole("spinbutton", { name: "温度" })).toBeDisabled();
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-disabled", "true");

  pending.answer({ output: "Hello", elapsed_ms: 1000, reasoning_step: "low" });
  await waitFor(GONE);
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith("bytedance", "new-model", null, "low");
});

test("a detection that times out in a saved model's dialog leaves the test button usable", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    // The model is saved, its dialog opens and the detection starts; it never answers.
    mocks.testModel.mockImplementationOnce(
      () =>
        new Promise(() => {
          /* never answers */
        }),
    );
    const view = detail(bytedance);
    letSavesApply(view, bytedance);
    await addFromCatalog({ id: "listed-model" });
    const dialog = () => within(screen.getByRole("dialog"));
    await waitFor(() => expect(dialog().getByRole("button", { name: "测试中…" })).toBeDisabled());

    act(() => {
      vi.advanceTimersByTime(10_000);
    });
    expect(await screen.findByText("推理检测超时，已跳过")).toBeInTheDocument();
    // The dialog stays open here, so the button has to come back.
    await waitFor(() => expect(dialog().getByRole("button", { name: "测试" })).toBeEnabled());
    expect(reasoningField(dialog())).toHaveValue("none");
  } finally {
    vi.useRealTimers();
  }
});

test.each([
  [
    "a tier can be asked for",
    { mandatory: true, supported_efforts: ["max", "high", "low"] },
    "low",
  ],
  ["allowed to switch reasoning off", { mandatory: false }, null],
])("an OpenRouter model from the list takes its step from the catalog: %s", async (_name, reasoning, recorded) => {
  const view = detail(openrouter);
  letBackendRecord(view, openrouter);

  await addFromCatalog({ id: "vendor/model", reasoning });
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());

  expect(mocks.save.mock.calls[0][0].llm.openrouter.models).toEqual([
    { id: "vendor/model", name: "vendor/model" },
  ]);
  // The catalog's answer is recorded without a request, and "off" records nothing.
  expect(mocks.recordStep).toHaveBeenCalledTimes(recorded ? 1 : 0);
  if (recorded) {
    expect(mocks.recordStep).toHaveBeenCalledWith("openrouter", "vendor/model", null, recorded);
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
  expect(mocks.save.mock.calls[0][0].llm.openrouter.models).toEqual([
    { id: "vendor/model", name: "vendor/model" },
  ]);

  // The saved model opens, and its step is detected right there.
  expect(await screen.findByText("推理检测结果：none")).toBeInTheDocument();
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  expect(mocks.testModel).toHaveBeenCalledOnce();
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.anything(),
    "openrouter",
    "vendor/model",
    "llm",
    expect.any(String),
  );
  // A detection that finds "off" clears the record instead of setting one.
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "openrouter",
    "vendor/model",
    null,
    null,
  );
});

test("a model taken from a list without catalog facts is detected once it is added", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "low",
  });
  const view = detail(bytedance);
  letBackendRecord(view, bytedance);

  await addFromCatalog({ id: "listed-model" });
  expect(await screen.findByText("推理检测结果：low")).toBeInTheDocument();
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
    "bytedance",
    "listed-model",
    null,
    "low",
  );
  // One save, of the model: the step went straight to the backend.
  expect(mocks.save).toHaveBeenCalledOnce();
  await waitFor(() =>
    expect(reasoningField(within(screen.getByRole("dialog")))).toHaveValue("low"),
  );
});

test("a test in automatic mode records the step it found", async () => {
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
  // The backend alone records steps: nothing goes through a save of the config.
  expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith("bytedance", "chosen", null, "low");
  expect(mocks.save).not.toHaveBeenCalled();
});

test("a step recorded after one test does not cancel the next one", async () => {
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view);
  // The first answer is recorded at once. The reload that shows it comes late,
  // after a second test has begun: the recorded step is nothing a test reads.
  const reloaded = pendingAnswer<void>();
  mocks.refresh.mockImplementationOnce(async () => {
    await reloaded.promise;
    const llm = { ...(mocks.config.llm as Record<string, unknown>) };
    llm.bytedance = { models: [{ id: "chosen", params: { auto_reasoning_effort: "low" } }] };
    mocks.config = { ...mocks.config, llm };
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
  // What the field shows and what the next polish sends follow the answer.
  await waitFor(() =>
    expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith("bytedance", "chosen", null, null),
  );
  await waitFor(() => expect(reasoningField(dialog())).toHaveValue("none"));
});

test("a test in manual mode sends the user's tier and records nothing", async () => {
  // Even a report of "off" changes nothing: the tier is the user's to change.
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
      llm: expect.objectContaining({
        bytedance: expect.objectContaining({
          models: [{ id: "chosen", params: { reasoning_effort: "low" } }],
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

test("the reasoning help is the tooltip: how automatic chooses and what manual takes", async () => {
  const dialog = openSavedLlmModel(detail(bytedance));
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));

  // The field carries what was typed; what may be typed is in the help.
  expect(reasoningField(dialog())).not.toHaveAttribute("placeholder");

  fireEvent.mouseEnter(dialog().getByRole("button", { name: "推理说明" }));
  const help = (await screen.findByRole("tooltip")).textContent ?? "";
  expect(help).toContain("能关闭推理就关闭");
  expect(help).toContain("可填 none、minimal、low、medium、high、xhigh、max");
  expect(help).not.toContain("这家供应商");
});

test.each([
  ["siliconflow", "只有开关"],
  ["anthropic", "只能关闭推理"],
])("the reasoning help of %s says what becomes of a tier above none", async (id, words) => {
  const provider = providers.find((p) => p.id === id) as RegistryProvider;
  const dialog = openSavedLlmModel(detail(provider), undefined, provider);

  fireEvent.mouseEnter(dialog().getByRole("button", { name: "推理说明" }));

  expect((await screen.findByRole("tooltip")).textContent).toContain(words);
});

test.each([
  // Current Claude models refuse both sampling parameters.
  ["anthropic", ["最大输出长度"]],
  ["bytedance", ["温度", "最大输出长度", "Top P"]],
])("%s offers only the parameters its interface takes", async (id, names) => {
  const provider = providers.find((p) => p.id === id) as RegistryProvider;
  const dialog = openSavedLlmModel(detail(provider), undefined, provider);

  expect(
    dialog()
      .getAllByRole("spinbutton")
      .map((field) => field.getAttribute("aria-label")),
  ).toEqual(names);
});

test("a custom gateway has no reasoning row, so its test records no step", async () => {
  const gateway = providers.find((p) => p.id === "custom_openai") as RegistryProvider;
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "default",
  });
  mocks.config.llm = {
    provider: "custom_openai",
    custom_openai: { models: [{ id: "gateway-model" }] },
  };
  letSavesApply(render(detailNode(gateway)), gateway);
  fireEvent.click(screen.getByRole("button", { name: "配置 gateway-model" }));
  const dialog = () => within(screen.getByRole("dialog"));

  expect(dialog().queryByRole("textbox", { name: "推理" })).not.toBeInTheDocument();
  fireEvent.click(dialog().getByRole("button", { name: "测试" }));

  expect(await screen.findByText("模型请求成功（本次请求：default）")).toBeInTheDocument();
  expect(mocks.save).not.toHaveBeenCalled();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("changing the model id in automatic mode replaces the recorded step", async () => {
  mocks.testModel.mockResolvedValue({
    output: "Hello",
    elapsed_ms: 1000,
    reasoning_step: "default",
  });
  const view = detail(bytedance);
  const dialog = openSavedLlmModel(view, { auto_reasoning_effort: "low" });
  letBackendRecord(view, bytedance);
  expect(reasoningField(dialog())).toHaveValue("low");

  const id = dialog().getByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: "other-model" } });
  fireEvent.blur(id);

  // The edit is saved first: the step of the model requested before is gone by
  // then, and the detection brings the new one.
  await waitFor(() => expect(mocks.recordStep).toHaveBeenCalledOnce());
  expect(mocks.save).toHaveBeenCalledOnce();
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
    { id: "chosen", model_id: "other-model" },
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
  );
  expect(mocks.testModel).toHaveBeenCalledWith(
    expect.objectContaining({
      llm: expect.objectContaining({
        bytedance: expect.objectContaining({
          models: [expect.objectContaining({ model_id: "other-model" })],
        }),
      }),
    }),
    "bytedance",
    "chosen",
    "llm",
    expect.any(String),
  );
  await waitFor(() => expect(reasoningField(dialog())).toHaveValue("default"));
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
  // The old model's answer comes while the new request string is still being
  // saved: it must not be handed to the backend under the new model.
  running.answer({ output: "Hello", elapsed_ms: 1000, reasoning_step: "low" });
  await settleAnswers();
  expect(mocks.recordStep).not.toHaveBeenCalled();

  // The step that ends up recorded is the new model's own.
  written();
  await waitFor(() => expect(mocks.testModel).toHaveBeenCalledTimes(2));
  await waitFor(() =>
    expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith(
      "bytedance",
      "chosen",
      "other-model",
      "default",
    ),
  );
});

test("changing the model id in manual mode detects nothing", async () => {
  const dialog = openSavedLlmModel(detail(bytedance), { reasoning_effort: "high" });

  const id = dialog().getByRole("textbox", { name: "Model ID" });
  fireEvent.change(id, { target: { value: "other-model" } });
  fireEvent.blur(id);

  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(mocks.testModel).not.toHaveBeenCalled();
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("clearing the request string looks the model's own id up in the catalog", async () => {
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  mocks.listModels.mockResolvedValue({
    data: [{ id: "chosen", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  const dialog = openSavedLlmModel(view, undefined, openrouter, [
    { id: "chosen", model_id: "vendor/override" },
  ]);
  letBackendRecord(view, openrouter);
  expect(dialog().getByRole("textbox", { name: "Model ID" })).toHaveValue("vendor/override");

  rebind(dialog, "");

  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(mocks.save.mock.calls[0][0].llm.openrouter.models).toEqual([{ id: "chosen" }]);
  // What the catalog says about the model the entry asks for now, without a request.
  await waitFor(() =>
    expect(mocks.recordStep).toHaveBeenCalledExactlyOnceWith("openrouter", "chosen", null, "low"),
  );
  expect(mocks.testModel).not.toHaveBeenCalled();
});

test("a catalog answer that arrives after the model was removed stores nothing", async () => {
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  const lookup = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => lookup.promise);
  const dialog = openSavedLlmModel(view, undefined, openrouter);
  rebind(dialog, "new-model");
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());

  // The lookup is still running when the model goes away.
  fireEvent.click(dialog().getByRole("button", { name: "移除" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  lookup.answer({
    data: [{ id: "new-model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  await settleAnswers();

  // Nothing brings the removed model back.
  expect(mocks.save).toHaveBeenCalledTimes(2);
  expect(mocks.save.mock.calls[1][0].llm.openrouter.models).toEqual([]);
  expect(mocks.recordStep).not.toHaveBeenCalled();
});

test("a catalog answer for a model the entry no longer asks for is dropped", async () => {
  const view = detail(openrouter);
  letSavesApply(view, openrouter);
  const lookup = pendingAnswer<{ data: unknown }>();
  mocks.listModels.mockImplementationOnce(() => lookup.promise);
  const dialog = openSavedLlmModel(view, undefined, openrouter);
  rebind(dialog, "first-model");
  await waitFor(() => expect(mocks.listModels).toHaveBeenCalledOnce());
  // Asked for again before the first lookup answers. The catalog knows nothing about this one.
  rebind(dialog, "second-model");
  await waitFor(() => expect(mocks.testModel).toHaveBeenCalledOnce());

  lookup.answer({
    data: [{ id: "first-model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
  });
  await settleAnswers();

  expect(mocks.save.mock.calls.map(([next]) => next.llm.openrouter.models)).toEqual([
    [{ id: "chosen", model_id: "first-model" }],
    [{ id: "chosen", model_id: "second-model" }],
  ]);
  expect(mocks.recordStep).not.toHaveBeenCalled();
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
    expect(mocks.save.mock.calls[0][0].llm.openrouter.models).toEqual([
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
    // The catalog takes six seconds to say nothing about the model.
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

    // Four seconds are left to the request, not ten.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3_999);
    });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });

    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(mocks.save.mock.calls[0][0].llm.openrouter.models).toEqual([
      { id: "new-model", name: "New LLM" },
    ]);
  } finally {
    vi.useRealTimers();
  }
});

test("switching to manual keeps the shown step and typing another one saves it", async () => {
  const dialog = openSavedLlmModel(detail(bytedance));

  fireEvent.click(dialog().getByRole("button", { name: "手动" }));

  // "off" is what automatic asked for, so it is what manual starts from.
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
    { id: "chosen", params: { reasoning_effort: "none" } },
  ]);
  const field = reasoningField(dialog());
  expect(field).toHaveValue("none");
  expect(field).not.toHaveAttribute("readonly");
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-pressed", "true");

  // Case and surrounding space do not make another tier.
  typeTier(field, " High ");

  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  expect(mocks.save.mock.calls[1][0].llm.bytedance.models).toEqual([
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

test("the same tier typed with another spelling is shown as stored", async () => {
  const dialog = openSavedLlmModel(detail(bytedance), { reasoning_effort: "low" });

  typeTier(reasoningField(dialog()), "LOW");

  expect(mocks.save).not.toHaveBeenCalled();
  expect(reasoningField(dialog())).toHaveValue("low");
});

test("switching back to automatic removes the manual tier", async () => {
  const dialog = openSavedLlmModel(detail(bytedance), {
    reasoning_effort: "high",
    temperature: 0.2,
  });
  expect(reasoningField(dialog())).toHaveValue("high");
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-pressed", "true");

  fireEvent.click(dialog().getByRole("button", { name: "自动" }));

  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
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
])("automatic mode shows the recorded step %s as it is and never saves it", async (step) => {
  const dialog = openSavedLlmModel(detail(bytedance), {
    auto_reasoning_effort: step,
    temperature: 0.2,
  });
  expect(reasoningField(dialog())).toHaveValue(step);
  expect(reasoningField(dialog())).toHaveAttribute("readonly");
  expect(dialog().getByRole("button", { name: "自动" })).toHaveAttribute("aria-pressed", "true");

  // Editing an unrelated parameter sends the entry back without the backend's field.
  const temperature = dialog().getByRole("spinbutton", { name: "温度" });
  fireEvent.change(temperature, { target: { value: "0.6" } });
  fireEvent.blur(temperature);

  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  expect(mocks.save.mock.calls[0][0].llm.bytedance.models).toEqual([
    { id: "chosen", params: { temperature: 0.6 } },
  ]);
});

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
  // Switching to manual is the first save; the tier below is the one put on hold.
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  const written = holdNextSave();

  typeTier(reasoningField(dialog()), "high");
  // The commit and the page's update land in one render: no step back to the saved tier.
  expect(reasoningField(dialog())).toHaveValue("high");
  expect(dialog().getByRole("button", { name: "手动" })).toHaveAttribute("aria-pressed", "true");
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));

  // Another parameter of the same model is edited before that save comes back.
  const temperature = dialog().getByRole("spinbutton", { name: "温度" });
  fireEvent.change(temperature, { target: { value: "0.6" } });
  fireEvent.blur(temperature);

  written();
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(3));
  // The later save is built on the one that carries the typed tier.
  expect(mocks.save.mock.calls[2][0].llm.bytedance.models).toEqual([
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
  // Both tier saves are held; the earlier one is let go first.
  const [letHighSave, letMaxSave] = [holdNextSave(), holdNextSave()];

  typeTier(reasoningField(dialog()), "high");
  typeTier(reasoningField(dialog()), "max");
  // The second tier save waits behind the first, so two have reached the backend.
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));

  // The first tier save comes back with "high"; the field stays on the later choice.
  letHighSave();
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(3));
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalledTimes(2));
  expect(reasoningField(dialog())).toHaveValue("max");

  letMaxSave();
  await waitFor(() => expect(mocks.refresh).toHaveBeenCalledTimes(3));
  expect(reasoningField(dialog())).toHaveValue("max");
  expect(mocks.save.mock.calls[2][0].llm.bytedance.models).toEqual([
    { id: "chosen", params: { reasoning_effort: "max" } },
  ]);
});

test("a change made while another is still being saved keeps that one", async () => {
  const entries: SavedEntry[] = [{ id: "kept" }, { id: "removed" }];
  const dialog = openSavedLlmModel(detail(bytedance), undefined, bytedance, entries);

  // A manual tier for the first model is still being written...
  const written = holdNextSave();
  fireEvent.click(dialog().getByRole("button", { name: "手动" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());

  // ...when the other model is removed.
  fireEvent.keyDown(window, { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: "配置 removed" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "移除" }));

  written();
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  // The later save is built on the earlier one, so it carries both changes.
  expect(mocks.save.mock.calls[1][0].llm.bytedance.models).toEqual([
    { id: "kept", params: { reasoning_effort: "none" } },
  ]);
});

test.each([
  { button: "添加模型", provider: "", selected: "" },
  { button: "添加并使用模型", provider: "bytedance", selected: "new-model" },
])("manual LLM $button applies only the requested selection", async ({
  button,
  provider,
  selected,
}) => {
  mocks.config.llm = { provider: "bytedance", bytedance: { models: [] } };
  const view = detail(bytedance);
  mocks.save.mockImplementation(async (next) => {
    mocks.config = next;
  });
  mocks.refresh.mockImplementation(async () => view.rerender(detailNode(bytedance)));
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
    fireEvent.click(form.getByRole("button", { name: "添加并使用模型" }));
    expect(await screen.findByText("Cannot save model")).toBeInTheDocument();
  }
  fireEvent.click(form.getByRole("button", { name: button }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.save).toHaveBeenCalledTimes(selected ? 1 : 2);
  expect(mocks.save.mock.calls.at(-1)?.[0].llm).toMatchObject({
    provider,
    default_model: selected,
    bytedance: { models: [{ id: "new-model", name: "New LLM" }] },
  });
  expect(!!screen.queryByText("当前使用")).toBe(!!selected);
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

test("changing recognition mode migrates a legacy custom URL without losing its prefix", async () => {
  mocks.config = {
    audio: {
      provider: "doubao-streaming",
      models: ["doubao-streaming"],
      credentials: { bytedance: { url: "wss://example.test/sauc/bigmodel_nostream" } },
    },
  };
  detail(bytedance);
  expect(screen.getByRole("textbox")).toHaveValue("wss://example.test/sauc");
  fireEvent.click(screen.getByRole("button", { name: /配置 豆包/ }));
  const mode = screen.getByRole("combobox", { name: "识别方式" });
  expect(mode).toHaveValue("wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_nostream");
  fireEvent.change(mode, {
    target: { value: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async" },
  });
  await waitFor(() => expect(mocks.save).toHaveBeenCalledOnce());
  const audio = mocks.save.mock.calls.at(-1)?.[0].audio;
  expect(audio.credentials.bytedance.url_base).toBe("wss://example.test/sauc");
  expect(audio.credentials.bytedance.url).toBeUndefined();
  expect(audio["doubao-streaming"].url).toContain("bigmodel_async");
});

test("Doubao resource ID remains editable in the model modelModal", () => {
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

test("VAD reads shared values, writes there and resets without losing other defaults", async () => {
  detail(local);
  fireEvent.click(screen.getByRole("button", { name: "配置 Silero VAD" }));
  const threshold = screen
    .getAllByRole("spinbutton")
    .find((input) => (input as HTMLInputElement).value === "0.7") as HTMLElement;
  fireEvent.change(threshold, { target: { value: "0.6" } });
  fireEvent.blur(threshold);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  expect(mocks.save.mock.calls.at(-1)?.[0].audio.asr_defaults).toEqual({
    rate: 48000,
    num_threads: 7,
    vad: { threshold: 0.6, min_speech_duration: 0.3 },
  });
  fireEvent.click(screen.getByRole("button", { name: "恢复默认" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(2));
  expect(mocks.save.mock.calls.at(-1)?.[0].audio.asr_defaults).toEqual({
    rate: 48000,
    num_threads: 7,
  });
});

test("Qwen credentials expose only Key and URL with a default and endpoint help", async () => {
  const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
  const endpoint = "wss://maas.qianwenaiapi.com/api-ws/v1/inference";
  mocks.config.audio = {
    provider: "doubao-streaming",
    credentials: { qwen: { api_key: "test-key", url: "" } },
  };
  detail(qwen);
  expect(screen.getByDisplayValue("test-key")).toHaveAttribute("type", "password");
  const url = screen.getByDisplayValue(endpoint);
  expect(screen.queryByText("接入平台")).not.toBeInTheDocument();
  fireEvent.focus(screen.getByRole("button", { name: "URL说明" }));
  expect(screen.getByRole("tooltip")).toHaveTextContent("平台、地域和业务空间");
  expect(screen.getByRole("tooltip")).toHaveTextContent("配置教程");
  fireEvent.change(url, { target: { value: "wss://custom.example/asr" } });
  fireEvent.blur(url);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  expect(mocks.save.mock.calls.at(-1)?.[0].audio.credentials.qwen).toEqual({
    api_key: "test-key",
    url: "wss://custom.example/asr",
  });
  expect(mocks.save.mock.calls.at(-1)?.[0].audio.provider).toBe("doubao-streaming");
  cleanup();
  mocks.config.audio = { credentials: { qwen: { api_key: "test-key", url: "   " } } };
  detail(qwen);
  expect(screen.getByDisplayValue(endpoint)).toBeInTheDocument();
});

test("Qwen model reset preserves provider credentials and active model", async () => {
  const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
  const credentials = { qwen: { api_key: "test-key", url: "wss://custom.example/asr" } };
  mocks.config.audio = {
    provider: "doubao-streaming",
    models: ["qwen-asr-message", "qwen-asr-streaming"],
    credentials,
    "qwen-asr-message": { intermediate_result_enabled: false, enable_ddc: false },
  };
  detail(qwen);
  fireEvent.click(screen.getByRole("button", { name: "配置 Qwen ASR 3.1 Message" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText("实时中间结果")).toBeInTheDocument();
  expect(dialog.getByText("语义顺滑")).toBeInTheDocument();
  expect(dialog.queryByText("识别语言提示")).not.toBeInTheDocument();
  const reset = dialog.getByRole("button", { name: "恢复默认" });
  fireEvent.click(reset);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(saved.audio.credentials).toEqual(credentials);
  expect(saved.audio.provider).toBe("doubao-streaming");
  expect(saved.audio["qwen-asr-message"]).toBeUndefined();
});

test("editing Qwen settings keeps legacy smoothing off and stores the shared field", async () => {
  const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
  mocks.config.audio = {
    provider: "doubao-streaming",
    models: ["qwen-asr-message"],
    "qwen-asr-message": { disfluency_removal_enabled: false },
  };
  detail(qwen);
  fireEvent.click(screen.getByRole("button", { name: "配置 Qwen ASR 3.1 Message" }));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText("语义顺滑")).toBeInTheDocument();
  expect(dialog.queryByText("内置整理")).not.toBeInTheDocument();
  const toggles = dialog.getAllByRole("checkbox");
  expect(toggles[1]).not.toBeChecked();
  fireEvent.click(toggles[2]);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0].audio["qwen-asr-message"];
  expect(saved).toMatchObject({ enable_ddc: false, keep_dialect: true });
  expect(saved).not.toHaveProperty("disfluency_removal_enabled");
});

test("Qwen LLM credentials show endpoint help and save independently of ASR", async () => {
  const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
  mocks.config.audio = {
    provider: "qwen-asr-message",
    credentials: { qwen: { api_key: "asr-key", url: "wss://asr.example/inference" } },
  };
  const audio = mocks.config.audio;
  mocks.config.llm = { provider: "deepseek", qwen: { api_key: "llm-key", models: [] } };
  detail(qwen);
  expect(screen.getByRole("region", { name: "千问" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  expect(screen.getByDisplayValue("llm-key")).toHaveAttribute("type", "password");
  const url = screen.getByDisplayValue("https://maas.qianwenaiapi.com/compatible-mode/v1");
  fireEvent.focus(screen.getByRole("button", { name: "URL说明" }));
  expect(screen.getByRole("tooltip")).toHaveTextContent("配置教程");
  expect(screen.getByRole("tooltip")).toHaveTextContent("平台、地域和业务空间");
  expect(screen.queryByText("接入平台")).not.toBeInTheDocument();
  fireEvent.change(url, {
    target: { value: "https://workspace.cn-beijing.maas.aliyuncs.com/compatible-mode/v1" },
  });
  fireEvent.blur(url);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(saved.audio).toEqual(audio);
  expect(saved.llm.provider).toBe("deepseek");
  expect(saved.llm.qwen).toEqual({
    api_key: "llm-key",
    models: [],
    url: "https://workspace.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
  });
});

test("Qwen LLM discovers and saves models through the existing add-model flow", async () => {
  const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
  mocks.config.llm = { provider: "deepseek", qwen: { api_key: "llm-key", models: [] } };
  mocks.listModels.mockResolvedValue({ data: [{ id: "qwen3.8-flash", name: "Flash" }] });
  const audio = mocks.config.audio;
  detail(qwen);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  fireEvent.click(await screen.findByRole("button", { name: "Flash" }));
  expect(mocks.listModels).toHaveBeenCalledWith("qwen");
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  const saved = mocks.save.mock.calls.at(-1)?.[0];
  expect(saved.llm.qwen.models).toEqual([{ id: "qwen3.8-flash", name: "Flash" }]);
  expect(saved.llm.qwen.api_key).toBe("llm-key");
  expect(saved.audio).toEqual(audio);
});

test("Qwen LLM tests a saved model without switching the active provider", async () => {
  const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
  mocks.config.llm = {
    provider: "deepseek",
    qwen: { api_key: "llm-key", models: [{ id: "qwen3.8-flash", name: "Flash" }] },
  };
  detail(qwen);
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "配置 Flash" }));
  fireEvent.click(screen.getByRole("button", { name: "测试" }));
  await waitFor(() =>
    expect(mocks.testModel).toHaveBeenCalledWith(
      expect.objectContaining({
        llm: expect.objectContaining({
          provider: "deepseek",
          qwen: expect.objectContaining({ api_key: "llm-key" }),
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

test("shared API keys are saved under api_key rather than url", async () => {
  const provider: RegistryProvider = {
    ...bytedance,
    credentials: { shared: { fields: [{ key: "api_key", type: "password" }] } },
  };
  const view = detail(provider);
  const input = view.container.querySelector('input[type="password"]') as HTMLInputElement;
  fireEvent.change(input, { target: { value: "shared-test-key" } });
  fireEvent.blur(input);
  await waitFor(() => expect(mocks.save).toHaveBeenCalled());
  expect(mocks.save.mock.calls[0][0].model_providers.credentials.bytedance).toEqual({
    api_key: "shared-test-key",
  });
});

test("model information shows capabilities above languages without opening configuration", () => {
  const qwen = providers.find((p) => p.id === "qwen") as RegistryProvider;
  mocks.config.audio = { provider: "qwen-asr-message" };
  detail(qwen);
  fireEvent.focus(screen.getAllByRole("button", { name: "模型信息" })[0]);
  const tooltip = screen.getByRole("tooltip");
  expect(tooltip).toHaveTextContent("流式输出");
  expect(tooltip).toHaveTextContent("支持语言");
  expect(tooltip.textContent?.indexOf("流式输出")).toBeLessThan(
    tooltip.textContent?.indexOf("支持语言") ?? 0,
  );
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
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

test.each([
  "speech",
  "language",
])("adding a %s catalog model opens its saved configuration for testing", async (kind) => {
  mocks.config.llm = { provider: "deepseek", bytedance: { models: [] } };
  const view = detail(bytedance);
  mocks.save.mockImplementation(async (next) => {
    mocks.config = next;
  });
  mocks.refresh.mockImplementation(async () => {
    view.rerender(detailNode(bytedance));
  });
  if (kind !== "speech") fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  const speechModel = models.find(
    (model) => model.provider === "bytedance" && model.category === "asr",
  ) as RegistryModel;
  const expectedId = kind === "speech" ? speechModel.id : "model-a";
  if (kind === "speech") {
    fireEvent.click(screen.getByRole("button", { name: new RegExp(speechModel.name) }));
  } else {
    fireEvent.click(await screen.findByRole("button", { name: "model-a" }));
  }
  await waitFor(() => expect(screen.getByRole("button", { name: "测试" })).toBeInTheDocument());
  expect(screen.getByRole("heading", { name: "模型配置" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "测试" }));
  await waitFor(() =>
    expect(mocks.testModel).toHaveBeenCalledWith(
      expect.anything(),
      "bytedance",
      expectedId,
      kind === "speech" ? "asr" : "llm",
      expect.any(String),
    ),
  );
  const select = screen.getByRole("button", { name: "使用模型" });
  fireEvent.click(select);
  await waitFor(() => expect(screen.queryByRole("button", { name: "使用模型" })).toBeNull());
  expect(within(screen.getByRole("dialog")).getByText("当前使用")).toBeInTheDocument();
});
