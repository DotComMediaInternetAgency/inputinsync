import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertTriangle, Check, Circle, Square } from "lucide-react";
import {
  describeModifiers,
  describeTrigger,
  hidOf,
  modifiersOf,
  type ShortcutSlot,
  type Trigger,
} from "./shortcuts";

interface ShortcutCheck {
  blocked: string | null;
  conflicts: ShortcutSlot[];
  conflictMessage: string | null;
  warning: string | null;
}

/** Recording ends by itself; the core gives up a little later. */
const RECORD_MS = 10_000;
/** Only one recorder listens at a time. */
let cancelActive: (() => void) | null = null;

const button =
  "inline-flex items-center gap-1 rounded border px-2 py-1 text-body-sm transition-[color,background-color,transform] active:scale-95 motion-reduce:transition-none motion-reduce:active:scale-100 focus-visible:outline focus-visible:outline-2 focus-visible:outline-dark-primary";
const quiet =
  "border-dark-outline-variant bg-dark-surface-container-high text-dark-on-surface hover:bg-dark-surface-container-highest";

export default function ShortcutRecorder<T>({
  slot,
  label,
  value,
  mac,
  onSaved,
  allowMouse = false,
  windowMs = 320,
  watch = "",
}: {
  slot: ShortcutSlot;
  label: string;
  value: Trigger;
  mac: boolean;
  onSaved: (snapshot: T) => void;
  /** Switch shortcuts can be mouse buttons too. */
  allowMouse?: boolean;
  /** The double-click window. */
  windowMs?: number;
  /** Changes when another shortcut does, so that clashes are checked again. */
  watch?: string;
}) {
  const [recording, setRecording] = useState(false);
  const [held, setHeld] = useState(0);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Recorded keys that are waiting for "Move it here". */
  const [pending, setPending] = useState<{ trigger: Trigger; message: string } | null>(null);
  const [check, setCheck] = useState<ShortcutCheck | null>(null);
  const [suggestions, setSuggestions] = useState<Trigger[]>([]);
  const savedTimer = useRef<number>(undefined);

  const key = JSON.stringify(value);

  useEffect(() => {
    let current = true;
    invoke<ShortcutCheck>("check_shortcut", { slot, trigger: value })
      .then((result) => current && setCheck(result))
      .catch(() => current && setCheck(null));
    invoke<Trigger[]>("shortcut_suggestions", { slot })
      .then((result) => current && setSuggestions(result))
      .catch(() => current && setSuggestions([]));
    return () => {
      current = false;
    };
  }, [slot, key, watch]);

  useEffect(() => () => window.clearTimeout(savedTimer.current), []);

  const fail = (reason: unknown) => setError(typeof reason === "string" ? reason : String(reason));

  const save = async (trigger: Trigger, replace = false) => {
    setError(null);
    setPending(null);
    try {
      if (!replace) {
        const found = await invoke<ShortcutCheck>("check_shortcut", { slot, trigger });
        if (found.blocked) return setError(found.blocked);
        if (found.conflictMessage) {
          return setPending({ trigger, message: found.conflictMessage });
        }
      }
      onSaved(await invoke<T>("set_shortcut", { slot, trigger, replace }));
      setSaved(true);
      window.clearTimeout(savedTimer.current);
      savedTimer.current = window.setTimeout(() => setSaved(false), 1200);
    } catch (reason) {
      fail(reason);
    }
  };
  // The listeners below outlive a render, so they call the latest `save`.
  const saveRef = useRef(save);
  saveRef.current = save;

  useEffect(() => {
    if (!recording) return;
    let click: { button: number; modifiers: number; timer: number } | null = null;
    const stop = () => setRecording(false);
    const finish = (trigger: Trigger) => {
      stop();
      void saveRef.current(trigger);
    };

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.repeat) return;
      if (e.key === "Escape") return stop();
      const modifiers = modifiersOf(e);
      setHeld(modifiers);
      if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
      const hid = hidOf(e.code);
      if (hid === null) return setError("That key cannot be used");
      // Shift alone only types capitals.
      if (!(modifiers & ~2)) {
        return setError(mac ? "Add ⌃, ⌥ or ⌘" : "Add Ctrl, Alt or Win");
      }
      finish({ kind: "key_combo", hid_usage: hid, modifiers, double_tap: false });
    };
    const onKeyUp = (e: KeyboardEvent) => setHeld(modifiersOf(e));

    const onMouseDown = (e: MouseEvent) => {
      // Left and right clicks still work the window, such as on Stop.
      if (!allowMouse || e.button === 0 || e.button === 2) return;
      e.preventDefault();
      e.stopPropagation();
      // Browser button 1 is the middle button, which the drivers call 2.
      const pressed = e.button === 1 ? 2 : e.button;
      const modifiers = modifiersOf(e);
      const trigger = (clicks: number): Trigger => ({
        kind: "mouse_button",
        button: pressed,
        clicks,
        modifiers,
      });
      if (pressed !== 2) return finish(trigger(1));
      if (click && click.button === pressed && click.modifiers === modifiers) {
        window.clearTimeout(click.timer);
        click = null;
        return finish(trigger(2));
      }
      // Wait to see whether this is the first half of a double click.
      click = {
        button: pressed,
        modifiers,
        timer: window.setTimeout(() => finish(trigger(1)), windowMs),
      };
    };

    cancelActive?.();
    cancelActive = stop;
    invoke("set_shortcut_recording", { recording: true }).catch(fail);
    const timeout = window.setTimeout(stop, RECORD_MS);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("blur", stop);
    return () => {
      window.clearTimeout(timeout);
      if (click) window.clearTimeout(click.timer);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("mousedown", onMouseDown, true);
      window.removeEventListener("blur", stop);
      // Another recorder taking over keeps the shortcuts off.
      if (cancelActive === stop) {
        cancelActive = null;
        invoke("set_shortcut_recording", { recording: false }).catch(() => {});
      }
      setHeld(0);
      setError(null);
    };
  }, [recording, allowMouse, windowMs, mac]);

  const toggle = () => {
    setError(null);
    setPending(null);
    setSaved(false);
    setRecording((on) => !on);
  };

  const name = label.toLowerCase();
  const shown = recording
    ? held
      ? `${describeModifiers(held, mac)}…`
      : allowMouse
        ? "Keys or mouse…"
        : "Press keys…"
    : describeTrigger(value, mac);
  // An existing clash or risk, unless something newer is on show.
  const note = !recording && !pending ? (check?.blocked ?? check?.conflictMessage) : null;
  const caution = !recording && !pending && !note ? check?.warning : null;
  const offered = recording || value.kind === "disabled" ? suggestions : [];

  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between gap-2 text-body-md">
        <span>{label}</span>
        <span className="flex items-center gap-1.5">
          <span
            className={`min-w-20 rounded border px-2 py-1 text-center font-mono text-body-sm transition-colors motion-reduce:transition-none ${
              recording
                ? "border-warning bg-warning-container text-on-warning-container"
                : saved
                  ? "border-success bg-success-container text-on-success-container"
                  : "border-dark-outline-variant text-dark-on-surface"
            }`}
          >
            {shown}
          </span>
          <button
            type="button"
            onClick={toggle}
            aria-pressed={recording}
            aria-label={recording ? `Stop recording the ${name}` : `Record the ${name}`}
            className={`${button} min-w-[4.75rem] justify-center ${
              recording
                ? "border-danger bg-danger-container text-on-danger-container"
                : saved
                  ? "border-success bg-success-container text-on-success-container"
                  : quiet
            }`}
          >
            {recording ? (
              <>
                <Square className="w-3 h-3 fill-current animate-pulse motion-reduce:animate-none" />
                Stop
              </>
            ) : saved ? (
              <>
                <Check className="w-3 h-3" />
                Saved
              </>
            ) : (
              <>
                <Circle className="w-3 h-3 fill-danger text-danger" />
                Record
              </>
            )}
          </button>
          {value.kind !== "disabled" && !recording && (
            <button
              type="button"
              onClick={() => void save({ kind: "disabled" })}
              aria-label={`Clear the ${name}`}
              className="text-body-sm text-dark-outline hover:text-dark-on-surface active:scale-95"
            >
              Clear
            </button>
          )}
        </span>
      </div>

      <div aria-live="polite" className="flex flex-col gap-1 empty:hidden">
        {recording && <span className="sr-only">Recording the {name}. Escape cancels.</span>}
        {saved && <span className="sr-only">Saved: {describeTrigger(value, mac)}</span>}
        {error && <p className="text-body-sm text-danger">{error}</p>}
        {pending && (
          <p className="flex flex-wrap items-center gap-1.5 text-body-sm text-warning">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
            <span>
              {describeTrigger(pending.trigger, mac)}: {pending.message.toLowerCase()}
            </span>
            <button
              type="button"
              onClick={() => void save(pending.trigger, true)}
              className={`${button} ${quiet}`}
            >
              Move it here
            </button>
            <button type="button" onClick={() => setPending(null)} className={`${button} ${quiet}`}>
              Cancel
            </button>
          </p>
        )}
        {(note || caution) && (
          <p className="flex items-center gap-1.5 text-body-sm text-warning">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
            {note ?? caution}
          </p>
        )}
      </div>

      {offered.length > 0 && (
        <div className="flex flex-wrap items-center justify-end gap-1.5">
          <span className="text-body-sm text-dark-outline">Suggested</span>
          {offered.map((trigger) => (
            <button
              key={JSON.stringify(trigger)}
              type="button"
              onClick={() => {
                setRecording(false);
                void save(trigger);
              }}
              className={`${button} ${quiet} font-mono`}
            >
              {describeTrigger(trigger, mac)}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
