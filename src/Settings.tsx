import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Cloud,
  EthernetPort,
  Keyboard,
  MonitorCog,
  Mouse,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  Zap,
} from "lucide-react";
import PhoneSettings, { type PhoneState } from "./PhoneSettings";
import TabSendSettings, { type TabSettings } from "./TabSendSettings";
import { LoginItemSetting } from "./LoginItem";
import Toggle from "./Toggle";
import PointerScrollSettings, { type PointerPeer } from "./PointerScrollSettings";
import KeyboardSettings, { type KeyboardPeer } from "./KeyboardSettings";
import ShortcutRecorder from "./ShortcutRecorder";
import type { Trigger as SwitchTrigger } from "./shortcuts";
import { describeUpdate, useUpdateStatus } from "./UpdateBanner";
import appSymbol from "../brand/symbol/inputinsync-symbol-dark.png";

type TransportMode = "tailscale" | "lan_vpn";

interface SwitchPreset {
  id: string;
  label: string;
  trigger: SwitchTrigger;
}

interface HubSnapshot extends PhoneState {
  deviceName: string;
  hostOs: string;
  transportMode: TransportMode;
  lanInterfaces: string[];
  selectedLanIp: string;
  tailscaleAddress: string;
  port: number;
  remoteUnlock: boolean;
  switchTrigger: SwitchTrigger;
  secondaryHotkey: SwitchTrigger;
  doubleClickWindowMs: number;
  switchPresets: SwitchPreset[];
  clipboardSync: boolean;
  warpSound: boolean;
  sharedControl: boolean;
  edgeResistance: "off" | "low" | "medium" | "high";
  warpVolume: number;
  tabSend: TabSettings;
  updates: { check: boolean; install: boolean };
  matchPointerSpeed: boolean;
  gameMode: boolean;
  pausedGame: string | null;
  automaticPointerSpeeds: Record<string, number>;
  peers: (PointerPeer & KeyboardPeer)[];
  permissions: { accessibility: boolean; screenRecording: boolean; inputMonitoring: boolean };
}

const TABS = [
  ["general", "General", SlidersHorizontal],
  ["input", "Input", Mouse],
  ["keys", "Keys", Keyboard],
  ["shortcuts", "Shortcuts", Zap],
  ["phone", "Phone", Smartphone],
  ["system", "System", MonitorCog],
] as const;

type SettingsTab = (typeof TABS)[number][0];

