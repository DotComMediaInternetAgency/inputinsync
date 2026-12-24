import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import Toggle from "./Toggle";
import { describeTrigger } from "./shortcuts";

interface Combo {
  hidUsage: number;
  modifiers: number;
}

interface KeyboardOptions {
  commandTapOpensStart: boolean;
  sendAppInput: boolean;
  localShortcuts: Combo[];
}

export interface KeyboardPeer {
  id: string;
  name: string;
  os: string;
  paired: boolean;
  shareOnly: boolean;
  /** Physical modifier to the one the peer receives, as HID usages. */
  keyMap: Record<string, number> | null;
  keyboard: KeyboardOptions;
}

// HID usages of the mappable modifiers, left then right.
const SIDES = [
  { side: "Left", keys: [0xe0, 0xe2, 0xe3] },
  { side: "Right", keys: [0xe4, 0xe6, 0xe7] },
];
const ALL = SIDES.flatMap((s) => s.keys);

const names = (os: string) =>
  os === "macos" ? ["Control", "Option", "Command"] : ["Ctrl", "Alt", "Windows"];

// Mirrors `translate_key` in the core: Ctrl and Cmd/Win swap between systems.
const SWAPPED: Record<number, number> = { 0xe0: 0xe3, 0xe3: 0xe0, 0xe4: 0xe7, 0xe7: 0xe4 };

const describe = (combo: Combo) =>
  describeTrigger(
    { kind: "key_combo", hid_usage: combo.hidUsage, modifiers: combo.modifiers, double_tap: false },
    true
  );

/** The shortcuts that stay on this Mac, with a button to record another. */
function LocalShortcuts({
  shortcuts,
  onChange,
}: {
  shortcuts: Combo[];
  onChange: (shortcuts: Combo[]) => void;
}) {
  const [recording, setRecording] = useState(false);
  // The core reads the keys, ahead of an app that has registered them.
  const record = () => {
    setRecording(true);
    invoke<Combo | null>("record_combo")
      .then((combo) => {
        if (!combo) return;
        const same = (c: Combo) =>
          c.hidUsage === combo.hidUsage && c.modifiers === combo.modifiers;
        if (!shortcuts.some(same)) onChange([...shortcuts, combo]);
      })
      .catch(() => {})
      .finally(() => setRecording(false));
  };

  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between gap-2 text-body-md">
        <span>Shortcuts kept on this Mac</span>
        <button type="button" onClick={record} disabled={recording} className={select}>
          {recording ? "Press keys… (Esc cancels)" : "Record"}
        </button>
      </div>
      {shortcuts.map((combo) => (
        <div
          key={`${combo.modifiers}-${combo.hidUsage}`}
          className="flex items-center justify-end gap-2 text-body-sm"
        >
          <span className="font-mono">{describe(combo)}</span>
          <button
            type="button"
            onClick={() => onChange(shortcuts.filter((c) => c !== combo))}
            aria-label={`Remove ${describe(combo)}`}
            className="text-dark-outline hover:text-dark-on-surface"
          >
            Remove
          </button>
        </div>
      ))}
    </div>
  );
}

const select =
  "shrink-0 rounded bg-dark-surface-container-high border border-dark-outline-variant text-body-sm text-dark-on-surface py-1 pl-2 pr-7";

/** Which modifier keys each computer receives while this one controls it. */
export default function KeyboardSettings({
  peers,
  hostOs,
  onSaved,
}: {
  peers: KeyboardPeer[];
  hostOs: string;
  onSaved: (hub: unknown) => void;
}) {
  const targets = peers.filter((p) => p.paired && !p.shareOnly);

  const saveOptions = (peer: KeyboardPeer, change: Partial<KeyboardOptions>) => {
    invoke("set_keyboard_options", { peerId: peer.id, options: { ...peer.keyboard, ...change } })
      .then(onSaved)
      .catch(() => {});
  };

  const save = (peerId: string, map: Record<string, number> | null) => {
    invoke("set_key_map", { peerId, map })
      .then(onSaved)
      .catch(() => {});
  };

  return (
    <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5">
      <h2 className="text-label-md text-dark-on-surface-variant">Keyboard</h2>
      <p className="text-body-sm text-dark-outline">
        Applies while this computer controls another one, from the next switch.
      </p>
      {targets.length === 0 && (
        <p className="text-body-sm text-dark-outline">Pair a computer to choose its modifier keys.</p>
      )}
      {targets.map((peer) => {
        const crossOs = peer.os !== hostOs;
        const standard = (key: number) => (crossOs ? (SWAPPED[key] ?? key) : key);
        const map = (target: (key: number) => number) =>
          Object.fromEntries(ALL.map((key) => [key, target(key)]));
        const current = (key: number) => peer.keyMap?.[key] ?? standard(key);
        const preset =
          peer.keyMap === null
            ? "standard"
            : crossOs && ALL.every((key) => current(key) === key)
              ? "position"
              : "custom";
        return (
          <fieldset
            key={peer.id}
            className="flex flex-col gap-2 pt-2 border-t border-dark-outline-variant"
          >
            <legend className="text-label-sm">To {peer.name}</legend>
            <label className="flex items-center justify-between gap-2 text-body-md">
              <span>Modifier keys</span>
              <select
                className={select}
                value={preset}
                onChange={(e) => {
                  const choice = e.target.value;
                  save(
                    peer.id,
                    choice === "standard"
                      ? null
                      : map(choice === "position" ? (key) => key : standard)
                  );
                }}
              >
                <option value="standard">{crossOs ? "Match shortcuts" : "Unchanged"}</option>
                {crossOs && <option value="position">Match key position</option>}
                <option value="custom">Custom</option>
              </select>
            </label>
            {preset === "custom" &&
              SIDES.flatMap(({ side, keys }) =>
                keys.map((key, index) => (
                  <label key={key} className="flex items-center justify-between gap-2 text-body-md">
                    <span>
                      {side} {names(hostOs)[index]}
                    </span>
                    <select
                      className={select}
                      value={current(key)}
                      onChange={(e) =>
                        save(peer.id, {
                          ...map(current),
                          [key]: Number(e.target.value),
                        })
                      }
                    >
                      {keys.map((target, i) => (
                        <option key={target} value={target}>
                          {names(peer.os)[i]}
                        </option>
                      ))}
                    </select>
                  </label>
                ))
              )}
            {hostOs === "macos" && peer.os === "windows" && (
              <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
                <span>Tap Command alone to open Start</span>
                <Toggle
                  checked={peer.keyboard.commandTapOpensStart}
                  onChange={(commandTapOpensStart) => saveOptions(peer, { commandTapOpensStart })}
                />
              </label>
            )}
            {hostOs === "macos" && (
              <>
                <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
                  <span>Send text typed by Mac apps</span>
                  <Toggle
                    checked={peer.keyboard.sendAppInput}
                    onChange={(sendAppInput) => saveOptions(peer, { sendAppInput })}
                  />
                </label>
                <LocalShortcuts
                  shortcuts={peer.keyboard.localShortcuts}
                  onChange={(localShortcuts) => saveOptions(peer, { localShortcuts })}
                />
              </>
            )}
          </fieldset>
        );
      })}
    </section>
  );
}
