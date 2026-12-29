import { X } from "lucide-react";
import Toggle from "./Toggle";

export interface PhoneState {
  phoneRemote: boolean;
  keepAwake: boolean;
  remotes: { id: string; name: string }[];
  connectedRemotes: string[];
  phoneAddresses: string[];
  tailscaleAddress: string;
}

const CARD = "rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5";

/** The Android remote: who may connect, and where the app finds this computer. */
export default function PhoneSettings({
  state,
  onAllow,
  onKeepAwake,
  onRemove,
}: {
  state: PhoneState;
  onAllow: (on: boolean) => void;
  onKeepAwake: (on: boolean) => void;
  onRemove: (remoteId: string) => void;
}) {
  return (
    <>
      <section className={CARD}>
        <h2 className="text-label-md text-dark-on-surface-variant">Android app</h2>
        <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
          <span className="flex flex-col">
            <span>Allow phones to connect</span>
            <span className="text-body-sm text-dark-outline">
              A phone is approved once, then has full control until you remove it
            </span>
          </span>
          <Toggle checked={state.phoneRemote} onChange={onAllow} />
        </label>
        <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
          <span className="flex flex-col">
            <span>Stay awake while connected</span>
            <span className="text-body-sm text-dark-outline">
              No sleep, screen saver or idle lock while a phone or the web remote is connected
            </span>
          </span>
          <Toggle checked={state.keepAwake} onChange={onKeepAwake} />
        </label>
      </section>

      <section className={CARD}>
        <h2 className="text-label-md text-dark-on-surface-variant">Paired phones</h2>
        {state.remotes.length === 0 && (
          <p className="text-body-sm text-dark-outline">
            None yet. Open InputInSync on your phone, tap Connect, then press Approve here.
          </p>
        )}
        {state.remotes.map((phone) => {
          const connected = state.connectedRemotes.includes(phone.id);
          return (
            <div key={phone.id} className="flex items-center justify-between gap-2">
              <div className="min-w-0">
                <div className="text-body-md truncate">{phone.name}</div>
                <div className={`text-body-sm ${connected ? "text-success" : "text-dark-outline"}`}>
                  {connected ? "Connected" : "Not connected"}
                </div>
              </div>
              <button
                type="button"
                onClick={() => onRemove(phone.id)}
                title="Remove phone"
                aria-label={`Remove ${phone.name}`}
                className="inline-flex items-center justify-center w-7 h-7 shrink-0 rounded border border-dark-outline-variant text-dark-on-surface-variant hover:text-dark-on-surface"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          );
        })}
      </section>

      <section className={CARD}>
        <h2 className="text-label-md text-dark-on-surface-variant">Where the phone finds this computer</h2>
        {state.phoneAddresses.map((address) => (
          <code key={address} className="text-mono-sm font-mono select-text break-all">
            {address.replace(/:7445$/, "")}
          </code>
        ))}
        <p className="text-body-sm text-dark-outline">
          The app learns these by itself and switches between them.{" "}
          {state.tailscaleAddress
            ? "Away from home, keep Tailscale on here and on the phone."
            : "To connect away from home, install Tailscale here and on the phone."}
        </p>
      </section>
    </>
  );
}
