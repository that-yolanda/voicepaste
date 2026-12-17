import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import {
  type ConfigPayload,
  getData,
  onWindowFocus,
  type SaveConfigResult,
  type SettingsData,
  saveConfigObject,
} from "@/settings/bridge";
import { clonePlain } from "@/settings/lib/clone";
import type { ParsedConfig } from "@/settings/types/config";

interface SettingsContextValue {
  settings: SettingsData | null;
  config: ParsedConfig | null;
  loading: boolean;
  error: boolean;
  scheduleSave: (updates: Partial<ConfigPayload>) => Promise<SaveConfigResult>;
  /**
   * Saves the whole config as `build` makes it from the latest loaded one, for
   * a change a merge cannot say, such as a removal.
   */
  replaceConfig: (build: (latest: ConfigPayload) => ConfigPayload) => Promise<SaveConfigResult>;
  /** Runs a backend command that changes the config, in the same queue as saves. */
  runConfigCommand: (command: () => Promise<void>) => Promise<void>;
  refresh: () => Promise<void>;
}

const SettingsContext = createContext<SettingsContextValue | null>(null);

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

function cloneConfigValue<T>(value: T): T {
  if (isPlainObject(value) || Array.isArray(value)) return clonePlain(value);
  return value;
}

function mergeConfig<T extends Record<string, unknown>>(base: T, patch: Partial<T>): T {
  const next = clonePlain(base || ({} as T)) as Record<string, unknown>;
  for (const [key, value] of Object.entries(patch)) {
    if (isPlainObject(value) && isPlainObject(next[key])) {
      next[key] = mergeConfig(next[key] as Record<string, unknown>, value);
    } else {
      next[key] = cloneConfigValue(value);
    }
  }
  return next as T;
}

export function useSettings(): SettingsContextValue {
  const ctx = useContext(SettingsContext);
  if (!ctx) throw new Error("useSettings must be used within SettingsProvider");
  return ctx;
}

export function SettingsProvider({ children }: { children: React.ReactNode }) {
  const [settings, setSettings] = useState<SettingsData | null>(null);
  const [config, setConfig] = useState<ParsedConfig | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const configRef = useRef<ConfigPayload | null>(null);
  // Saves run one at a time, and each is built from the config the one before
  // it loaded. Two edits made in quick succession would otherwise both be
  // built from the same screen, and the later save would drop the earlier edit.
  const saveChainRef = useRef<Promise<void>>(Promise.resolve());
  // A read that began before a completed save must not put the pre-save
  // snapshot back into configRef, or the next edit would build on it and
  // restore what was deleted. Reads also apply in request order.
  const loadSeqRef = useRef(0);
  const appliedLoadRef = useRef(0);
  const saveEpochRef = useRef(0);
  // True after a backend write until a reload has read the resulting config.
  // A save must never build from configRef while this is true.
  const configStaleRef = useRef(true);
  // The backend write revision the loaded config belongs to. A save sends it
  // so a backend clear that landed in between is detected and replayed.
  const configRevisionRef = useRef<number | undefined>(undefined);

  const load = useCallback(async () => {
    const seq = ++loadSeqRef.current;
    const epoch = saveEpochRef.current;
    const stale = () => seq < appliedLoadRef.current || saveEpochRef.current !== epoch;
    try {
      setError(false);
      const data = await getData();
      if (stale()) return;
      appliedLoadRef.current = seq;
      const parsed = (data.parsedConfig || {}) as ConfigPayload;
      setSettings(data);
      setConfig(parsed as ParsedConfig);
      configRef.current = parsed;
      const revision = (data.runtime as Record<string, unknown> | undefined)?.configRevision;
      configRevisionRef.current = typeof revision === "number" ? revision : undefined;
      configStaleRef.current = false;
    } catch (cause) {
      if (!stale()) {
        setError(true);
        configStaleRef.current = true;
      }
      throw cause;
    } finally {
      if (!stale()) setLoading(false);
    }
  }, []);

  const refresh = useCallback(async () => {
    // Only the initial read needs a full-page skeleton; refresh in place afterward.
    if (configRef.current === null) setLoading(true);
    await load().catch(() => {});
  }, [load]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // The backend writes the config while this window is in the background too,
  // as when a polish records a reasoning step: pick that up when the user returns.
  useEffect(
    () =>
      onWindowFocus((focused) => {
        if (focused) void refresh();
      }),
    [refresh],
  );

  const queueConfigWrite = useCallback(
    <T,>(write: () => Promise<T>): Promise<T> => {
      const pending = saveChainRef.current.then(async () => {
        // A previous write whose reload failed left configRef stale: read the
        // backend's current config before building anything else on it.
        if (configStaleRef.current) await load();
        const result = await write();
        saveEpochRef.current += 1;
        configStaleRef.current = true;
        await load();
        return result;
      });
      // A write that failed must not hold back the ones queued behind it.
      saveChainRef.current = pending.then(
        () => undefined,
        () => undefined,
      );
      return pending;
    },
    [load],
  );

  const replaceConfig = useCallback(
    (build: (latest: ConfigPayload) => ConfigPayload) =>
      queueConfigWrite(async () => {
        // A backend without write revisions (or a read without one) gets a
        // fresh read before building, so it still saves on top of current data.
        if (configRevisionRef.current === undefined) await load();
        const save = () => {
          const revision = configRevisionRef.current;
          const config = build(configRef.current ?? {});
          return revision === undefined
            ? saveConfigObject(config)
            : saveConfigObject(config, revision);
        };
        let result = await save();
        for (let attempt = 0; result?.conflict && attempt < 5; attempt += 1) {
          await load();
          result = await save();
        }
        if (result?.conflict) throw new Error("configuration changed while saving");
        return result;
      }),
    [queueConfigWrite, load],
  );

  const runConfigCommand = useCallback(
    (command: () => Promise<void>) => queueConfigWrite(command),
    [queueConfigWrite],
  );

  const scheduleSave = useCallback(
    (updates: Partial<ConfigPayload>) => replaceConfig((latest) => mergeConfig(latest, updates)),
    [replaceConfig],
  );

  return (
    <SettingsContext
      value={{
        settings,
        config,
        loading,
        error,
        scheduleSave,
        replaceConfig,
        runConfigCommand,
        refresh,
      }}
    >
      {children}
    </SettingsContext>
  );
}
