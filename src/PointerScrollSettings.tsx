import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import Toggle from "./Toggle";

export interface PointerPeer {
  id: string;
  name: string;
  paired: boolean;
  shareOnly: boolean;
  pointerSpeed: number | null;
  scrollLocalDirection: boolean;
  scrollSpeed: number | null;
}

const select =
  "shrink-0 rounded bg-dark-surface-container-high border border-dark-outline-variant text-body-sm text-dark-on-surface py-1 pl-2 pr-7 disabled:opacity-40";

/** A speed slider that saves when let go, not while it is being dragged. */
function SpeedSlider({
  label,
  value,
  onSave,
}: {
  label: string;
  value: number;
  onSave: (value: number) => void;
}) {
  const [dragged, setDragged] = useState<number | null>(null);
  const shown = dragged ?? value;
  const save = () => {
    if (dragged === null) return;
    onSave(dragged);
    setDragged(null);
  };
  return (
    <span className="flex items-center justify-end gap-2">
      <input
        type="range"
        min={25}
        max={400}
        step={5}
        value={shown}
        aria-label={label}
        aria-valuetext={`${shown}%`}
        onChange={(e) => setDragged(Number(e.target.value))}
        onPointerUp={save}
        onKeyUp={save}
        onBlur={save}
        className="w-32 accent-dark-primary-container cursor-pointer"
      />
      <span className="w-10 text-right text-body-sm tabular-nums">{shown}%</span>
    </span>
  );
}

/** How a controlling device's mouse moves the pointer and scrolls here. */
export default function PointerScrollSettings({
  peers,
  matchPointerSpeed,
  automaticSpeeds,
  onMatchChange,
  onSaved,
}: {
  peers: PointerPeer[];
  matchPointerSpeed: boolean;
  automaticSpeeds: Record<string, number>;
  onMatchChange: (enabled: boolean) => void;
  onSaved: (hub: unknown) => void;
}) {
  const controllers = peers.filter((p) => p.paired && !p.shareOnly);

  const setSpeed = (peerId: string, percent: number | null) => {
    invoke("set_pointer_speed", { peerId, percent })
      .then(onSaved)
      .catch(() => {});
  };
  const setScroll = (peer: PointerPeer, localDirection: boolean, percent: number | null) => {
    invoke("set_scroll_settings", { peerId: peer.id, localDirection, percent })
      .then(onSaved)
      .catch(() => {});
  };

  return (
    <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5">
      <h2 className="text-label-md text-dark-on-surface-variant">Pointer and Scrolling</h2>
      <p className="text-body-sm text-dark-outline">
        Applies while another computer controls this one. System mouse settings are not changed.
      </p>
      <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
        <span>Match pointer speed</span>
        <Toggle checked={matchPointerSpeed} onChange={onMatchChange} />
      </label>
      {controllers.length === 0 && (
        <p className="text-body-sm text-dark-outline">Pair a computer to set its speed and scrolling.</p>
      )}
      {controllers.map((peer) => (
        <fieldset
          key={peer.id}
          className="flex flex-col gap-2 pt-2 border-t border-dark-outline-variant"
        >
          <legend className="text-label-sm">From {peer.name}</legend>
          {matchPointerSpeed && (
            <>
              <label className="flex items-center justify-between gap-2 text-body-md">
                <span>Pointer speed</span>
                <select
                  className={select}
                  value={peer.pointerSpeed === null ? "auto" : "manual"}
                  onChange={(e) =>
                    setSpeed(
                      peer.id,
                      e.target.value === "auto" ? null : (automaticSpeeds[peer.id] ?? 100)
                    )
                  }
                >
                  <option value="auto">Automatic ({automaticSpeeds[peer.id] ?? 100}%)</option>
                  <option value="manual">Manual</option>
                </select>
              </label>
              {peer.pointerSpeed !== null && (
                <SpeedSlider
                  label={`Pointer speed from ${peer.name}`}
                  value={peer.pointerSpeed}
                  onSave={(percent) => setSpeed(peer.id, percent)}
                />
              )}
            </>
          )}
          <label className="flex items-center justify-between gap-2 text-body-md">
            <span>Scroll direction</span>
            <select
              className={select}
              value={peer.scrollLocalDirection ? "here" : "theirs"}
              onChange={(e) => setScroll(peer, e.target.value === "here", peer.scrollSpeed)}
            >
              <option value="theirs">Same as {peer.name}</option>
              <option value="here">Same as this computer</option>
            </select>
          </label>
          <label className="flex items-center justify-between gap-2 text-body-md">
            <span>Scroll speed</span>
            <select
              className={select}
              value={peer.scrollSpeed === null ? "theirs" : "here"}
              onChange={(e) =>
                setScroll(peer, peer.scrollLocalDirection, e.target.value === "here" ? 100 : null)
              }
            >
              <option value="theirs">As {peer.name} sends it</option>
              <option value="here">Set on this computer</option>
            </select>
          </label>
          {peer.scrollSpeed !== null && (
            <SpeedSlider
              label={`Scroll speed from ${peer.name}`}
              value={peer.scrollSpeed}
              onSave={(percent) => setScroll(peer, peer.scrollLocalDirection, percent)}
            />
          )}
        </fieldset>
      ))}
    </section>
  );
}
