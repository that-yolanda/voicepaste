import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { AsrDefaults } from "@/settings/lib/model";
import { ProviderDetailPage } from "@/settings/pages/models/ProviderDetailPage";
import { SettingsProvider, useSettings } from "@/settings/SettingsProvider";
import type { RegistryModel, RegistryProvider } from "@/settings/types/models";
import registry from "../../../registry.json";

type Rec = Record<string, unknown>;
const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value)) as T;
const rec = (value: unknown): Rec => (value && typeof value === "object" ? (value as Rec) : {});

const mocks = vi.hoisted(() => ({
  onDisk: {} as Rec,
  revision: 1,
  llmCredentialRevision: 1,
  getData: vi.fn(),
  save: vi.fn(),
  onWindowFocus: vi.fn(),
  listAsr: vi.fn(),
  listLlm: vi.fn(),
  testModel: vi.fn(),
  cancelTest: vi.fn(),
  recordStep: vi.fn(),
  deleteModel: vi.fn(),
  deleteLocalAsrModel: vi.fn(),
  downloadModel: vi.fn(),
  openExternal: vi.fn(),
}));

vi.mock("@/settings/bridge", () => ({
  getData: mocks.getData,
  saveConfigObject: mocks.save,
  onWindowFocus: mocks.onWindowFocus,
  listAsrModels: mocks.listAsr,
  listLlmModels: mocks.listLlm,
  testModel: mocks.testModel,
  cancelModelTest: mocks.cancelTest,
  recordAutoReasoningStep: mocks.recordStep,
  deleteModel: mocks.deleteModel,
  deleteLocalAsrModel: mocks.deleteLocalAsrModel,
  downloadModel: mocks.downloadModel,
  openExternalUrl: mocks.openExternal,
}));

const models = registry.models as RegistryModel[];
const providers = registry.providers as RegistryProvider[];
const openrouter = providers.find((provider) => provider.id === "openrouter") as RegistryProvider;
const defaults = {
  ...registry.defaults.asr,
  vad: { ...registry.defaults.vad, threshold: 0.7 },
} as AsrDefaults;

function runtime() {
  const modelRevisions: Record<string, number> = {
    "asr:openrouter:old-model": 1,
    "asr:openrouter:new-model": 2,
  };
  for (const [providerId, provider] of Object.entries(rec(mocks.onDisk.providers))) {
    const models = rec(rec(provider).llm).models;
    if (!Array.isArray(models)) continue;
    models.forEach((entry, index) => {
      const id = rec(entry).id;
      if (typeof id === "string" && id) modelRevisions[`llm:${providerId}:${id}`] = 10 + index;
    });
  }
  return {
    configRevision: mocks.revision,
    modelRevisions,
    credentialRevisions: {
      "asr:openrouter": 1,
      "llm:openrouter": mocks.llmCredentialRevision,
    },
  };
}

function Screen() {
  const { settings, scheduleSave, replaceConfig } = useSettings();
  const theme = rec(rec(settings?.parsedConfig).app).theme;
  return (
    <div>
      <span data-testid="theme">{String(theme ?? "")}</span>
      <button type="button" onClick={() => void scheduleSave({ app: { theme: "dark" } })}>
        深色主题
      </button>
      <button
        type="button"
        onClick={() =>
          void replaceConfig((latest) => ({
            ...latest,
            active: { asr: { provider: "openrouter", model_id: "new-model" }, llm: null },
          }))
        }
      >
        选择新模型
      </button>
      <ProviderDetailPage
        provider={openrouter}
        providers={providers}
        models={models}
        asrDefaults={defaults}
        downloaded={[]}
        downloadProgress={{}}
        onDownloadedChange={async () => {}}
        onRegistryChange={async () => models}
        onBack={() => {}}
      />
    </div>
  );
}

function pendingAnswer<T>() {
  let answer: ((value: T) => void) | undefined;
  const promise = new Promise<T>((resolve) => {
    answer = resolve;
  });
  return { promise, answer: (value: T) => answer?.(value) };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.onDisk = {
    config_version: 2,
    app: { theme: "light" },
    providers: {
      openrouter: {
        credentials: { url: "https://openrouter.ai/api/v1", api_key: "key-a" },
        asr: {
          models: [
            { id: "old-model", request_model: "vendor/old" },
            { id: "new-model", request_model: "vendor/new" },
          ],
        },
        llm: { models: [] },
      },
    },
    active: { asr: { provider: "openrouter", model_id: "old-model" }, llm: null },
  };
  mocks.revision = 1;
  mocks.llmCredentialRevision = 1;
  mocks.getData.mockImplementation(async () => ({
    parsedConfig: clone(mocks.onDisk),
    runtime: runtime(),
  }));
  mocks.save.mockImplementation(async (next: Rec, baseRevision?: number) => {
    if (baseRevision !== mocks.revision) {
      return {
        ok: false,
        conflict: true,
        parsedConfig: clone(mocks.onDisk),
        runtime: runtime(),
      };
    }
    mocks.onDisk = clone(next);
    mocks.revision += 1;
    return { ok: true, parsedConfig: clone(mocks.onDisk), runtime: runtime() };
  });
  mocks.onWindowFocus.mockImplementation(() => () => {});
  mocks.listAsr.mockReset();
  mocks.listLlm.mockReset().mockResolvedValue({ data: [] });
  mocks.testModel.mockReset().mockResolvedValue({ output: "ok", elapsed_ms: 1 });
  mocks.cancelTest.mockReset().mockResolvedValue(undefined);
  mocks.recordStep.mockReset().mockResolvedValue(true);
  mocks.deleteModel.mockReset().mockResolvedValue(undefined);
  mocks.deleteLocalAsrModel.mockReset().mockResolvedValue(undefined);
  mocks.downloadModel.mockReset().mockResolvedValue(undefined);
  mocks.openExternal.mockReset().mockResolvedValue(undefined);
});

