import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Download, LoaderCircle } from "lucide-react";

export interface UpdateStatus {
  current: string;
  stage: "idle" | "checking" | "upToDate" | "available" | "downloading" | "ready" | "failed";
  version: string | null;
  notes: string | null;
  message: string | null;
}

export function useUpdateStatus() {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  useEffect(() => {
    const sync = () => {
      invoke<UpdateStatus>("get_update_status")
        .then(setStatus)
        .catch(() => {});
    };
    sync();
    const timer = setInterval(sync, 1500);
    return () => clearInterval(timer);
  }, []);
  return status;
}

export function describeUpdate(s: UpdateStatus): string {
  switch (s.stage) {
    case "checking":
      return "Checking for updates…";
    case "upToDate":
      return "You have the latest version.";
    case "available":
      return `Version ${s.version} is available.`;
    case "downloading":
      return `Downloading version ${s.version}…`;
    case "ready":
      return s.message ?? `Version ${s.version} is ready. Restart to finish.`;
    case "failed":
      return s.message ?? "The update failed.";
    default:
      return "";
  }
}

/** The update prompt. "Later" hides it until the next version. */
export default function UpdateBanner({ status }: { status: UpdateStatus | null }) {
  const [later, setLater] = useState<string | null>(null);
  if (!status || status.stage === "idle") return null;
  const key = `${status.stage}:${status.version}`;
  if (later === key) return null;
  const action = { available: "Update", ready: "Restart now" }[status.stage as "available" | "ready"];
  const busy = status.stage === "checking" || status.stage === "downloading";
  const Icon = busy ? LoaderCircle : Download;

  return (
    <section
      role="status"
      className="rounded-md border border-dark-primary-container bg-dark-surface-container p-3 flex flex-col gap-2"
    >
      <p className="flex items-center gap-2 text-body-md text-dark-on-surface">
        <Icon className={`w-4 h-4 shrink-0 ${busy ? "animate-spin" : ""}`} aria-hidden="true" />
        {describeUpdate(status)}
      </p>
      {action && status.notes && (
        <p className="max-h-24 overflow-y-auto whitespace-pre-wrap text-body-sm text-dark-on-surface-variant">
          {status.notes}
        </p>
      )}
      {!busy && (
        <div className="flex justify-end gap-2">
          <button
            type="button"
            onClick={() => setLater(key)}
            className="px-3 py-1 rounded border border-dark-outline-variant text-label-sm"
          >
            {action ? "Later" : "OK"}
          </button>
          {action && (
            <button
              type="button"
              onClick={() => invoke("install_update").catch(() => {})}
              className="px-3 py-1 rounded bg-dark-primary-container text-dark-on-primary-container text-label-sm"
            >
              {action}
            </button>
          )}
        </div>
      )}
    </section>
  );
}
