import { useState } from "react";
import Toggle from "./Toggle";
import ShortcutRecorder from "./ShortcutRecorder";
import type { Trigger } from "./shortcuts";

export interface TabSettings {
  shortcut: Trigger;
  defaultPeer: string | null;
  effect: boolean;
  sound: boolean;
  volume: number;
  receive: boolean;
  ask: "never" | "disconnected" | "always";
  fallback: boolean;
  textShortcut: Trigger;
  textDefaultPeer: string | null;
  receiveText: boolean;
}

const row = "flex items-center justify-between gap-2 text-body-md cursor-pointer";
const field =
  "shrink-0 rounded bg-dark-surface-container-high border border-dark-outline-variant text-body-sm text-dark-on-surface py-1 pl-2";

export default function TabSendSettings({
  value,
  peers,
  watch,
  mac,
  onChange,
  onSaved,
}: {
  value: TabSettings;
  peers: { id: string; name: string; paired: boolean }[];
  /** Changes with the switching shortcuts, to check for clashes again. */
  watch: string;
  mac: boolean;
  onChange: (next: TabSettings) => void;
  onSaved: (snapshot: never) => void;
}) {
  const [volume, setVolume] = useState<number | null>(null);
  const set = (patch: Partial<TabSettings>) => onChange({ ...value, ...patch });

  const saveVolume = () => {
    if (volume === null) return;
    set({ volume });
    setVolume(null);
  };

  return (
    <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5">
      <h2 className="text-label-md text-dark-on-surface-variant">Send Tabs and Text</h2>
      <ShortcutRecorder
        slot="tab"
        label="Tab shortcut"
        value={value.shortcut}
        mac={mac}
        watch={watch + JSON.stringify(value.textShortcut)}
        onSaved={onSaved}
      />
      <label className={row}>
        <span>Send tabs to</span>
        <select
          value={value.defaultPeer ?? ""}
          onChange={(e) => set({ defaultPeer: e.target.value || null })}
          className={`${field} pr-7 max-w-44`}
        >
          <option value="">Ask every time</option>
          {peers
            .filter((p) => p.paired)
            .map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
        </select>
      </label>
      <label className={row}>
        <span>Wind effect</span>
        <Toggle checked={value.effect} onChange={(effect) => set({ effect })} />
      </label>
      <label className={row}>
        <span>Wind sound</span>
        <Toggle checked={value.sound} onChange={(sound) => set({ sound })} />
      </label>
      <label className={row}>
        <span>Sound volume</span>
        <span className="flex items-center gap-2">
          <input
            type="range"
            min={0}
            max={100}
            step={10}
            value={volume ?? value.volume}
            disabled={!value.sound}
            aria-valuetext={`${volume ?? value.volume}%`}
            onChange={(e) => setVolume(Number(e.target.value))}
            onPointerUp={saveVolume}
            onKeyUp={saveVolume}
            className="w-28 accent-dark-primary-container cursor-pointer disabled:opacity-40"
          />
          <span className="w-9 text-right text-body-sm tabular-nums">{volume ?? value.volume}%</span>
        </span>
      </label>
      <label className={row}>
        <span>Receive tabs from paired devices</span>
        <Toggle checked={value.receive} onChange={(receive) => set({ receive })} />
      </label>
      <label className={row}>
        <span>Ask before opening</span>
        <select
          value={value.ask}
          disabled={!value.receive}
          onChange={(e) => set({ ask: e.target.value as TabSettings["ask"] })}
          className={`${field} pr-7 disabled:opacity-40`}
        >
          <option value="never">Never</option>
          <option value="disconnected">When not connected</option>
          <option value="always">Always</option>
        </select>
      </label>
      <label className={row}>
        <span className="flex flex-col">
          <span>Use default browser</span>
          <span className="text-body-sm text-dark-outline">If the sender’s browser is missing</span>
        </span>
        <Toggle checked={value.fallback} onChange={(fallback) => set({ fallback })} />
      </label>
      <ShortcutRecorder
        slot="text"
        label="Text shortcut"
        value={value.textShortcut}
        mac={mac}
        watch={watch + JSON.stringify(value.shortcut)}
        onSaved={onSaved}
      />
      <label className={row}>
        <span>Preselect for text</span>
        <select
          value={value.textDefaultPeer ?? ""}
          onChange={(e) => set({ textDefaultPeer: e.target.value || null })}
          className={`${field} pr-7 max-w-44`}
        >
          <option value="">First one online</option>
          {peers
            .filter((p) => p.paired)
            .map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
        </select>
      </label>
      <label className={row}>
        <span>Receive text from paired devices</span>
        <Toggle checked={value.receiveText} onChange={(receiveText) => set({ receiveText })} />
      </label>
    </section>
  );
}
