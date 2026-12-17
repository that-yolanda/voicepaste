import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ConfigPayload, SettingsData } from "@/settings/bridge";

const mocks = vi.hoisted(() => ({
  getData: vi.fn(),
  saveConfigObject: vi.fn(),
  onWindowFocus: vi.fn(),
  runCommand: vi.fn(),
}));
vi.mock("@/settings/bridge", () => mocks);

import { SettingsProvider, useSettings } from "@/settings/SettingsProvider";

function Harness() {
  const { loading, error, config, refresh, scheduleSave, replaceConfig, runConfigCommand } =
    useSettings();
  return (
    <>
      <p>{loading ? "loading" : error ? "error" : config?.app?.theme}</p>
      <button type="button" onClick={() => void refresh()}>
        retry
      </button>
      <button type="button" onClick={() => void scheduleSave({ app: { theme: "dark" } })}>
        save
      </button>
      <button
        type="button"
        onClick={() => void replaceConfig((latest) => ({ ...latest, llm: { provider: "qwen" } }))}
      >
        replace llm
      </button>
      <button
        type="button"
        onClick={() =>
          void replaceConfig((latest) => {
            const next = { ...latest };
            delete next.providers;
            return next;
          })
        }
      >
        remove providers
      </button>
      <button
        type="button"
        onClick={() =>
          void replaceConfig((latest) => ({
            ...latest,
            app: { ...(latest.app as Record<string, unknown>), language: "en" },
          }))
        }
      >
        replace language
      </button>
      <button
        type="button"
        onClick={() => void runConfigCommand(() => mocks.runCommand()).catch(() => {})}
      >
        run config command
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
        select new model
      </button>
    </>
  );
}
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

describe("settings initialization", () => {
  it("keeps loading visible until configuration arrives", async () => {
    let resolve: (data: SettingsData) => void = () => {};
    mocks.getData.mockImplementation(
      () =>
        new Promise<SettingsData>((done) => {
          resolve = done;
        }),
    );
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    expect(screen.getByText("loading")).toBeInTheDocument();
    await act(async () => resolve({ parsedConfig: { app: { theme: "light" } } }));
    expect(screen.getByText("light")).toBeInTheDocument();
  });

  it("retries a failed initial read and preserves other settings on save", async () => {
    mocks.getData.mockRejectedValueOnce(new Error("IPC unavailable"));
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("error");
    mocks.getData.mockResolvedValue({ parsedConfig: { app: { theme: "light", language: "en" } } });
    fireEvent.click(screen.getByText("retry"));
    await screen.findByText("light");
    mocks.saveConfigObject.mockResolvedValue(undefined);
    fireEvent.click(screen.getByText("save"));
    await waitFor(() =>
      expect(mocks.saveConfigObject).toHaveBeenCalledWith({
        app: { theme: "dark", language: "en" },
      }),
    );
  });
});

describe("config written outside the window", () => {
  it("reloads the config when the window is focused again, not when it loses focus", async () => {
    let focused: (value: boolean) => void = () => {};
    mocks.onWindowFocus.mockImplementation((listener: (value: boolean) => void) => {
      focused = listener;
      return () => {};
    });
    mocks.getData.mockResolvedValue({ parsedConfig: { app: { theme: "light" } } });
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("light");

    // A polish recorded a reasoning step while the user was in another app.
    mocks.getData.mockResolvedValue({ parsedConfig: { app: { theme: "dark" } } });
    await act(async () => focused(false));
    expect(screen.getByText("light")).toBeInTheDocument();
    expect(mocks.getData).toHaveBeenCalledOnce();

    await act(async () => focused(true));
    expect(screen.getByText("dark")).toBeInTheDocument();
    expect(mocks.getData).toHaveBeenCalledTimes(2);
  });
});

