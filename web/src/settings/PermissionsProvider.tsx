import { createContext, type ReactNode, useCallback, useContext, useRef, useState } from "react";
import {
  getAccessibilityStatus,
  getMicrophoneStatus,
  reinitHotkey,
  requestMicrophoneAccess,
} from "@/settings/bridge";
import { useSettings } from "@/settings/SettingsProvider";

type Permission = "microphone" | "accessibility";
type PermissionStatuses = Partial<Record<Permission, string>>;

interface PermissionsContextValue {
  statuses: PermissionStatuses;
  refreshPermission: (permission: Permission, userRequested?: boolean) => Promise<void>;
  refreshPermissions: () => void;
}

const PermissionsContext = createContext<PermissionsContextValue | null>(null);

export function usePermissions() {
  const context = useContext(PermissionsContext);
  if (!context) throw new Error("usePermissions must be used within PermissionsProvider");
  return context;
}

export function PermissionsProvider({ children }: { children: ReactNode }) {
  const { settings } = useSettings();
  const platform = settings?.runtime?.platform;
  const [statuses, setStatuses] = useState<PermissionStatuses>({});
  const lastStatuses = useRef<PermissionStatuses>({});
  const pending = useRef<Partial<Record<Permission, Promise<void>>>>({});

  const refreshPermission = useCallback((permission: Permission, userRequested = false) => {
    const current = pending.current[permission];
    if (!userRequested && current) return current;

    const read = async () => {
      if (permission === "accessibility") return getAccessibilityStatus();
      return userRequested ? requestMicrophoneAccess() : getMicrophoneStatus();
    };
    const applyStatus = (status: string) => {
      const previous = lastStatuses.current[permission];
      if (previous === status) return;
      lastStatuses.current = { ...lastStatuses.current, [permission]: status };
      setStatuses(lastStatuses.current);
      if (permission === "accessibility" && status === "granted") {
        // Failure to restart a listener does not revoke an OS permission.
        void reinitHotkey().catch(() => {});
      }
    };
    const request = read()
      .then(
        ({ status }) => {
          if (pending.current[permission] === request) applyStatus(status);
        },
        () => {
          if (
            pending.current[permission] === request &&
            (userRequested || lastStatuses.current[permission] === undefined)
          ) {
            applyStatus("unknown");
          }
        },
      )
      .finally(() => {
        if (pending.current[permission] === request) delete pending.current[permission];
      });
    // An explicit check or authorization supersedes an older background read.
    pending.current[permission] = request;
    return request;
  }, []);

  const refreshPermissions = useCallback(() => {
    void refreshPermission("microphone");
    if (platform === "macos") void refreshPermission("accessibility");
  }, [platform, refreshPermission]);

  return (
    <PermissionsContext value={{ statuses, refreshPermission, refreshPermissions }}>
      {children}
    </PermissionsContext>
  );
}
