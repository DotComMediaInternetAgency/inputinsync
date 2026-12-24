import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertTriangle } from "lucide-react";
import Toggle from "./Toggle";

interface LoginItem {
  status: "on" | "off" | "needsApproval";
  error: string | null;
}

/** Launch at login as the system has it, which can change outside the app. */
function useLoginItem() {
  const [item, setItem] = useState<LoginItem | null>(null);
  useEffect(() => {
    const sync = () => {
      invoke<LoginItem>("get_login_item")
        .then(setItem)
        .catch(() => {});
    };
    sync();
    const timer = setInterval(sync, 2000);
    return () => clearInterval(timer);
  }, []);
  const change = (enabled: boolean) => {
    invoke<LoginItem>("set_launch_at_login", { enabled })
      .then(setItem)
      .catch((error) => setItem((old) => ({ status: old?.status ?? "off", error: String(error) })));
  };
  return { item, change };
}

const openLoginItems = () => invoke("open_login_items").catch(() => {});

/** The row in Settings, with what went wrong and how to fix it. */
export function LoginItemSetting() {
  const { item, change } = useLoginItem();
  const needsApproval = item?.status === "needsApproval";
  return (
    <div className="flex flex-col gap-1.5">
      <label className="flex items-center justify-between text-body-md cursor-pointer">
        <span>Launch at login</span>
        <Toggle checked={item?.status === "on"} onChange={change} />
      </label>
      {(needsApproval || item?.error) && (
        <div
          role="status"
          className="flex items-center justify-between gap-2 rounded bg-warning-container border border-warning/40 px-2.5 py-1.5 text-body-sm text-on-warning-container"
        >
          <span className="flex items-center gap-2 min-w-0">
            <AlertTriangle className="w-3.5 h-3.5 text-warning shrink-0" aria-hidden="true" />
            <span className="break-words min-w-0">
              {needsApproval
                ? "Turned off in System Settings. Allow InputInSync in Login Items."
                : `Could not change this: ${item?.error}`}
            </span>
          </span>
          {needsApproval && (
            <button
              type="button"
              onClick={openLoginItems}
              className="shrink-0 px-2.5 py-1 rounded bg-warning text-on-warning text-label-sm hover:opacity-90"
            >
              Open Login Items
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** The short form in the main window's footer; Settings has the details. */
export function LoginItemToggle() {
  const { item, change } = useLoginItem();
  const problem = item?.status === "needsApproval" || item?.error;
  return (
    <span className="inline-flex items-center gap-1.5">
      <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
        <Toggle checked={item?.status === "on"} onChange={change} />
        <span className="text-body-sm text-dark-on-surface">Launch at login</span>
      </label>
      {problem && (
        <button
          type="button"
          onClick={() => invoke("open_settings").catch(() => {})}
          aria-label="Launch at login needs attention. Open Settings"
          title="Needs attention. Open Settings"
          className="p-0.5 rounded text-warning"
        >
          <AlertTriangle className="w-3.5 h-3.5" aria-hidden="true" />
        </button>
      )}
    </span>
  );
}
