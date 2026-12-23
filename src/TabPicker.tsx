import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Laptop, LoaderCircle, Monitor, Send } from "lucide-react";

interface Target {
  id: string;
  name: string;
  os: string;
  route: "checking" | "lan" | "tailscale" | "offline";
}

interface Picker {
  kind: "tab" | "text" | null;
  round: number;
  draft: string;
  defaultPeer: string | null;
  incomingText: { from: string; text: string } | null;
  url: string | null;
  appName: string | null;
  devices: Target[];
  sending: string | null;
  waiting: boolean;
  message: string | null;
  incoming: { from: string; url: string; appName: string } | null;
}

const ROUTES = { checking: "Checking…", lan: "LAN", tailscale: "Tailscale", offline: "Offline" };

const card = "rounded-lg bg-dark-surface-container border border-dark-outline-variant";
const link = "font-mono text-mono-sm text-dark-on-surface-variant break-all line-clamp-3";
const secondary = "px-4 py-1.5 rounded border border-dark-outline-variant text-label-md";
const primary =
  "px-4 py-1.5 rounded bg-dark-primary-container text-dark-on-primary-container text-label-md";

const reachable = (d: Target) => d.route === "lan" || d.route === "tailscale";

export default function TabPicker() {
  const [picker, setPicker] = useState<Picker | null>(null);
  const [text, setText] = useState("");
  const shownRound = useRef(-1);

  const show = useCallback((next: Picker) => {
    // Each opening starts from the clipboard; typing is kept until then.
    if (next.kind === "text" && next.round !== shownRound.current) {
      shownRound.current = next.round;
      setText(next.draft);
    }
    setPicker(next);
  }, []);

  const refresh = useCallback(() => {
    invoke<Picker>("get_tab_picker")
      .then(show)
      .catch(() => {});
  }, [show]);

  useEffect(() => {
    refresh();
    // The window is shown by the app, so it watches for changes.
    const timer = setInterval(refresh, 300);
    return () => clearInterval(timer);
  }, [refresh]);

  const writing = picker?.kind === "text";
  const incoming = picker?.incoming || picker?.incomingText;
  const ready =
    !!picker && !picker.sending && !incoming && (writing ? !!text.trim() : !!picker.url);

  const send = (peerId: string) => {
    setPicker((p) => p && { ...p, sending: peerId, message: null });
    const call = writing
      ? invoke<Picker>("send_text", { peerId, text })
      : invoke<Picker>("send_tab", { peerId });
    call.then(show).catch(refresh);
  };

  const run = (command: string, args?: Record<string, unknown>) => {
    invoke(command, args).then(refresh).catch(refresh);
  };
  const close = () => run("close_tab_picker");

  // The default device for text, or else the first that answered.
  const first = (
    picker?.devices.find((d) => d.id === picker.defaultPeer && reachable(d)) ??
    picker?.devices.find(reachable)
  )?.id;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        close();
        return;
      }
      if (writing && e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        if (ready && first) send(first);
        return;
      }
      // Digits are text while writing. The shortcut's modifiers may still be
      // held, so go by the physical key.
      if (e.target instanceof HTMLTextAreaElement) return;
      const digit = /^(?:Digit|Numpad)([1-9])$/.exec(e.code);
      const device = digit && picker?.devices[Number(digit[1]) - 1];
      if (ready && device && reachable(device)) {
        e.preventDefault();
        send(device.id);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (!picker) return null;

  return (
    <main className="min-h-screen w-full bg-dark-surface text-dark-on-surface p-4 flex flex-col gap-3 select-none">
      {picker.incoming ? (
        <section role="alertdialog" aria-labelledby="incoming-title" className={`${card} p-3 flex flex-col gap-3`}>
          <h1 id="incoming-title" className="text-headline-sm break-words">
            Open the tab from {picker.incoming.from}?
          </h1>
          <p className={link}>{picker.incoming.url}</p>
          <div className="flex justify-end gap-2">
            <button type="button" onClick={() => run("answer_tab", { accept: false })} className={secondary}>
              Ignore
            </button>
            <button type="button" onClick={() => run("answer_tab", { accept: true })} className={primary}>
              Open
            </button>
          </div>
        </section>
      ) : picker.incomingText ? (
        <section role="alertdialog" aria-labelledby="text-title" className={`${card} p-3 flex flex-col gap-3`}>
          <h1 id="text-title" className="text-headline-sm break-words">
            Text from {picker.incomingText.from}
          </h1>
          <p className="max-h-64 overflow-y-auto whitespace-pre-wrap break-words text-body-md select-text">
            {picker.incomingText.text}
          </p>
          <div className="flex justify-end gap-2">
            <button type="button" onClick={() => run("dismiss_text", { copy: false })} className={secondary}>
              Dismiss
            </button>
            <button type="button" onClick={() => run("dismiss_text", { copy: true })} className={primary}>
              Copy
            </button>
          </div>
        </section>
      ) : picker.kind ? (
        <>
          <header className="flex flex-col gap-1">
            <h1 className="inline-flex items-center gap-2 text-headline-sm">
              <Send className="w-4 h-4" aria-hidden="true" />
              {writing ? "Send text to…" : "Send tab to…"}
            </h1>
            {writing ? (
              <>
                <textarea
                  key={picker.round}
                  autoFocus
                  rows={5}
                  value={text}
                  onChange={(e) => setText(e.target.value)}
                  aria-label="Text to send"
                  placeholder="Type or paste text"
                  className="w-full resize-none rounded-lg bg-dark-surface-container border border-dark-outline-variant p-2 text-body-md select-text"
                />
                <p className="text-body-sm text-dark-outline">
                  Ctrl or ⌘ + Enter sends to the highlighted device.
                </p>
              </>
            ) : picker.url ? (
              <p className={link}>
                {picker.appName} · {picker.url}
              </p>
            ) : (
              <p role="alert" className="text-body-sm text-warning">
                No web page to send. Bring a browser window to the front and try again. Private
                windows are not sent.
              </p>
            )}
          </header>

          <ul className="flex flex-col gap-2 overflow-y-auto">
            {picker.devices.map((d, index) => {
              const Icon = d.os === "macos" ? Laptop : Monitor;
              return (
                <li key={d.id}>
                  <button
                    type="button"
                    ref={(el) => {
                      // Enter picks it; the text box keeps the focus while writing.
                      if (d.id === first && !writing && document.activeElement === document.body)
                        el?.focus();
                    }}
                    disabled={!ready || !reachable(d)}
                    onClick={() => send(d.id)}
                    className={`${card} w-full p-3 flex items-center gap-3 text-left hover:border-dark-primary-container disabled:opacity-50 disabled:hover:border-dark-outline-variant ${
                      writing && d.id === first ? "border-dark-primary-container" : ""
                    }`}
                  >
                    <span className="w-4 font-mono text-mono-sm text-dark-outline">{index + 1}</span>
                    <Icon className="w-5 h-5 shrink-0" aria-hidden="true" />
                    <span className="flex-1 min-w-0 truncate text-body-md">{d.name}</span>
                    {picker.sending === d.id ? (
                      <span className="inline-flex items-center gap-1 text-body-sm">
                        <LoaderCircle className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                        Sending
                      </span>
                    ) : (
                      <span className="text-body-sm text-dark-on-surface-variant">{ROUTES[d.route]}</span>
                    )}
                  </button>
                </li>
              );
            })}
          </ul>
          {!picker.devices.length && (
            <p className="text-body-sm text-dark-on-surface-variant">
              Pair a device in the main window first.
            </p>
          )}
          {picker.message && (
            <p role="status" className="text-body-sm text-warning">
              {picker.message}
            </p>
          )}
          <button type="button" onClick={close} className={`mt-auto self-end ${secondary}`}>
            {picker.waiting ? "Close (Esc)" : "Cancel (Esc)"}
          </button>
        </>
      ) : null}
    </main>
  );
}
