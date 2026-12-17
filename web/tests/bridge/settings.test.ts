import { beforeEach, describe, expect, it, vi } from "vitest";

// --- Mock @tauri-apps/api (use vi.hoisted to avoid hoisting issues) ---
const { mockInvoke, mockListen, mockFocusChanged } = vi.hoisted(() => ({
  mockInvoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(() => Promise.resolve()),
  mockListen: vi.fn(() => Promise.resolve(() => {})),
  mockFocusChanged: vi.fn<(handler: (event: { payload: boolean }) => void) => Promise<() => void>>(
    () => Promise.resolve(() => {}),
  ),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: mockInvoke,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: mockListen,
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ onFocusChanged: mockFocusChanged }),
}));

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import i18next from "i18next";
import en from "@/locales/en.json";
import {
  checkForUpdates,
  deleteHistory,
  deleteLocalAsrModel,
  deleteModel,
  downloadModel,
  downloadUpdate,
  getAccessibilityStatus,
  getData,
  getDownloadedModels,
  getHistoryPage,
  getMicrophoneStatus,
  getModelRegistry,
  getStats,
  listAsrModels,
  listLlmModels,
  loadBuiltinHotwords,
  loadBuiltinPrompts,
  loadHotwords,
  loadPrompts,
  onEvent,
  onModelDownloadProgress,
  onUpdateProgress,
  onWindowFocus,
  openExternalUrl,
  openHelpGuide,
  recordAutoReasoningStep,
  recordHotkey,
  reinitHotkey,
  requestMicrophoneAccess,
  saveConfigObject,
  saveHotwords,
  savePrompts,
  scanDownloadedModels,
  selectSoundFile,
} from "@/settings/bridge";

// recordHotkey is a thin invoke wrapper over the backend keytap recorder
// (hotkey::record_combination owns the capture state machine), so we only
// verify the IPC contract here.

// ---- Basic data methods ----

