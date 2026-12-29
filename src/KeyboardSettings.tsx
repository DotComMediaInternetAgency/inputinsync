import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface Combo {
  hidUsage: number;
  modifiers: number;
}

interface Shortcut {
  from: Combo;
  /** What the peer gets instead. */
  to: Combo;
}

interface KeyboardOptions {
  shortcutsHere: boolean;
  taps: Record<string, number>;
  shortcuts: Shortcut[];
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

// HID usages of the mappable modifiers, left then right: Ctrl, Alt, Cmd/Win.
const LEFT = [0xe0, 0xe2, 0xe3];
const RIGHT = [0xe4, 0xe6, 0xe7];
const ALL = [...LEFT, ...RIGHT];
const [CTRL, ALT, WIN] = LEFT;

const names = (os: string) =>
  os === "macos" ? ["Control", "Option", "Command"] : ["Ctrl", "Alt", "Windows"];

// Mirrors `translate_key` in the core: Ctrl and Cmd/Win swap between systems.
const SWAPPED: Record<number, number> = { 0xe0: 0xe3, 0xe3: 0xe0, 0xe4: 0xe7, 0xe7: 0xe4 };

// HID usages used by the preset.
const TAB = 0x2b;
const SPACE = 0x2c;
const Q = 0x14;
const S = 0x16;
const F4 = 0x3d;

// Modifier bits, as the core reports them.
const BIT = { ctrl: 1, shift: 2, alt: 4, meta: 8 };

/** What "Mac style" adds for a Windows computer, on top of the Ctrl/Cmd swap. */
const MAC_STYLE_TAPS = { [0xe3]: WIN, [0xe7]: WIN };
const MAC_STYLE_SHORTCUTS: Shortcut[] = [
  [TAB, BIT.meta, TAB, BIT.alt],
  [TAB, BIT.meta | BIT.shift, TAB, BIT.alt | BIT.shift],
  [Q, BIT.meta, F4, BIT.alt],
  [SPACE, BIT.meta, S, BIT.meta],
].map(([hid, modifiers, toHid, toModifiers]) => ({
  from: { hidUsage: hid, modifiers },
  to: { hidUsage: toHid, modifiers: toModifiers },
}));

const select =
  "shrink-0 rounded bg-dark-surface-container-high border border-dark-outline-variant text-body-sm text-dark-on-surface py-1 pl-2 pr-7";
const card =
  "rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2";
const rowClass = "flex items-center justify-between gap-2 text-body-md";

const sameCombo = (a: Combo, b: Combo) =>
  a.hidUsage === b.hidUsage && a.modifiers === b.modifiers;

/** The mappings for one computer this one controls. */
function PeerKeys({
  peer,
  deviceName,
  hostOs,
  onSaved,
}: {
  peer: KeyboardPeer;
  deviceName: string;
  hostOs: string;
  onSaved: (hub: unknown) => void;
}) {
  const mac = hostOs === "macos";
  const windows = mac && peer.os === "windows";
  const crossOs = peer.os !== hostOs;
  const { taps, shortcuts, shortcutsHere } = peer.keyboard;

  const standard = (key: number) => (crossOs ? (SWAPPED[key] ?? key) : key);
  const map = (target: (key: number) => number) =>
    Object.fromEntries(ALL.map((key) => [key, target(key)]));
  const current = (key: number) => peer.keyMap?.[key] ?? standard(key);

  const sidesDiffer = LEFT.some((key, i) => {
    const right = RIGHT[i];
    // The same kind of key on either side, and the same tap.
    return current(right) - current(key) !== standard(right) - standard(key) || taps[right] !== taps[key];
  });
  const [separate, setSeparate] = useState(false);
  const split = separate || sidesDiffer;

  const saveMap = (keyMap: Record<string, number> | null) =>
    invoke("set_key_map", { peerId: peer.id, map: keyMap });
  const saveOptions = (change: Partial<KeyboardOptions>) =>
    invoke("set_keyboard_options", { peerId: peer.id, options: { ...peer.keyboard, ...change } });
  const apply = (saving: Promise<unknown>) => saving.then(onSaved).catch(() => {});

  const swapped = ALL.every((key) => current(key) === standard(key));
  const hasMacStyle =
    swapped &&
    Object.keys(taps).length === 2 &&
    shortcuts.length === MAC_STYLE_SHORTCUTS.length &&
    MAC_STYLE_SHORTCUTS.every((wanted) =>
      shortcuts.some(
        (s) => sameCombo(s.from, wanted.from) && sameCombo(s.to, wanted.to)
      )
    );
  const untouched = Object.keys(taps).length === 0 && shortcuts.length === 0;
  const preset = hasMacStyle
    ? "mac"
    : untouched && swapped
      ? "standard"
      : untouched && crossOs && ALL.every((key) => current(key) === key)
        ? "position"
        : "custom";

  const choose = (choice: string) => {
    if (choice === "custom") return;
    apply(
      saveMap(choice === "position" ? map((key) => key) : null).then(() =>
        saveOptions({
          taps: choice === "mac" ? MAC_STYLE_TAPS : {},
          shortcuts: choice === "mac" ? MAC_STYLE_SHORTCUTS : [],
        })
      )
    );
  };

  const where = (here: boolean, name: string, role: string) => (
    <button
      type="button"
      aria-pressed={shortcutsHere === here}
      onClick={() => apply(saveOptions({ shortcutsHere: here }))}
      className={`flex-1 min-w-0 flex flex-col items-center px-2 py-1 rounded-md ${
        shortcutsHere === here
          ? "bg-dark-primary-container text-dark-on-primary-container"
          : "text-dark-on-surface-variant"
      }`}
    >
      <span className="max-w-full truncate text-body-sm font-semibold">{name}</span>
      <span className="text-body-sm">{role}</span>
    </button>
  );
  const example = mac ? "⌘C" : "Ctrl+C";
  // Copy, cut, paste, select all, undo and redo follow the typing.
  const editing = mac ? "⌘C, X, V, A, Z and ⇧⌘Z" : "Ctrl+C, X, V, A, Z and Ctrl+Shift+Z";

  const heldRow = (key: number, label: string, targets: number[], sides: number[]) => (
    <label key={key} className={rowClass}>
      <span>{label} held</span>
      <select
        className={select}
        value={targets.indexOf(current(key))}
        onChange={(e) => {
          const index = Number(e.target.value);
          const next = map(current);
          for (const side of sides) next[side] = (side >= 0xe4 ? RIGHT : LEFT)[index];
          apply(saveMap(next));
        }}
      >
        {names(peer.os).map((name, i) => (
          <option key={name} value={i}>
            {name}
          </option>
        ))}
      </select>
    </label>
  );

  const tapRow = (key: number, label: string, sides: number[]) => (
    <label key={`tap-${key}`} className={rowClass}>
      <span>{label} tapped</span>
      <select
        className={select}
        value={taps[key] ?? 0}
        onChange={(e) => {
          const next = { ...taps };
          for (const side of sides) {
            const target = Number(e.target.value);
            if (target) next[side] = target;
            else delete next[side];
          }
          apply(saveOptions({ taps: next }));
        }}
      >
        <option value={0}>Nothing</option>
        <option value={WIN}>Windows (Start)</option>
        <option value={ALT}>Alt (menu bar)</option>
        <option value={CTRL}>Ctrl</option>
      </select>
    </label>
  );

  const modifierRows = names(hostOs).flatMap((name, i) => {
    const sides: [number, string, number[]][] = split
      ? [
          [LEFT[i], `Left ${name}`, [LEFT[i]]],
          [RIGHT[i], `Right ${name}`, [RIGHT[i]]],
        ]
      : [[LEFT[i], name, [LEFT[i], RIGHT[i]]]];
    return sides.flatMap(([key, label, both]) => [
      heldRow(key, label, key >= 0xe4 ? RIGHT : LEFT, both),
      ...(windows ? [tapRow(key, label, both)] : []),
    ]);
  });

  return (
    <>
      <label className={rowClass}>
        <span>{peer.name}</span>
        <select className={select} value={preset} onChange={(e) => choose(e.target.value)}>
          <option value="standard">{crossOs ? "Match shortcuts" : "Unchanged"}</option>
          {windows && <option value="mac">Mac style</option>}
          {crossOs && <option value="position">Same key positions</option>}
          {preset === "custom" && <option value="custom">Custom</option>}
        </select>
      </label>

      <section className={card}>
        <h2 className="text-label-md text-dark-on-surface-variant">
          Which computer runs your shortcuts?
        </h2>
        <p className="text-body-sm text-dark-outline">
          While {deviceName} controls {peer.name}
        </p>
        <div className="flex gap-0.5 p-0.5 rounded-lg border border-dark-outline-variant">
          {where(true, deviceName, "You type here")}
          {where(false, peer.name, "Being controlled")}
        </div>
        <p className="text-body-sm text-dark-outline">
          {shortcutsHere
            ? `Shortcuts run on ${deviceName}, not on ${peer.name}, except ${editing}. Those, and your typing, go to ${peer.name}${
                mac ? ", and so does what your Mac apps type or paste" : ""
              }.`
            : `${example} and other shortcuts run on ${peer.name}.`}
          {!shortcutsHere && preset === "mac" && " Mac style sends ⌘Tab as Alt+Tab, ⌘Q as Alt+F4 and ⌘Space as Win+S."}
        </p>
      </section>

      <section className={card}>
        <h2 className="text-label-md text-dark-on-surface-variant">Modifier keys</h2>
        {modifierRows}
        {windows && (
          <p className="text-body-sm text-dark-outline">
            A key held as Windows already opens Start when tapped.
          </p>
        )}
        {!sidesDiffer && (
          <button
            type="button"
            onClick={() => setSeparate(!separate)}
            className="self-start text-body-sm text-dark-primary hover:underline"
          >
            {separate ? "Set both sides together" : "Set left and right separately"}
          </button>
        )}
      </section>

    </>
  );
}

/** Which keys each computer receives while this one controls it. */
export default function KeyboardSettings({
  peers,
  deviceName,
  hostOs,
  onSaved,
}: {
  peers: KeyboardPeer[];
  deviceName: string;
  hostOs: string;
  onSaved: (hub: unknown) => void;
}) {
  const [chosen, setChosen] = useState<string | null>(null);
  const targets = peers.filter((p) => p.paired && !p.shareOnly);
  const peer = targets.find((p) => p.id === chosen) ?? targets[0];

  if (!peer) {
    return <p className="text-body-sm text-dark-outline">Pair a computer to map its keys.</p>;
  }

  return (
    <>
      <p className="text-body-sm text-dark-outline">
        Set for when {deviceName} controls another computer. Applies from the next switch.
      </p>
      {targets.length > 1 && (
        <label className={rowClass}>
          <span>Computer being controlled</span>
          <select className={select} value={peer.id} onChange={(e) => setChosen(e.target.value)}>
            {targets.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </label>
      )}
      <PeerKeys
        key={peer.id}
        peer={peer}
        deviceName={deviceName}
        hostOs={hostOs}
        onSaved={onSaved}
      />
    </>
  );
}