afterEach(cleanup);

test("a theme save during an in-flight OpenRouter clear keeps both the theme and empty selection", async () => {
  const lookup = pendingAnswer<{ data: unknown[]; selectionCleared?: boolean }>();
  mocks.listAsr.mockImplementationOnce(() => lookup.promise);
  render(
    <SettingsProvider>
      <Screen />
    </SettingsProvider>,
  );
  await waitFor(() => expect(screen.getByTestId("theme")).toHaveTextContent("light"));

  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listAsr).toHaveBeenCalledOnce());

  // The backend has already cleared the stale selection, but the listing
  // response has not reached the window yet.
  mocks.onDisk = {
    ...mocks.onDisk,
    active: { ...rec(mocks.onDisk.active), asr: null },
  };
  mocks.revision += 1;

  fireEvent.click(screen.getByRole("button", { name: "深色主题" }));
  await waitFor(() =>
    expect(mocks.onDisk).toMatchObject({
      app: { theme: "dark" },
      active: { asr: null, llm: null },
    }),
  );
  // The save did not wait for the hanging network response.
  expect(mocks.listAsr.mock.results[0]?.type).toBe("return");

  await act(async () => {
    lookup.answer({ data: [], selectionCleared: true });
  });
  await waitFor(() => expect(screen.getByTestId("theme")).toHaveTextContent("dark"));
  expect(mocks.onDisk).toMatchObject({
    app: { theme: "dark" },
    active: { asr: null, llm: null },
  });
});

test("an explicit new selection survives a stale OpenRouter listing response", async () => {
  const lookup = pendingAnswer<{ data: unknown[]; selectionCleared?: boolean }>();
  mocks.listAsr.mockImplementationOnce(() => lookup.promise);
  render(
    <SettingsProvider>
      <Screen />
    </SettingsProvider>,
  );
  await waitFor(() => expect(screen.getByTestId("theme")).toHaveTextContent("light"));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listAsr).toHaveBeenCalledOnce());

  mocks.onDisk = {
    ...mocks.onDisk,
    active: { ...rec(mocks.onDisk.active), asr: null },
  };
  mocks.revision += 1;

  fireEvent.click(screen.getByRole("button", { name: "选择新模型" }));
  await waitFor(() =>
    expect(mocks.onDisk).toMatchObject({
      active: { asr: { provider: "openrouter", model_id: "new-model" }, llm: null },
    }),
  );

  await act(async () => {
    lookup.answer({ data: [], selectionCleared: true });
  });
  await waitFor(() =>
    expect(mocks.onDisk).toMatchObject({
      active: { asr: { provider: "openrouter", model_id: "new-model" }, llm: null },
    }),
  );
});

test("a save conflict that changes the OpenRouter key drops the custom catalog step", async () => {
  mocks.listLlm.mockResolvedValueOnce({
    data: [{ id: "vendor/model", reasoning: { mandatory: true, supported_efforts: ["low"] } }],
    source: { url: "https://openrouter.ai/api/v1", credentialRevision: 1 },
  });
  render(
    <SettingsProvider>
      <Screen />
    </SettingsProvider>,
  );
  await waitFor(() => expect(screen.getByTestId("theme")).toHaveTextContent("light"));
  fireEvent.click(screen.getByRole("tab", { name: "大语言" }));
  fireEvent.click(screen.getByRole("button", { name: "添加模型" }));
  await waitFor(() => expect(mocks.listLlm).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByRole("button", { name: "添加自定义模型" }));
  fireEvent.change(screen.getByRole("textbox", { name: "Model ID" }), {
    target: { value: "vendor/model" },
  });
  fireEvent.change(screen.getByRole("textbox", { name: "显示名称" }), {
    target: { value: "Vendor Model" },
  });

  // The backend changes the key at the same address after the catalog lookup
  // and before this save: the save conflicts and replays on the new config.
  const openrouterCfg = rec(rec(mocks.onDisk.providers).openrouter);
  mocks.onDisk = {
    ...mocks.onDisk,
    providers: {
      ...rec(mocks.onDisk.providers),
      openrouter: {
        ...openrouterCfg,
        credentials: { ...rec(openrouterCfg.credentials), api_key: "key-b" },
      },
    },
  };
  mocks.revision = 2;
  mocks.llmCredentialRevision = 2;

  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "添加模型" }));
  await waitFor(() =>
    expect(rec(rec(rec(mocks.onDisk.providers).openrouter).llm).models).toEqual([
      { id: "vendor/model", name: "Vendor Model" },
    ]),
  );
  await waitFor(() =>
    expect(rec(rec(rec(mocks.onDisk.providers).openrouter).credentials).api_key).toBe("key-b"),
  );
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
  expect(mocks.recordStep).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});