describe("settings bridge — data methods", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("getData invokes get_settings_data", async () => {
    await getData();
    expect(invoke).toHaveBeenCalledWith("get_settings_data");
  });

  it("saveConfigObject invokes save_config_object with the base revision", async () => {
    await saveConfigObject({ app: { hotkey: "F13" } });
    expect(invoke).toHaveBeenCalledWith("save_config_object", {
      configObject: { app: { hotkey: "F13" } },
      baseRevision: null,
    });
    await saveConfigObject({ app: { hotkey: "F14" } }, 7);
    expect(invoke).toHaveBeenLastCalledWith("save_config_object", {
      configObject: { app: { hotkey: "F14" } },
      baseRevision: 7,
    });
  });

  it("listLlmModels returns the model source metadata without a key", async () => {
    const result = {
      data: [{ id: "vendor/model", reasoning: { mandatory: false } }],
      source: {
        url: "https://openrouter.ai/api/v1",
        credentialRevision: 4,
        configRevision: 9,
      },
    };
    mockInvoke.mockResolvedValueOnce(result);
    await expect(listLlmModels("openrouter")).resolves.toEqual(result);
    expect(invoke).toHaveBeenCalledWith("list_llm_models", { providerId: "openrouter" });
  });

  it("getMicrophoneStatus invokes get_microphone_status", async () => {
    await getMicrophoneStatus();
    expect(invoke).toHaveBeenCalledWith("get_microphone_status");
  });

  it("getAccessibilityStatus invokes get_accessibility_status", async () => {
    await getAccessibilityStatus();
    expect(invoke).toHaveBeenCalledWith("get_accessibility_status");
  });

  it("reinitHotkey invokes reinit_hotkey", async () => {
    await reinitHotkey();
    expect(invoke).toHaveBeenCalledWith("reinit_hotkey");
  });

  it("getStats invokes get_stats", async () => {
    await getStats();
    expect(invoke).toHaveBeenCalledWith("get_stats");
  });

  it("getHistoryPage invokes get_history_page with the requested page size", async () => {
    await getHistoryPage(20);
    expect(invoke).toHaveBeenCalledWith("get_history_page", { limit: 20 });
  });

  it("deleteHistory invokes delete_history", async () => {
    await deleteHistory("12345");
    expect(invoke).toHaveBeenCalledWith("delete_history", { ts: "12345" });
  });

  it("loadPrompts invokes load_prompts", async () => {
    await loadPrompts();
    expect(invoke).toHaveBeenCalledWith("load_prompts");
  });

  it("loadBuiltinPrompts invokes load_builtin_prompts", async () => {
    await loadBuiltinPrompts();
    expect(invoke).toHaveBeenCalledWith("load_builtin_prompts");
  });

  it("savePrompts invokes save_prompts", async () => {
    await savePrompts([{ title: "test" }]);
    expect(invoke).toHaveBeenCalledWith("save_prompts", { prompts: [{ title: "test" }] });
  });

  it("selectSoundFile invokes select_sound_file", async () => {
    await selectSoundFile();
    expect(invoke).toHaveBeenCalledWith("select_sound_file");
  });

  it("checkForUpdates invokes check_for_update", async () => {
    await checkForUpdates();
    expect(invoke).toHaveBeenCalledWith("check_for_update");
  });

  it("downloadUpdate invokes download_and_install_update", async () => {
    await downloadUpdate();
    expect(invoke).toHaveBeenCalledWith("download_and_install_update");
  });

  it("getModelRegistry invokes get_model_registry", async () => {
    await getModelRegistry();
    expect(invoke).toHaveBeenCalledWith("get_model_registry");
  });

  it("getDownloadedModels invokes get_downloaded_models", async () => {
    await getDownloadedModels();
    expect(invoke).toHaveBeenCalledWith("get_downloaded_models");
  });

  it("scanDownloadedModels keeps the models and recovery errors from the scan", async () => {
    mockInvoke.mockResolvedValueOnce({
      models: ["m1"],
      recoveryErrors: [{ modelId: "m1", error: { code: "model.delete_failed" } }],
    });
    await expect(scanDownloadedModels()).resolves.toEqual({
      models: ["m1"],
      recoveryErrors: [{ modelId: "m1", error: { code: "model.delete_failed" } }],
    });
  });

  it("downloadModel invokes download_model with modelId", async () => {
    await downloadModel("test-model");
    expect(invoke).toHaveBeenCalledWith("download_model", { modelId: "test-model" });
  });

  it("deleteModel invokes delete_model with modelId", async () => {
    await deleteModel("test-model");
    expect(invoke).toHaveBeenCalledWith("delete_model", { modelId: "test-model" });
  });

  it("deleteLocalAsrModel invokes delete_local_asr_model with provider and model", async () => {
    await deleteLocalAsrModel("local_asr", "sherpa-model");
    expect(invoke).toHaveBeenCalledWith("delete_local_asr_model", {
      providerId: "local_asr",
      modelId: "sherpa-model",
    });
  });

  it("listAsrModels invokes list_asr_models with providerId", async () => {
    await listAsrModels("openrouter");
    expect(invoke).toHaveBeenCalledWith("list_asr_models", { providerId: "openrouter" });
  });

  it("recordAutoReasoningStep invokes record_auto_reasoning_step, null meaning clear", async () => {
    mockInvoke.mockResolvedValueOnce(true);
    const sent = await recordAutoReasoningStep("qwen", "m1", "vendor/m", null, {
      baseUrl: "https://maas.qianwenaiapi.com/compatible-mode/v1",
      expected: "low",
      revision: 7,
    });
    expect(sent).toBe(true);
    expect(invoke).toHaveBeenLastCalledWith("record_auto_reasoning_step", {
      providerId: "qwen",
      entryId: "m1",
      modelId: "vendor/m",
      step: null,
      baseUrl: "https://maas.qianwenaiapi.com/compatible-mode/v1",
      expected: "low",
      revision: 7,
      fromCatalog: false,
      credentialRevision: null,
    });
  });

  it("recordAutoReasoningStep carries an opaque catalog credential revision", async () => {
    mockInvoke.mockResolvedValueOnce(true);
    const sent = await recordAutoReasoningStep("openrouter", "m1", "vendor/m", "low", {
      baseUrl: "https://openrouter.ai/api/v1",
      revision: 4,
      fromCatalog: true,
      credentialRevision: 12,
    });
    expect(sent).toBe(true);
    expect(invoke).toHaveBeenLastCalledWith("record_auto_reasoning_step", {
      providerId: "openrouter",
      entryId: "m1",
      modelId: "vendor/m",
      step: "low",
      baseUrl: "https://openrouter.ai/api/v1",
      expected: null,
      revision: 4,
      fromCatalog: true,
      credentialRevision: 12,
    });
  });

  it("recordAutoReasoningStep refuses a result without request identity", async () => {
    invoke.mockClear();
    await expect(recordAutoReasoningStep("qwen", "m1", null, "low")).resolves.toBe(false);
    await expect(
      recordAutoReasoningStep("qwen", "m1", null, "low", {
        baseUrl: "https://example.test/v1",
      }),
    ).resolves.toBe(false);
    await expect(
      recordAutoReasoningStep("qwen", "m1", null, "low", {
        baseUrl: " ",
        revision: 3,
      }),
    ).resolves.toBe(false);
    await expect(
      recordAutoReasoningStep("openrouter", "m1", null, "low", {
        baseUrl: "https://openrouter.ai/api/v1",
        revision: 3,
        fromCatalog: true,
      }),
    ).resolves.toBe(false);
    await expect(
      recordAutoReasoningStep("openrouter", "m1", null, "low", {
        baseUrl: "https://openrouter.ai/api/v1",
        revision: 3,
        fromCatalog: true,
        credentialRevision: -1,
      }),
    ).resolves.toBe(false);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("loadHotwords invokes load_hotwords", async () => {
    await loadHotwords();
    expect(invoke).toHaveBeenCalledWith("load_hotwords");
  });

  it("saveHotwords invokes save_hotwords", async () => {
    const data = { active_group: "g1", groups: [] };
    await saveHotwords(data);
    expect(invoke).toHaveBeenCalledWith("save_hotwords", { data });
  });

  it("loadBuiltinHotwords invokes load_builtin_hotwords", async () => {
    await loadBuiltinHotwords();
    expect(invoke).toHaveBeenCalledWith("load_builtin_hotwords");
  });
});

// ---- Event listeners ----

describe("settings bridge — event listeners", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("onEvent returns a cleanup function", () => {
    const cleanup = onEvent(() => {});
    expect(typeof cleanup).toBe("function");
  });

  it("onEvent calls listen with settings:event", () => {
    onEvent(() => {});
    expect(listen).toHaveBeenCalledWith("settings:event", expect.any(Function));
  });

  it("onEvent cleanup calls unlisten", async () => {
    const unlistenFn = vi.fn();
    vi.mocked(listen).mockResolvedValueOnce(unlistenFn as unknown as () => void);
    const cleanup = onEvent(() => {});
    cleanup();
    await vi.waitFor(() => {
      expect(unlistenFn).toHaveBeenCalled();
    });
  });

  it("onUpdateProgress listens to update:progress and update:finished", () => {
    onUpdateProgress(() => {});
    expect(listen).toHaveBeenCalledWith("update:progress", expect.any(Function));
    expect(listen).toHaveBeenCalledWith("update:finished", expect.any(Function));
  });

  it("onModelDownloadProgress calls listen with model:download:progress", () => {
    onModelDownloadProgress(() => {});
    expect(listen).toHaveBeenCalledWith("model:download:progress", expect.any(Function));
  });

  it("onWindowFocus follows the window's focus and stops on cleanup", async () => {
    let changed: ((event: { payload: boolean }) => void) | undefined;
    const unlisten = vi.fn();
    mockFocusChanged.mockImplementationOnce((handler) => {
      changed = handler;
      return Promise.resolve(unlisten);
    });
    const listener = vi.fn();

    const stop = onWindowFocus(listener);
    changed?.({ payload: true });
    changed?.({ payload: false });
    expect(listener.mock.calls).toEqual([[true], [false]]);

    stop();
    await vi.waitFor(() => expect(unlisten).toHaveBeenCalledOnce());
  });
});