describe("whole-config saves", () => {
  it("queues behind the save before it and builds from the config that one loaded", async () => {
    let onDisk: ConfigPayload = { app: { theme: "light" }, llm: { provider: "bytedance" } };
    mocks.getData.mockImplementation(async () => ({ parsedConfig: onDisk }));
    let written: () => void = () => {};
    mocks.saveConfigObject.mockImplementation(async (next) => {
      // The first save is slow: the second is asked for while it is still running.
      if (mocks.saveConfigObject.mock.calls.length === 1)
        await new Promise<void>((resolve) => {
          written = resolve;
        });
      onDisk = next;
    });
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("light");

    fireEvent.click(screen.getByText("replace llm"));
    fireEvent.click(screen.getByText("replace language"));
    await waitFor(() => expect(mocks.saveConfigObject).toHaveBeenCalledOnce());
    // The second save is built when its turn comes, not from the screen as it was.
    expect(mocks.saveConfigObject).toHaveBeenCalledWith({ ...onDisk, llm: { provider: "qwen" } });

    await act(async () => written());
    await waitFor(() => expect(mocks.saveConfigObject).toHaveBeenCalledTimes(2));
    expect(mocks.saveConfigObject).toHaveBeenLastCalledWith({
      app: { theme: "light", language: "en" },
      llm: { provider: "qwen" },
    });
  });

  it("an earlier refresh cannot put a provider back after a save removed it", async () => {
    let focused: (value: boolean) => void = () => {};
    mocks.onWindowFocus.mockImplementation((listener: (value: boolean) => void) => {
      focused = listener;
      return () => {};
    });
    const oldSnapshot: SettingsData = {
      parsedConfig: { app: { theme: "light" }, providers: { qwen: { api_key: "old" } } },
    };
    let onDisk: ConfigPayload = {
      app: { theme: "light" },
      providers: { qwen: { api_key: "old" } },
    };
    let call = 0;
    let releaseRefresh: (data: SettingsData) => void = () => {};
    mocks.getData.mockImplementation(async () => {
      call += 1;
      if (call === 2) {
        return await new Promise<SettingsData>((resolve) => {
          releaseRefresh = resolve;
        });
      }
      return { parsedConfig: onDisk };
    });
    mocks.saveConfigObject.mockImplementation(async (next: ConfigPayload) => {
      onDisk = next;
    });
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("light");

    // A focus refresh read the old config and has not answered yet.
    act(() => focused(true));
    await waitFor(() => expect(mocks.getData).toHaveBeenCalledTimes(2));

    fireEvent.click(screen.getByText("remove providers"));
    await waitFor(() =>
      expect(mocks.saveConfigObject).toHaveBeenCalledWith({ app: { theme: "light" } }),
    );
    await waitFor(() => expect(mocks.getData).toHaveBeenCalledTimes(4));

    // The old read answers after the save's own reload completed.
    await act(async () => releaseRefresh(oldSnapshot));
    expect(onDisk).toEqual({ app: { theme: "light" } });

    // The next ordinary edit is built from the saved config, not the stale read.
    fireEvent.click(screen.getByText("save"));
    await waitFor(() =>
      expect(mocks.saveConfigObject).toHaveBeenLastCalledWith({ app: { theme: "dark" } }),
    );
    expect(mocks.saveConfigObject).toHaveBeenLastCalledWith({ app: { theme: "dark" } });
  });

  it("queues a backend config command with whole-config saves and rereads between them", async () => {
    let onDisk: ConfigPayload = {
      app: { theme: "light" },
      providers: { qwen: { asr: { models: [{ id: "m1" }] } } },
      active: { asr: { provider: "qwen", model_id: "m1" }, llm: null },
    };
    let releaseSave: () => void = () => {};
    let holdSave = false;
    mocks.getData.mockImplementation(async () => ({
      parsedConfig: JSON.parse(JSON.stringify(onDisk)),
    }));
    mocks.saveConfigObject.mockImplementation(async (next: ConfigPayload) => {
      if (holdSave) {
        holdSave = false;
        await new Promise<void>((resolve) => {
          releaseSave = resolve;
        });
      }
      onDisk = JSON.parse(JSON.stringify(next));
    });
    mocks.runCommand.mockImplementation(async () => {
      const { providers: _providers, ...rest } = onDisk;
      onDisk = {
        ...rest,
        app: { ...(rest.app as Record<string, unknown>) },
        active: { asr: null, llm: null },
      };
    });
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("light");

    // Delete first, then save a normal setting: the save is built after the reread.
    fireEvent.click(screen.getByText("run config command"));
    fireEvent.click(screen.getByText("save"));
    await waitFor(() =>
      expect(mocks.saveConfigObject).toHaveBeenLastCalledWith({
        app: { theme: "dark" },
        active: { asr: null, llm: null },
      }),
    );
    expect(mocks.runCommand).toHaveBeenCalledOnce();

    // Save first while a delete is queued behind it; the delete keeps the saved theme.
    onDisk = {
      app: { theme: "light" },
      providers: { qwen: { asr: { models: [{ id: "m1" }] } } },
      active: { asr: { provider: "qwen", model_id: "m1" }, llm: null },
    };
    mocks.saveConfigObject.mockClear();
    mocks.runCommand.mockClear();
    holdSave = true;
    fireEvent.click(screen.getByText("save"));
    await waitFor(() => expect(mocks.saveConfigObject).toHaveBeenCalledOnce());
    fireEvent.click(screen.getByText("run config command"));
    expect(mocks.runCommand).not.toHaveBeenCalled();
    releaseSave();
    await waitFor(() => expect(mocks.runCommand).toHaveBeenCalledOnce());
    await waitFor(() => expect(mocks.saveConfigObject).toHaveBeenCalledTimes(1));
    expect(onDisk).toEqual({
      app: { theme: "dark" },
      active: { asr: null, llm: null },
    });
  });

  it("does not submit the old whole config when the reread after a command fails", async () => {
    let onDisk: ConfigPayload = {
      app: { theme: "light" },
      providers: { qwen: { asr: { models: [{ id: "m1" }] } } },
      active: { asr: { provider: "qwen", model_id: "m1" }, llm: null },
    };
    mocks.getData.mockImplementation(async () => ({
      parsedConfig: JSON.parse(JSON.stringify(onDisk)),
    }));
    mocks.saveConfigObject.mockImplementation(async (next: ConfigPayload) => {
      onDisk = JSON.parse(JSON.stringify(next));
    });
    mocks.runCommand.mockImplementation(async () => {
      const { providers: _providers, ...rest } = onDisk;
      onDisk = {
        ...rest,
        app: { ...(rest.app as Record<string, unknown>) },
        active: { asr: null, llm: null },
      };
    });
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("light");

    // The command succeeds, but its reread fails.
    mocks.getData.mockRejectedValueOnce(new Error("read failed"));
    fireEvent.click(screen.getByText("run config command"));
    await waitFor(() => expect(mocks.runCommand).toHaveBeenCalledOnce());

    // The next save must not build from the pre-command snapshot.
    fireEvent.click(screen.getByText("save"));
    await waitFor(() => expect(mocks.getData).toHaveBeenCalledTimes(5));
    await waitFor(() =>
      expect(mocks.saveConfigObject).toHaveBeenLastCalledWith({
        app: { theme: "dark" },
        active: { asr: null, llm: null },
      }),
    );
    expect(onDisk).toEqual({
      app: { theme: "dark" },
      active: { asr: null, llm: null },
    });
  });

  it("replays a whole-config save on the fresh config when the backend changed first", async () => {
    let onDisk: ConfigPayload = {
      app: { theme: "light" },
      providers: { openrouter: { asr: { models: [{ id: "old-model" }] } } },
      active: { asr: { provider: "openrouter", model_id: "old-model" }, llm: null },
    };
    let revision = 1;
    mocks.getData.mockImplementation(async () => ({
      parsedConfig: JSON.parse(JSON.stringify(onDisk)),
      runtime: { configRevision: revision },
    }));
    mocks.saveConfigObject.mockImplementation(
      async (next: ConfigPayload, baseRevision?: number) => {
        if (baseRevision !== revision) {
          return {
            ok: false,
            conflict: true,
            parsedConfig: JSON.parse(JSON.stringify(onDisk)),
            runtime: { configRevision: revision },
          };
        }
        onDisk = JSON.parse(JSON.stringify(next));
        revision += 1;
        return {
          ok: true,
          parsedConfig: JSON.parse(JSON.stringify(onDisk)),
          runtime: { configRevision: revision },
        };
      },
    );
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("light");

    // Backend cleared the selection in the background; the window has not been told yet.
    onDisk = { ...onDisk, active: { asr: null, llm: null } };
    revision = 2;
    fireEvent.click(screen.getByText("save"));

    await waitFor(() =>
      expect(onDisk).toEqual({
        app: { theme: "dark" },
        providers: { openrouter: { asr: { models: [{ id: "old-model" }] } } },
        active: { asr: null, llm: null },
      }),
    );
    expect(mocks.saveConfigObject).toHaveBeenCalledTimes(2);
    expect(mocks.saveConfigObject).toHaveBeenNthCalledWith(
      2,
      {
        app: { theme: "dark" },
        providers: { openrouter: { asr: { models: [{ id: "old-model" }] } } },
        active: { asr: null, llm: null },
      },
      2,
    );
  });

  it("keeps an explicit new selection when an older save conflicts", async () => {
    let onDisk: ConfigPayload = {
      app: { theme: "light" },
      providers: { openrouter: { asr: { models: [{ id: "old-model" }] } } },
      active: { asr: { provider: "openrouter", model_id: "old-model" }, llm: null },
    };
    let revision = 1;
    mocks.getData.mockImplementation(async () => ({
      parsedConfig: JSON.parse(JSON.stringify(onDisk)),
      runtime: { configRevision: revision },
    }));
    mocks.saveConfigObject.mockImplementation(
      async (next: ConfigPayload, baseRevision?: number) => {
        if (baseRevision !== revision) {
          return {
            ok: false,
            conflict: true,
            parsedConfig: JSON.parse(JSON.stringify(onDisk)),
            runtime: { configRevision: revision },
          };
        }
        onDisk = JSON.parse(JSON.stringify(next));
        revision += 1;
        return {
          ok: true,
          parsedConfig: JSON.parse(JSON.stringify(onDisk)),
          runtime: { configRevision: revision },
        };
      },
    );
    render(
      <SettingsProvider>
        <Harness />
      </SettingsProvider>,
    );
    await screen.findByText("light");
    onDisk = { ...onDisk, active: { asr: null, llm: null } };
    revision = 2;

    fireEvent.click(screen.getByText("select new model"));
    await waitFor(() =>
      expect(onDisk).toEqual({
        app: { theme: "light" },
        providers: { openrouter: { asr: { models: [{ id: "old-model" }] } } },
        active: { asr: { provider: "openrouter", model_id: "new-model" }, llm: null },
      }),
    );
  });
});
