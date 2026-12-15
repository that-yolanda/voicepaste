import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ConfigPayload, SettingsData } from "@/settings/bridge";

const mocks = vi.hoisted(() => ({
  getData: vi.fn(),
  saveConfigObject: vi.fn(),
  onWindowFocus: vi.fn(),
}));
vi.mock("@/settings/bridge", () => mocks);

import { SettingsProvider, useSettings } from "@/settings/SettingsProvider";

function Harness() {
  const { loading, error, config, refresh, scheduleSave, replaceConfig } = useSettings();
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
          void replaceConfig((latest) => ({
            ...latest,
            app: { ...(latest.app as Record<string, unknown>), language: "en" },
          }))
        }
      >
        replace language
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
});
