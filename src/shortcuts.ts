export type Trigger =
  | { kind: "disabled" }
  | { kind: "mouse_button"; button: number; clicks: number; modifiers: number }
  | { kind: "key_combo"; hid_usage: number; modifiers: number; double_tap: boolean };

export type ShortcutSlot = "switch" | "backup" | "tab" | "text";

/** Physical keys and their USB HID usages, as both platform drivers report them. */
const NAMED: [code: string, hid: number, name: string][] = [
  ["Enter", 0x28, "Enter"],
  ["Backspace", 0x2a, "Backspace"],
  ["Tab", 0x2b, "Tab"],
  ["Space", 0x2c, "Space"],
  ["Minus", 0x2d, "-"],
  ["Equal", 0x2e, "="],
  ["BracketLeft", 0x2f, "["],
  ["BracketRight", 0x30, "]"],
  ["Backslash", 0x31, "\\"],
  ["Semicolon", 0x33, ";"],
  ["Quote", 0x34, "'"],
  ["Backquote", 0x35, "`"],
  ["Comma", 0x36, ","],
  ["Period", 0x37, "."],
  ["Slash", 0x38, "/"],
  ["Insert", 0x49, "Insert"],
  ["Home", 0x4a, "Home"],
  ["PageUp", 0x4b, "Page Up"],
  ["Delete", 0x4c, "Delete"],
  ["End", 0x4d, "End"],
  ["PageDown", 0x4e, "Page Down"],
  ["ArrowRight", 0x4f, "→"],
  ["ArrowLeft", 0x50, "←"],
  ["ArrowDown", 0x51, "↓"],
  ["ArrowUp", 0x52, "↑"],
];

export function hidOf(code: string): number | null {
  const letter = /^Key([A-Z])$/.exec(code);
  if (letter) return 0x04 + letter[1].charCodeAt(0) - 65;
  const digit = /^Digit([0-9])$/.exec(code);
  if (digit) return digit[1] === "0" ? 0x27 : 0x1e + Number(digit[1]) - 1;
  const f = /^F([1-9]|1[0-2])$/.exec(code);
  if (f) return 0x3a + Number(f[1]) - 1;
  return NAMED.find(([c]) => c === code)?.[1] ?? null;
}

function keyName(hid: number) {
  if (hid >= 0x04 && hid <= 0x1d) return String.fromCharCode(65 + hid - 0x04);
  if (hid >= 0x1e && hid <= 0x27) return String((hid - 0x1d) % 10);
  if (hid >= 0x3a && hid <= 0x45) return `F${hid - 0x39}`;
  if (hid === 0x29) return "Esc";
  return NAMED.find(([, h]) => h === hid)?.[2] ?? `Key ${hid}`;
}

export function modifiersOf(e: {
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}) {
  return (e.ctrlKey ? 1 : 0) | (e.shiftKey ? 2 : 0) | (e.altKey ? 4 : 0) | (e.metaKey ? 8 : 0);
}

export function describeModifiers(modifiers: number, mac: boolean) {
  const names: [bit: number, name: string][] = mac
    ? [
        [1, "⌃"],
        [4, "⌥"],
        [2, "⇧"],
        [8, "⌘"],
      ]
    : [
        [8, "Win+"],
        [1, "Ctrl+"],
        [4, "Alt+"],
        [2, "Shift+"],
      ];
  return names
    .filter(([bit]) => modifiers & bit)
    .map(([, name]) => name)
    .join("");
}

export function describeTrigger(trigger: Trigger, mac: boolean) {
  if (trigger.kind === "disabled") return "None";
  const held = describeModifiers(trigger.modifiers, mac);
  if (trigger.kind === "mouse_button") {
    const button =
      trigger.button === 2
        ? "Middle Click"
        : trigger.button === 3
          ? "Side Back"
          : trigger.button === 4
            ? "Side Forward"
            : `Button ${trigger.button + 1}`;
    return `${held}${trigger.clicks >= 2 ? "2× " : ""}${button}`;
  }
  if (trigger.double_tap) return `2× ${held.replace(/\+$/, "")}`;
  return held + keyName(trigger.hid_usage);
}