// ---- Permission: requestMicrophoneAccess ----

describe("settings bridge — requestMicrophoneAccess", () => {
  it.each([
    "granted",
    "denied",
    "no_device",
    "unavailable",
    "unknown",
  ])("preserves the native %s result without asking the WebView for access", async (status) => {
    mockInvoke.mockResolvedValueOnce({ status, granted: status === "granted" });
    const result = await requestMicrophoneAccess();
    expect(result).toEqual({ status, granted: status === "granted" });
    expect(invoke).toHaveBeenCalledWith("request_microphone_access");
  });

  it("propagates a native request error instead of claiming permission was denied", async () => {
    mockInvoke.mockRejectedValueOnce(new Error("IPC failed"));
    await expect(requestMicrophoneAccess()).rejects.toThrow("IPC failed");
  });
});

// ---- Hotkey recording ----

describe("settings bridge — recordHotkey", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("invokes the backend record_hotkey command with the scope and returns its result", async () => {
    // The backend (keytap) now owns capture, including keys the WebView never
    // sees as DOM events (e.g. Fn/Globe). The bridge is a thin invoke wrapper;
    // the scope decides whether the first-pressed-key rule applies.
    const backendResult = { keys: ["Fn"], displayString: "Fn", hotkey: "Fn" };
    mockInvoke.mockResolvedValueOnce(backendResult);

    const result = await recordHotkey("main");

    expect(invoke).toHaveBeenCalledWith("record_hotkey", { scope: "main" });
    expect(result).toEqual(backendResult);
  });

  it("forwards an empty result when the user cancels (Escape / timeout)", async () => {
    mockInvoke.mockResolvedValueOnce({ keys: [], displayString: "", hotkey: undefined });

    const result = await recordHotkey("prompt");

    expect(result.keys).toEqual([]);
    expect(result.displayString).toBe("");
  });
});

describe("localized help links", () => {
  it.each([
    "zh-CN",
    "en",
  ])("uses the app language (%s) for documentation and preserves anchors", async (language) => {
    const previous = i18next.language;
    try {
      i18next.addResourceBundle("en", "translation", en);
      await i18next.changeLanguage(language);
      const locale = language === "zh-CN" ? "zh" : "en";
      await openHelpGuide();
      expect(invoke).toHaveBeenLastCalledWith("plugin:shell|open", {
        path: `https://voicepaste.dev/${locale}/docs`,
      });
      await openExternalUrl("https://voicepaste.dev/docs/api/volcengine#text-models");
      expect(invoke).toHaveBeenLastCalledWith("plugin:shell|open", {
        path: `https://voicepaste.dev/${locale}/docs/api/volcengine#text-models`,
      });
      await openExternalUrl("https://platform.openai.com/api-keys");
      expect(invoke).toHaveBeenLastCalledWith("plugin:shell|open", {
        path: "https://platform.openai.com/api-keys",
      });
    } finally {
      await i18next.changeLanguage(previous);
    }
  });
});