export default function Settings() {
  const [tab, setTab] = useState<SettingsTab>("general");
  const [hub, setHub] = useState<HubSnapshot | null>(null);

  // Holds the slider's value while it is being dragged.
  const [volume, setVolume] = useState<number | null>(null);

  const update = useUpdateStatus();

  useEffect(() => {
    const sync = () => {
      invoke<HubSnapshot>("get_hub_state")
        .then(setHub)
        .catch(() => {});
    };
    sync();
    const timer = setInterval(sync, 1500);
    return () => clearInterval(timer);
  }, []);

  if (!hub) {
    return (
      <main className="min-h-screen w-full bg-dark-surface text-dark-on-surface p-4 flex items-center justify-center text-xs text-dark-outline">
        Loading settings...
      </main>
    );
  }

  const updatePrefs = (
    patch: Partial<{
      remoteUnlock: boolean;
      clipboardSync: boolean;
      warpSound: boolean;
      sharedControl: boolean;
      edgeResistance: HubSnapshot["edgeResistance"];
      warpVolume: number;
      matchPointerSpeed: boolean;
    }>
  ) => {
    invoke<HubSnapshot>("set_preferences", {
      remoteUnlock: patch.remoteUnlock ?? hub.remoteUnlock,
      clipboardSync: patch.clipboardSync ?? hub.clipboardSync,
      warpSound: patch.warpSound ?? hub.warpSound,
      sharedControl: patch.sharedControl ?? hub.sharedControl,
      edgeResistance: patch.edgeResistance ?? hub.edgeResistance,
      warpVolume: patch.warpVolume ?? hub.warpVolume,
      matchPointerSpeed: patch.matchPointerSpeed ?? hub.matchPointerSpeed,
    })
      .then(setHub)
      .catch(() => {});
  };

  const setUpdates = (patch: Partial<HubSnapshot["updates"]>) => {
    invoke<HubSnapshot>("set_update_settings", { settings: { ...hub.updates, ...patch } })
      .then(setHub)
      .catch(() => {});
  };

  const saveVolume = () => {
    if (volume === null) return;
    updatePrefs({ warpVolume: volume });
    setVolume(null);
  };

  const applyPreset = (presetId: string) => {
    invoke<HubSnapshot>("apply_switch_preset", { presetId })
      .then(setHub)
      .catch(() => {});
  };

  const setWindowMs = (ms: number) => {
    invoke<HubSnapshot>("set_double_click_window", { ms })
      .then(setHub)
      .catch(() => {});
  };

  const setTransport = (mode: TransportMode) => {
    invoke<HubSnapshot>("set_transport", { mode })
      .then(setHub)
      .catch(() => {});
  };

  const activePresetId =
    hub.switchPresets.find(
      (p) => JSON.stringify(p.trigger) === JSON.stringify(hub.switchTrigger)
    )?.id ?? "custom";

  return (
    <main className="min-h-screen w-full bg-dark-surface text-dark-on-surface p-4 flex flex-col gap-3.5 select-none">
      <header className="flex items-center justify-between pb-2 border-b border-dark-outline-variant">
        <div className="flex items-center gap-2">
          <img src={appSymbol} alt="InputInSync" className="w-5 h-5 object-contain shrink-0" />
          <h1 className="text-headline-sm font-semibold">InputInSync Settings</h1>
        </div>
        <span className="font-mono text-mono-sm text-dark-outline">{update && `v${update.current}`}</span>
      </header>

      <nav
        aria-label="Settings sections"
        className="sticky top-2 z-10 grid grid-cols-5 gap-0.5 p-0.5 rounded-xl bg-dark-surface-container-low border border-dark-outline-variant"
      >
        {TABS.map(([id, label, Icon]) => (
          <button
            key={id}
            type="button"
            aria-current={tab === id ? "page" : undefined}
            onClick={() => {
              setTab(id);
              window.scrollTo(0, 0);
            }}
            className={`flex flex-col items-center gap-0.5 py-1 rounded-lg text-label-sm transition-colors duration-100 motion-reduce:transition-none ${
              tab === id
                ? "bg-dark-surface-container-highest text-dark-on-surface"
                : "text-dark-on-surface-variant hover:text-dark-on-surface"
            }`}
          >
            <Icon className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
            {label}
          </button>
        ))}
      </nav>

      {tab === "general" && (
        <>
        {/* General */}
        <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5">
          <h2 className="text-label-md text-dark-on-surface-variant">General</h2>
          <LoginItemSetting />
          <label className="flex items-center justify-between text-body-md cursor-pointer">
            <span>Remote unlock helper</span>
            <Toggle checked={hub.remoteUnlock} onChange={(remoteUnlock) => updatePrefs({ remoteUnlock })} />
          </label>
          <label className="flex items-center justify-between text-body-md cursor-pointer">
            <span>Automatic clipboard sync</span>
            <Toggle checked={hub.clipboardSync} onChange={(clipboardSync) => updatePrefs({ clipboardSync })} />
          </label>
          <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
            <span className="flex flex-col">
              <span>Shared keyboard and mouse</span>
              <span className="text-body-sm text-dark-outline">
                Input follows the computer you touch. Off: moving this mouse just takes control back
              </span>
            </span>
            <Toggle checked={hub.sharedControl} onChange={(sharedControl) => updatePrefs({ sharedControl })} />
          </label>
          <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
            <span className="flex flex-col">
              <span>Game mode</span>
              <span className="text-body-sm text-dark-outline">Pause switching on connected computers until you turn this off</span>
            </span>
            <Toggle
              checked={hub.gameMode}
              onChange={(enabled) =>
                invoke<HubSnapshot>("set_game_mode", { enabled }).then(setHub).catch(() => {})
              }
            />
          </label>
          {!hub.gameMode && hub.pausedGame && (
            <div className="flex items-center justify-between gap-2 text-body-sm text-dark-primary">
              <span>Paused: {hub.pausedGame}</span>
              <button
                type="button"
                onClick={() => invoke<HubSnapshot>("resume_game").then(setHub).catch(() => {})}
                className="shrink-0 rounded border border-dark-outline-variant bg-dark-surface-container-high text-dark-on-surface px-2 py-1"
              >
                Resume now
              </button>
            </div>
          )}
          <label className="flex items-center justify-between text-body-md cursor-pointer">
            <span>Border warp sound</span>
            <Toggle checked={hub.warpSound} onChange={(warpSound) => updatePrefs({ warpSound })} />
          </label>
          <label className="flex items-center justify-between gap-2 text-body-md">
            <span>Warp sound volume</span>
            <span className="flex items-center gap-2">
              <input
                type="range"
                min={0}
                max={100}
                step={10}
                value={volume ?? hub.warpVolume}
                disabled={!hub.warpSound}
                aria-valuetext={`${volume ?? hub.warpVolume}%`}
                onChange={(e) => setVolume(Number(e.target.value))}
                onPointerUp={saveVolume}
                onKeyUp={saveVolume}
                className="w-28 accent-dark-primary-container cursor-pointer disabled:opacity-40"
              />
              <span className="w-9 text-right text-body-sm tabular-nums">{volume ?? hub.warpVolume}%</span>
            </span>
          </label>
          <label className="flex items-center justify-between gap-2 text-body-md">
            <span className="flex flex-col">
              <span>Edge failsafe</span>
              <span className="text-body-sm text-dark-outline">
                How hard to push against the border before switching
              </span>
            </span>
            <select
              value={hub.edgeResistance}
              onChange={(e) =>
                updatePrefs({ edgeResistance: e.target.value as HubSnapshot["edgeResistance"] })
              }
              className="shrink-0 rounded bg-dark-surface-container-high border border-dark-outline-variant text-body-sm text-dark-on-surface py-1 pl-2 pr-7"
            >
              <option value="off">Off</option>
              <option value="low">Light</option>
              <option value="medium">Medium</option>
              <option value="high">Firm</option>
            </select>
          </label>
        </section>
        </>
      )}

      {tab === "input" && (
        <>
        <PointerScrollSettings
          peers={hub.peers}
          matchPointerSpeed={hub.matchPointerSpeed}
          automaticSpeeds={hub.automaticPointerSpeeds}
          onMatchChange={(matchPointerSpeed) => updatePrefs({ matchPointerSpeed })}
          onSaved={(next) => setHub(next as HubSnapshot)}
        />
        </>
      )}

      {tab === "keys" && (
        <>
        <KeyboardSettings
          peers={hub.peers}
          deviceName={hub.deviceName}
          hostOs={hub.hostOs}
          onSaved={(next) => setHub(next as HubSnapshot)}
        />
        </>
      )}

      {tab === "shortcuts" && (
        <>
        {/* Fast Switch Keybinds */}
        <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5">
          <h2 className="text-label-md text-dark-on-surface-variant">Fast Switch Keybind</h2>
          <div className="flex items-center justify-between gap-2">
            <span className="text-body-md">Preset binding</span>
            <select
              value={activePresetId}
              onChange={(e) => applyPreset(e.target.value)}
              className="px-2.5 py-1.5 rounded bg-dark-surface-container-high border border-dark-outline-variant text-xs text-dark-on-surface"
            >
              {hub.switchPresets.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
              {activePresetId === "custom" && <option value="custom">Custom Binding</option>}
            </select>
          </div>

          <ShortcutRecorder
            slot="switch"
            label="Switch shortcut"
            value={hub.switchTrigger}
            mac={hub.hostOs === "macos"}
            allowMouse
            windowMs={hub.doubleClickWindowMs}
            watch={JSON.stringify([hub.tabSend.shortcut, hub.tabSend.textShortcut])}
            onSaved={setHub}
          />
          <ShortcutRecorder
            slot="backup"
            label="Backup shortcut"
            value={hub.secondaryHotkey}
            mac={hub.hostOs === "macos"}
            allowMouse
            windowMs={hub.doubleClickWindowMs}
            watch={JSON.stringify([hub.tabSend.shortcut, hub.tabSend.textShortcut])}
            onSaved={setHub}
          />

          <div className="flex items-center justify-between gap-2">
            <span className="text-body-md">Double-click speed ({hub.doubleClickWindowMs} ms)</span>
            <input
              type="range"
              min={200}
              max={500}
              step={20}
              value={hub.doubleClickWindowMs}
              onChange={(e) => setWindowMs(Number(e.target.value))}
              className="w-32 accent-[#F59E0B]"
            />
          </div>
        </section>

        <TabSendSettings
          value={hub.tabSend}
          peers={hub.peers}
          watch={JSON.stringify([hub.switchTrigger, hub.secondaryHotkey])}
          onSaved={setHub}
          mac={hub.hostOs === "macos"}
          onChange={(settings) =>
            invoke<HubSnapshot>("set_tab_settings", { settings })
              .then(setHub)
              .catch(() => {})
          }
        />
        </>
      )}

      {tab === "phone" && (
        <PhoneSettings
          state={hub}
          onAllow={(on) =>
            invoke<HubSnapshot>("set_phone_remote", { on })
              .then(setHub)
              .catch(() => {})
          }
          onKeepAwake={(on) =>
            invoke<HubSnapshot>("set_keep_awake", { on })
              .then(setHub)
              .catch(() => {})
          }
          onRemove={(remoteId) =>
            invoke<HubSnapshot>("remove_remote", { remoteId })
              .then(setHub)
              .catch(() => {})
          }
        />
      )}

      {tab === "system" && (
        <>
        {/* Network */}
        <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5">
          <h2 className="text-label-md text-dark-on-surface-variant">Network</h2>
          <div className="flex items-center justify-between gap-2">
            <span className="text-body-md">Active transport</span>
            <div className="inline-flex p-0.5 rounded-full bg-dark-surface-container-low border border-dark-outline-variant">
              <button
                type="button"
                onClick={() => setTransport("tailscale")}
                className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs ${
                  hub.transportMode === "tailscale"
                    ? "bg-dark-surface-container-highest text-dark-on-surface"
                    : "text-dark-on-surface-variant"
                }`}
              >
                <Cloud
                  className={`w-3.5 h-3.5 ${hub.transportMode === "tailscale" ? "text-success" : ""}`}
                  aria-hidden="true"
                />
                Tailscale
              </button>
              <button
                type="button"
                onClick={() => setTransport("lan_vpn")}
                className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs ${
                  hub.transportMode === "lan_vpn"
                    ? "bg-dark-surface-container-highest text-dark-on-surface"
                    : "text-dark-on-surface-variant"
                }`}
              >
                <EthernetPort
                  className={`w-3.5 h-3.5 ${hub.transportMode === "lan_vpn" ? "text-success" : ""}`}
                  aria-hidden="true"
                />
                LAN
              </button>
            </div>
          </div>
          <div className="flex items-center justify-between text-mono-sm font-mono text-dark-outline">
            <span>Ports (Mobile · KVM · Discovery)</span>
            <span>:{hub.port} · :7445 · :7446</span>
          </div>
        </section>

        {/* Updates */}
        <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex flex-col gap-2.5">
          <h2 className="text-label-md text-dark-on-surface-variant">Updates</h2>
          <label className="flex items-center justify-between text-body-md cursor-pointer">
            <span>Check for updates</span>
            <Toggle checked={hub.updates.check} onChange={(check) => setUpdates({ check })} />
          </label>
          <label className="flex items-center justify-between gap-2 text-body-md cursor-pointer">
            <span className="flex flex-col">
              <span>Install automatically</span>
              <span className="text-body-sm text-dark-outline">
                Downloads new versions and asks before restarting
              </span>
            </span>
            <Toggle checked={hub.updates.install} onChange={(install) => setUpdates({ install })} />
          </label>
          <div className="flex items-center justify-between gap-2">
            <span role="status" className="text-body-sm text-dark-outline">
              {update ? describeUpdate(update) : ""}
            </span>
            {update?.stage === "available" || update?.stage === "ready" ? (
              <button
                type="button"
                onClick={() => invoke("install_update").catch(() => {})}
                className="shrink-0 px-3 py-1.5 rounded bg-dark-primary-container text-dark-on-primary-container text-label-sm"
              >
                {update.stage === "ready" ? "Restart now" : "Update"}
              </button>
            ) : (
              <button
                type="button"
                onClick={() => invoke("check_for_updates").catch(() => {})}
                disabled={update?.stage === "checking" || update?.stage === "downloading"}
                className="shrink-0 px-3 py-1.5 rounded border border-dark-outline-variant text-label-sm disabled:opacity-50"
              >
                Check now
              </button>
            )}
          </div>
        </section>

        {/* Permissions */}
        {hub.hostOs === "macos" && (
          <section className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-3 flex items-center justify-between gap-2">
            <div className="flex flex-col gap-0.5">
              <span className="text-label-md text-dark-on-surface">macOS Permissions</span>
              <span className="text-body-sm text-dark-outline font-mono">
                Accessibility: {hub.permissions.accessibility ? "Granted" : "Required"} · Keyboard:{" "}
                {hub.permissions.inputMonitoring ? "Granted" : "Required"} · Screen:{" "}
                {hub.permissions.screenRecording ? "Granted" : "Optional"}
              </span>
            </div>
            <button
              type="button"
              onClick={() => invoke("open_permission_guide", { kind: "all" })}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded bg-dark-primary-container text-dark-on-primary-container text-label-sm shrink-0"
            >
              <ShieldCheck className="w-3.5 h-3.5" />
              <span>Guide</span>
            </button>
          </section>
        )}
        </>
      )}
    </main>
  );
}
