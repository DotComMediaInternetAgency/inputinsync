import { useEffect, useState } from "react";
import { LoginItemToggle } from "./LoginItem";
import Toggle from "./Toggle";
import UpdateBanner, { useUpdateStatus } from "./UpdateBanner";
import Statistics, { TabBar, type Tab } from "./Statistics";
import { invoke } from "@tauri-apps/api/core";
import { QRCodeSVG } from "qrcode.react";
import {
  AlertTriangle,
  ArrowLeftRight,
  Check,
  ChevronDown,
  Clipboard,
  Copy,
  LoaderCircle,
  Laptop,
  Monitor,
  MousePointerClick,
  Network,
  Plus,
  Plug,
  RefreshCw,
  Send,
  Settings,
  ShieldAlert,
  Unplug,
  X,
} from "lucide-react";
import ShortcutRecorder from "./ShortcutRecorder";
import { describeTrigger, type Trigger as SwitchTrigger } from "./shortcuts";
import appIcon from "../brand/symbol/inputinsync-symbol-dark.png";

type TransportMode = "tailscale" | "lan_vpn";

interface SwitchPreset {
  id: string;
  label: string;
  trigger: SwitchTrigger;
}

interface PeerDevice {
  id: string;
  name: string;
  os: string;
  edge: "Left" | "Right" | "Top" | "Bottom";
  connected: boolean;
  paired: boolean;
  address: string;
  latencyMs: number;
  resolution: string;
  lastSeenEpochMs?: number;
  autoConnect?: boolean;
  needsUpdate?: boolean;
  /** Paired for tabs and text only. */
  shareOnly?: boolean;
}

interface TailnetDevice {
  name: string;
  os: string;
  address: string;
  blocked: boolean;
}

interface PermissionsStatus {
  accessibility: boolean;
  screenRecording: boolean;
  inputMonitoring: boolean;
}

interface HandoffWarning {
  appName: string;
  url: string;
  message: string;
}

interface PairingRequest {
  id: number;
  deviceName: string;
  hostOs: string;
  address: string;
  shareOnly: boolean;
  remote: boolean;
}

interface HubSnapshot {
  deviceName: string;
  hostOs: string;
  localResolution: string;
  transportMode: TransportMode;
  lanInterfaces: string[];
  selectedLanIp: string;
  tailscaleAddress: string;
  port: number;
  token: string;
  shareUrl: string;
  peers: PeerDevice[];
  activePointerPeerId: string | null;
  remoteUnlock: boolean;
  switchTrigger: SwitchTrigger;
  secondaryHotkey: SwitchTrigger;
  tabSend: { shortcut: SwitchTrigger; textShortcut: SwitchTrigger };
  doubleClickWindowMs: number;
  switchPresets: SwitchPreset[];
  clipboardSync: boolean;
  warpSound: boolean;
  sharedControl: boolean;
  edgeResistance: "off" | "low" | "medium" | "high";
  warpVolume: number;
  permissions: PermissionsStatus;
  handoffWarning: HandoffWarning | null;
  lastError: string | null;
  remotes: { id: string; name: string }[];
  pairingRequest: PairingRequest | null;
  awaitingPeerId: string | null;
  tailscaleRunning: boolean;
  tailnetDevices: TailnetDevice[];
  scanning: boolean;
  scanDone: number;
  scanTotal: number;
}

const DEFAULT_PRESETS: SwitchPreset[] = [
  {
    id: "double_middle",
    label: "Double Middle Click",
    trigger: { kind: "mouse_button", button: 2, clicks: 2, modifiers: 0 },
  },
  {
    id: "single_middle",
    label: "Middle Click",
    trigger: { kind: "mouse_button", button: 2, clicks: 1, modifiers: 0 },
  },
  {
    id: "mod_middle",
    label: "⌘ / Ctrl + Middle Click",
    trigger: { kind: "mouse_button", button: 2, clicks: 1, modifiers: 8 },
  },
  {
    id: "side_back",
    label: "Side Button 4 (Back)",
    trigger: { kind: "mouse_button", button: 3, clicks: 1, modifiers: 0 },
  },
  {
    id: "side_forward",
    label: "Side Button 5 (Forward)",
    trigger: { kind: "mouse_button", button: 4, clicks: 1, modifiers: 0 },
  },
  {
    id: "ctrl_alt_s",
    label: "Ctrl + Alt + S",
    trigger: { kind: "key_combo", hid_usage: 0x16, modifiers: 5, double_tap: false },
  },
  {
    id: "double_alt",
    label: "Double-Tap Option / Alt",
    trigger: { kind: "key_combo", hid_usage: 0, modifiers: 4, double_tap: true },
  },
  {
    id: "disabled",
    label: "Disabled (Edge Only)",
    trigger: { kind: "disabled" },
  },
];

// Shown only until the first answer from the core; never made-up devices.
const FALLBACK_STATE: HubSnapshot = {
  deviceName: "",
  hostOs: "",
  localResolution: "",
  transportMode: "lan_vpn",
  lanInterfaces: [],
  selectedLanIp: "",
  tailscaleAddress: "",
  port: 7444,
  token: "",
  shareUrl: "",
  peers: [],
  remotes: [],
  activePointerPeerId: null,
  remoteUnlock: true,
  switchTrigger: DEFAULT_PRESETS[0].trigger,
  secondaryHotkey: DEFAULT_PRESETS[5].trigger,
  tabSend: { shortcut: { kind: "disabled" }, textShortcut: { kind: "disabled" } },
  doubleClickWindowMs: 320,
  switchPresets: DEFAULT_PRESETS,
  clipboardSync: true,
  warpSound: true,
  sharedControl: true,
  edgeResistance: "medium",
  warpVolume: 100,
  permissions: { accessibility: true, screenRecording: true, inputMonitoring: true },
  handoffWarning: null,
  lastError: null,
  pairingRequest: null,
  awaitingPeerId: null,
  tailscaleRunning: false,
  tailnetDevices: [],
  scanning: false,
  scanDone: 0,
  scanTotal: 0,
};

function networkLabel(address: string): string {
  const host = address.slice(0, address.lastIndexOf(":"));
  const [a, b] = host.split(".").map(Number);
  return host.endsWith(".ts.net") || (a === 100 && b >= 64 && b < 128) ? "Tailscale" : "LAN";
}

function formatTriggerLabel(t: SwitchTrigger, presets: SwitchPreset[], mac: boolean): string {
  const preset = presets.find((p) => JSON.stringify(p.trigger) === JSON.stringify(t));
  if (preset) return preset.label;
  if (t.kind === "disabled") return "Edge Only";
  return describeTrigger(t, mac);
}

async function callTauri<T>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  try {
    return await invoke<T>(cmd, args);
  } catch {
    return null;
  }
}

async function callTauriResult<T>(
  cmd: string,
  args?: Record<string, unknown>
): Promise<{ ok: true; data: T } | { ok: false; error: string }> {
  try {
    const data = await invoke<T>(cmd, args);
    return { ok: true, data };
  } catch (err) {
    return { ok: false, error: typeof err === "string" ? err : String(err) };
  }
}

export default function App() {
  const [hub, setHub] = useState<HubSnapshot>(FALLBACK_STATE);
  const update = useUpdateStatus();
  const [copied, setCopied] = useState(false);
  const [rotating, setRotating] = useState(false);
  const [showInterfaces, setShowInterfaces] = useState(false);
  const [showSwitchMenu, setShowSwitchMenu] = useState(false);
  const [requestedPeerId, setRequestedPeerId] = useState<string | null>(null);
  const [showAddPeer, setShowAddPeer] = useState(false);
  const [manualAddr, setManualAddr] = useState("");
  const [manualBusy, setManualBusy] = useState(false);
  const [typeAddress, setTypeAddress] = useState(false);
  const [uiError, setUiError] = useState<string | null>(null);
  const [viewingStats, setViewingStats] = useState(false);
  // Counts requests from the tray menu, each of which undoes "Later".
  const [updateAsked, setUpdateAsked] = useState(0);

  useEffect(() => {
    const sync = () => {
      callTauri<HubSnapshot>("get_hub_state").then((res) => {
        if (res) setHub(res);
      });
    };
    sync();
    const timer = setInterval(sync, hub.scanning ? 300 : 1000);
    return () => clearInterval(timer);
  }, [hub.scanning]);

  // The tray menu opens this window at the right place.
  useEffect(() => {
    const target = window as { __hub?: (action: string) => void };
    target.__hub = (action) => {
      if (action === "showUpdate") setUpdateAsked((n) => n + 1);
      if (action !== "addDevice") return;
      setViewingStats(false);
      setTypeAddress(false);
      setShowAddPeer(true);
      callTauri<HubSnapshot>("scan_network").then((res) => {
        if (res) setHub(res);
      });
    };
    return () => {
      delete target.__hub;
    };
  }, []);

  const connectedCount = hub.peers.filter((p) => p.connected).length;
  // Devices for keyboard and mouse, apart from those that only take tabs and text.
  const controlPeers = hub.peers.filter((p) => !p.shareOnly);
  const sharePeers = hub.peers.filter((p) => p.shareOnly);
  const primaryPeer = controlPeers.find((p) => p.paired) ?? controlPeers[0];
  const isPeerLeft = primaryPeer?.edge === "Left";

  const handleTransport = async (mode: TransportMode) => {
    setShowInterfaces(false);
    const res = await callTauri<HubSnapshot>("set_transport", { mode });
    if (res) setHub(res);
    await handleScan();
  };

  const handleScan = async () => {
    const res = await callTauri<HubSnapshot>("scan_network");
    if (res) setHub(res);
  };

  const handleAddDevice = async () => {
    setTypeAddress(false);
    setShowAddPeer((open) => !open);
    if (!showAddPeer) await handleScan();
  };

  const handleSelectLanIp = async (ip: string) => {
    setShowInterfaces(false);
    const res = await callTauri<HubSnapshot>("select_lan_ip", { ip });
    if (res) setHub(res);
  };

  const handleRotate = async () => {
    setRotating(true);
    const res = await callTauri<HubSnapshot>("rotate_token");
    if (res) setHub(res);
    setTimeout(() => setRotating(false), 260);
  };

  const handleCopy = async () => {
    await navigator.clipboard?.writeText(hub.shareUrl);
    setCopied(true);
    setTimeout(() => setCopied(false), 1400);
  };

  const handlePair = async (peer: PeerDevice, shareOnly: boolean) => {
    setUiError(null);
    setRequestedPeerId(peer.id);
    const res = await callTauriResult<HubSnapshot>("request_pairing", {
      peerId: peer.id,
      shareOnly,
    });
    setRequestedPeerId(null);
    if (res.ok) {
      setHub(res.data);
    } else {
      setUiError(res.error);
    }
  };

  const handleShareOnly = async (peerId: string) => {
    const res = await callTauri<HubSnapshot>("make_share_only", { peerId });
    if (res) setHub(res);
  };

  const handleTogglePeer = async (peer: PeerDevice) => {
    setUiError(null);
    if (!peer.paired) {
      await handlePair(peer, false);
      return;
    }
    const res = await callTauriResult<HubSnapshot>("toggle_peer", { peerId: peer.id });
    if (res.ok) {
      setHub(res.data);
    } else {
      setUiError(res.error);
    }
  };

  const handlePairingResponse = async (requestId: number, approve: boolean) => {
    const res = await callTauri<HubSnapshot>("respond_pairing", { requestId, approve });
    if (res) setHub(res);
  };

  const handleCancelPairing = async () => {
    setRequestedPeerId(null);
    const res = await callTauri<HubSnapshot>("cancel_pairing");
    if (res) setHub(res);
  };

  const handleAddManualPeer = async (e?: React.FormEvent) => {
    e?.preventDefault();
    if (!manualAddr.trim() || manualBusy) return;
    setManualBusy(true);
    setUiError(null);
    const res = await callTauriResult<HubSnapshot>("add_manual_peer", {
      address: manualAddr.trim(),
    });
    setManualBusy(false);
    if (res.ok) {
      setHub(res.data);
      setManualAddr("");
      setShowAddPeer(false);
    } else {
      setUiError(res.error);
    }
  };

  const handleRemovePeer = async (peerId: string) => {
    const res = await callTauri<HubSnapshot>("remove_peer", { peerId });
    if (res) setHub(res);
  };

  const handleDismissError = async () => {
    setUiError(null);
    const res = await callTauri<HubSnapshot>("dismiss_error");
    if (res) setHub(res);
  };

  const handleFlipEdge = async (peerId: string) => {
    const res = await callTauri<HubSnapshot>("flip_peer_edge", { peerId });
    if (res) setHub(res);
  };

  const handleApplyPreset = async (presetId: string) => {
    const res = await callTauri<HubSnapshot>("apply_switch_preset", { presetId });
    if (res) setHub(res);
    setShowSwitchMenu(false);
  };

  const handleDoubleClickWindow = async (ms: number) => {
    const res = await callTauri<HubSnapshot>("set_double_click_window", { ms });
    if (res) setHub(res);
  };

  const handleUpdatePrefs = async (
    patch: Partial<{
      remoteUnlock: boolean;
      clipboardSync: boolean;
      warpSound: boolean;
      sharedControl: boolean;
      edgeResistance: HubSnapshot["edgeResistance"];
      warpVolume: number;
    }>
  ) => {
    const res = await callTauri<HubSnapshot>("set_preferences", {
      remoteUnlock: patch.remoteUnlock ?? hub.remoteUnlock,
      clipboardSync: patch.clipboardSync ?? hub.clipboardSync,
      warpSound: patch.warpSound ?? hub.warpSound,
      sharedControl: patch.sharedControl ?? hub.sharedControl,
      edgeResistance: patch.edgeResistance ?? hub.edgeResistance,
      warpVolume: patch.warpVolume ?? hub.warpVolume,
    });
    if (res) setHub(res);
  };

  const handleOpenAccessibility = async () => {
    await callTauri("open_permission_guide", { kind: "all" });
  };

  const handleSendActiveBrowser = async () => {
    const res = await callTauri<HubSnapshot>("handoff_active_browser");
    if (res) setHub(res);
  };

  const handleOpenDefaultBrowser = async (url: string) => {
    const res = await callTauri<HubSnapshot>("open_default_browser", { url });
    if (res) setHub(res);
  };

  const handleRemoveRemote = async (remoteId: string) => {
    const res = await callTauri<HubSnapshot>("remove_remote", { remoteId });
    if (res) setHub(res);
  };

  const handleDismissWarning = async () => {
    const res = await callTauri<HubSnapshot>("dismiss_warning");
    if (res) setHub(res);
  };

  const addressLabel =
    hub.transportMode === "tailscale"
      ? hub.tailscaleRunning
        ? `Tailscale · ${hub.tailscaleAddress} :${hub.port}`
        : "Tailscale is not running"
      : `LAN · ${hub.selectedLanIp} :${hub.port}`;
  const awaitingPeerId = requestedPeerId ?? hub.awaitingPeerId;
  const newPeers = hub.peers.filter((p) => !p.paired);
  const askForAddress = !hub.scanning && (typeAddress || newPeers.length === 0);
  const silentDevices = hub.transportMode === "tailscale" ? hub.tailnetDevices : [];

  const activeTriggerLabel = formatTriggerLabel(
    hub.switchTrigger,
    hub.switchPresets,
    hub.hostOs === "macos"
  );

  // Anything waiting for an answer is on the hub.
  const showStats = viewingStats && !hub.pairingRequest && !hub.handoffWarning;

  const selectTab = (tab: Tab) => {
    setViewingStats(tab === "stats");
    // Coming back to the network already in use changes nothing.
    if (tab !== "stats" && !(showStats && tab === hub.transportMode)) handleTransport(tab);
  };

  return (
    <main
      className={`min-h-screen w-full bg-dark-surface text-dark-on-surface p-page-margin flex flex-col gap-gutter-md select-none relative ${
        showStats ? "" : "justify-between"
      }`}
    >
      {/* Kept together so the tabs stay put from screen to screen. */}
      <div className="flex flex-col gap-gutter-md">
      {/* Top Bar */}
      <header className="flex items-center justify-between gap-gutter-sm">
        <div className="flex items-center gap-gutter-sm min-w-0">
          <img
            src={appIcon}
            alt="InputInSync"
            className="w-7 h-7 object-contain shrink-0"
          />
          <span className="text-headline-sm text-dark-on-surface tracking-tight truncate">
            InputInSync
          </span>
        </div>

        <div className="flex items-center gap-gutter-sm shrink-0">
          <span
            role="status"
            className="inline-flex items-center gap-1.5 px-gutter-sm py-1 rounded-full bg-success-container text-on-success-container border border-success/30 text-label-sm shrink-0"
          >
            <span className="w-1.5 h-1.5 rounded-full bg-success" aria-hidden="true" />
            <span>{connectedCount} connected</span>
          </span>

          <button
            type="button"
            onClick={() => callTauri("open_settings")}
            title="Settings (⌘,)"
            aria-label="Open Settings"
            className="p-1.5 rounded-full bg-dark-surface-container-low border border-dark-outline-variant text-dark-on-surface-variant hover:text-dark-on-surface transition-colors"
          >
            <Settings className="w-3.5 h-3.5" />
          </button>
        </div>
      </header>

      <TabBar
        selected={showStats ? "stats" : hub.transportMode}
        transport={hub.transportMode}
        onSelect={selectTab}
      />
      <UpdateBanner key={updateAsked} status={update} />
      </div>

      {showStats ? (
        <Statistics />
      ) : (
        <>
      {/* Incoming pairing request */}
      {hub.pairingRequest && (
        <div className="fixed inset-0 z-50 bg-black/70 flex items-center justify-center p-page-margin">
          <div
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="pairing-request-title"
            aria-describedby="pairing-request-detail"
            className="w-full max-w-sm rounded-lg bg-dark-surface-container-highest border border-warning/60 p-gutter-lg flex flex-col gap-gutter-md shadow-2xl"
          >
            <ShieldAlert className="w-7 h-7 text-warning" aria-hidden="true" />
            <h2 id="pairing-request-title" className="text-headline-sm text-dark-on-surface break-words">
              {hub.pairingRequest.remote
                ? `Let ${hub.pairingRequest.deviceName} control this device from a phone?`
                : hub.pairingRequest.shareOnly
                ? `Let ${hub.pairingRequest.deviceName} send tabs and text here?`
                : `Allow ${hub.pairingRequest.deviceName} to control this device?`}
            </h2>
            <p id="pairing-request-detail" className="text-body-sm text-dark-on-surface-variant">
              {hub.pairingRequest.remote
                ? "It will be able to see this screen, move the mouse, type, manage apps and use the clipboard, at any time until you remove it."
                : hub.pairingRequest.shareOnly
                ? "It can only send you tabs and text. It cannot control this device or read your clipboard."
                : "It will be able to move the mouse, type and share the clipboard here."}{" "}
              Approve only if you started this request.
              <span className="block font-mono text-mono-sm mt-1">
                {hub.pairingRequest.hostOs} · {hub.pairingRequest.address}
              </span>
            </p>
            <div className="flex items-center justify-end gap-gutter-sm">
              <button
                type="button"
                autoFocus
                onClick={() => handlePairingResponse(hub.pairingRequest!.id, false)}
                className="px-gutter-md py-1.5 rounded border border-dark-outline-variant text-label-md text-dark-on-surface"
              >
                Deny
              </button>
              <button
                type="button"
                onClick={() => handlePairingResponse(hub.pairingRequest!.id, true)}
                className="px-gutter-md py-1.5 rounded bg-warning text-on-warning text-label-md hover:opacity-90"
              >
                Approve
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Guided Accessibility Banner (macOS) */}
      {(!hub.permissions.accessibility || !hub.permissions.inputMonitoring) && (
        <div className="rounded-md bg-warning-container border border-warning/40 px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm">
          <div className="flex items-center gap-2 min-w-0">
            <ShieldAlert className="w-4 h-4 text-warning shrink-0" />
            <span className="text-body-sm text-on-warning-container">
              {hub.permissions.accessibility
                ? "Allow Input Monitoring to share your keyboard, then reopen"
                : "Grant Accessibility to enable screen-edge & mouse-keybind KVM"}
            </span>
          </div>
          <button
            type="button"
            onClick={
              hub.permissions.accessibility
                ? () => callTauri("request_permission", { kind: "input_monitoring" })
                : handleOpenAccessibility
            }
            className="shrink-0 px-2.5 py-1 rounded bg-warning text-on-warning text-label-sm hover:opacity-90"
          >
            Open Settings
          </button>
        </div>
      )}

      {/* Share This Device Card */}
      <article className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-gutter-md flex items-center justify-between gap-gutter-md relative">
        <div className="flex flex-col gap-gutter-sm min-w-0 flex-1">
          <h2 className="text-headline-sm text-dark-on-surface">Share This Device</h2>

          <div className="flex flex-col gap-0.5 relative">
            <span className="text-body-md text-dark-on-surface font-medium truncate">
              {hub.deviceName}
            </span>
            <button
              type="button"
              onClick={() =>
                hub.transportMode === "lan_vpn" && setShowInterfaces((prev) => !prev)
              }
              className="inline-flex items-center gap-1.5 text-left font-mono text-mono-sm text-dark-on-surface-variant hover:text-dark-on-surface tabular-nums transition-colors duration-100 min-w-0"
            >
              <Network className="w-3.5 h-3.5 text-dark-secondary shrink-0" />
              <span className="truncate">{addressLabel}</span>
              {hub.transportMode === "lan_vpn" && hub.lanInterfaces.length > 1 && (
                <ChevronDown className="w-3.5 h-3.5 shrink-0" />
              )}
            </button>

            {showInterfaces && hub.lanInterfaces.length > 1 && (
              <div className="absolute left-0 top-11 z-20 w-56 rounded-md bg-dark-surface-container-highest border border-dark-outline-variant p-1 shadow-lg">
                {hub.lanInterfaces.map((ip) => (
                  <button
                    key={ip}
                    type="button"
                    onClick={() => handleSelectLanIp(ip)}
                    className="w-full text-left px-2.5 py-1.5 rounded text-mono-sm font-mono flex items-center justify-between hover:bg-dark-surface-container-high"
                  >
                    <span>{ip}</span>
                    {ip === hub.selectedLanIp && (
                      <Check className="w-3.5 h-3.5 text-dark-primary" />
                    )}
                  </button>
                ))}
              </div>
            )}
          </div>

          <div className="flex items-center gap-gutter-sm pt-0.5">
            <button
              type="button"
              onClick={handleCopy}
              className="inline-flex items-center justify-center gap-1.5 h-9 px-gutter-md rounded bg-dark-primary-container text-dark-on-primary-container text-label-md hover:opacity-90 active:scale-[0.98] transition-opacity duration-100"
            >
              {copied ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
              <span>{copied ? "Copied" : "Copy Link"}</span>
            </button>

            <button
              type="button"
              aria-label="Make a new phone link"
              title="Make a new phone link"
              onClick={handleRotate}
              className="inline-flex items-center justify-center w-9 h-9 rounded bg-dark-surface-container-high text-dark-on-surface-variant border border-dark-outline-variant hover:text-dark-on-surface hover:bg-dark-surface-container-highest transition-colors duration-100"
            >
              <RefreshCw
                className={`w-4 h-4 transition-transform duration-200 ${
                  rotating ? "rotate-180" : ""
                }`}
              />
            </button>
          </div>
        </div>

        <div
          className="shrink-0 p-2 rounded-md bg-white border border-dark-outline-variant flex items-center justify-center"
          aria-label="Pairing QR code"
          title={hub.shareUrl}
        >
          <QRCodeSVG value={hub.shareUrl} size={84} bgColor="#FFFFFF" fgColor="#141312" />
        </div>
      </article>

      {/* My Devices & Screen Layout Card */}
      <article className="rounded-lg bg-dark-surface-container border border-dark-outline-variant p-gutter-md flex flex-col gap-gutter-sm relative">
        <header className="flex items-center justify-between gap-gutter-sm">
          <h2 className="text-headline-sm text-dark-on-surface">My Devices</h2>
          <div className="flex items-center gap-2">
            <span className="font-mono text-mono-sm text-dark-on-surface-variant tabular-nums">
              {controlPeers.length + 1} {controlPeers.length === 0 ? "screen" : "screens"}
            </span>
            <button
              type="button"
              onClick={handleScan}
              disabled={hub.scanning}
              title="Search again"
              aria-label="Search again"
              className="inline-flex items-center justify-center w-6 h-6 rounded bg-dark-surface-container-high border border-dark-outline-variant text-dark-on-surface hover:bg-dark-surface-container-highest transition-colors"
            >
              <RefreshCw
                className={`w-3 h-3 ${hub.scanning ? "animate-spin motion-reduce:animate-none" : ""}`}
              />
            </button>
            <button
              type="button"
              onClick={handleAddDevice}
              aria-expanded={showAddPeer}
              className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-dark-surface-container-high border border-dark-outline-variant text-label-sm text-dark-on-surface hover:bg-dark-surface-container-highest transition-colors"
            >
              <Plus className="w-3 h-3" />
              <span>Add Device</span>
            </button>
          </div>
        </header>

        {hub.scanning && (
          <div role="status" className="flex flex-col gap-1">
            <span className="text-body-sm text-dark-on-surface-variant">
              Searching your network and Tailscale…
            </span>
            <div
              role="progressbar"
              aria-label="Device search"
              aria-valuemin={0}
              aria-valuemax={hub.scanTotal || 1}
              aria-valuenow={hub.scanDone}
              className="h-1 rounded-full bg-dark-surface-container-highest overflow-hidden"
            >
              <div
                className="h-full bg-dark-primary transition-[width] duration-300 motion-reduce:transition-none"
                style={{ width: `${hub.scanTotal ? (100 * hub.scanDone) / hub.scanTotal : 5}%` }}
              />
            </div>
          </div>
        )}

        {showAddPeer && !hub.scanning && !askForAddress && (
          <div
            role="status"
            className="flex items-center justify-between gap-2 px-gutter-md py-2 rounded-md bg-dark-surface-container-lowest border border-dark-primary-container/50 text-body-sm"
          >
            <span>
              Found {newPeers.length} new {newPeers.length === 1 ? "device" : "devices"}. Press
              Connect, or Share only.
            </span>
            <button
              type="button"
              onClick={() => setTypeAddress(true)}
              className="shrink-0 underline text-label-sm text-dark-on-surface-variant rounded"
            >
              Not listed?
            </button>
          </div>
        )}

        {showAddPeer && askForAddress && (
          <form
            onSubmit={handleAddManualPeer}
            className="flex flex-col gap-1.5 px-gutter-md py-2 rounded-md bg-dark-surface-container-lowest border border-dark-primary-container/50"
          >
            <label htmlFor="device-address" className="text-body-sm text-dark-on-surface">
              {typeAddress ? "Type" : "Nothing new found. Type"} its IP address or name:
            </label>
            <div className="flex items-center gap-2">
              <Network className="w-3.5 h-3.5 text-dark-primary shrink-0" />
              <input
                id="device-address"
                type="text"
                autoFocus
                value={manualAddr}
                onChange={(e) => setManualAddr(e.target.value)}
                placeholder="192.168.1.50 or my-mac"
                className="flex-1 min-w-0 bg-transparent text-xs font-mono text-dark-on-surface rounded"
              />
              <button
                type="submit"
                disabled={manualBusy || !manualAddr.trim()}
                className="px-2.5 py-1 rounded bg-dark-primary-container text-dark-on-primary-container text-label-sm disabled:opacity-60"
              >
                {manualBusy ? "Checking…" : "Add"}
              </button>
            </div>
          </form>
        )}

        {(uiError || hub.lastError) && (
          <div className="flex items-center justify-between gap-2 px-gutter-md py-1.5 rounded-md bg-amber-500/10 border border-amber-500/30 text-amber-200 text-xs">
            <span className="break-words min-w-0">{uiError || hub.lastError}</span>
            <button
              type="button"
              onClick={handleDismissError}
              aria-label="Dismiss connection error"
              className="shrink-0 p-0.5 rounded hover:bg-white/10"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        )}

        {hub.peers.length === 0 && silentDevices.length === 0 && !hub.scanning && (
          <div className="rounded-md bg-dark-surface-container-low border border-dashed border-dark-outline-variant px-gutter-md py-gutter-sm flex flex-col items-start gap-1.5">
            <div className="text-body-md text-dark-on-surface font-medium">No devices found</div>
            <p className="text-[11px] text-dark-on-surface-variant">
              {hub.transportMode === "tailscale" && !hub.tailscaleRunning
                ? "Tailscale is not running here. Start it, then search again."
                : "Open InputInSync on your other PC or Mac and allow it through the firewall."}
            </p>
            <button
              type="button"
              onClick={handleScan}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded border border-dark-outline-variant text-label-sm text-dark-on-surface hover:bg-dark-surface-container-high"
            >
              <RefreshCw className="w-3.5 h-3.5" aria-hidden="true" />
              Search again
            </button>
          </div>
        )}

        {controlPeers.map((peer) => (
          <div key={peer.id} className="flex flex-col gap-1.5">
            <div className="flex flex-wrap items-center justify-between gap-gutter-sm rounded-md bg-dark-surface-container-low border border-dark-outline-variant px-gutter-md py-gutter-sm">
              <div className="flex flex-1 items-center gap-gutter-sm min-w-[200px]">
                <span
                  role="status"
                  className={`inline-block w-2 h-2 rounded-full shrink-0 ${
                    peer.connected ? "bg-success" : "bg-dark-outline"
                  }`}
                />
                <div className="min-w-0">
                  <div className="text-body-md text-dark-on-surface font-medium truncate">
                    {peer.name} ·{" "}
                    {hub.activePointerPeerId === peer.id
                      ? "Active Pointer"
                      : peer.connected
                        ? "Connected"
                        : peer.paired
                          ? peer.autoConnect
                            ? "Connecting…"
                            : "Disconnected"
                          : "Unpaired"}
                  </div>
                  <div className="font-mono text-mono-sm text-dark-on-surface-variant tabular-nums truncate">
                    {peer.needsUpdate
                        ? "Update InputInSync on this device"
                        : `${peer.os} · ${networkLabel(peer.address)} · ${peer.latencyMs} ms · ${peer.edge}`}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1.5 shrink-0 ml-auto">
                <button
                  type="button"
                  onClick={() => handleTogglePeer(peer)}
                  disabled={awaitingPeerId !== null || peer.needsUpdate}
                  aria-label={`${awaitingPeerId === peer.id ? "Waiting to connect to" : peer.paired && peer.autoConnect ? "Disconnect from" : "Connect to"} ${peer.name}`}
                  className={`inline-flex items-center justify-center gap-1.5 px-gutter-md py-1.5 rounded border text-label-md transition-colors duration-100 disabled:opacity-60 ${
                    peer.paired && peer.autoConnect
                      ? "bg-danger-container text-on-danger-container border-danger/50 hover:bg-danger hover:text-on-danger"
                      : "bg-success-container text-on-success-container border-success/40 hover:bg-success hover:text-on-success"
                  }`}
                >
                  {awaitingPeerId === peer.id ? (
                    <LoaderCircle className="w-3.5 h-3.5 animate-spin" aria-hidden="true" />
                  ) : peer.paired && peer.autoConnect ? (
                    <Unplug className="w-3.5 h-3.5" aria-hidden="true" />
                  ) : (
                    <Plug className="w-3.5 h-3.5" aria-hidden="true" />
                  )}
                  {awaitingPeerId === peer.id
                    ? "Waiting…"
                    : peer.paired && peer.autoConnect
                      ? "Disconnect"
                      : "Connect"}
                </button>
                <button
                  type="button"
                  onClick={() =>
                    peer.paired ? handleShareOnly(peer.id) : handlePair(peer, true)
                  }
                  disabled={awaitingPeerId !== null || peer.needsUpdate}
                  title={
                    peer.paired
                      ? "Keep for tabs and text only"
                      : "Pair for tabs and text only, without control"
                  }
                  aria-label={`Use ${peer.name} for tabs and text only`}
                  className="inline-flex items-center justify-center gap-1 px-2 py-1.5 rounded border border-dark-outline-variant text-label-sm text-dark-on-surface-variant hover:text-dark-on-surface hover:bg-dark-surface-container-high disabled:opacity-60"
                >
                  <Send className="w-3.5 h-3.5" aria-hidden="true" />
                  Share only
                </button>
                <button
                  type="button"
                  onClick={() => handleRemovePeer(peer.id)}
                  title="Remove device"
                  aria-label={`Remove ${peer.name}`}
                  className="inline-flex items-center justify-center w-7 h-7 rounded border border-dark-outline-variant text-dark-on-surface-variant hover:text-dark-on-surface hover:bg-dark-surface-container-high transition-colors"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>

            {awaitingPeerId === peer.id && (
              <div
                role="status"
                className="flex items-center justify-between gap-2 px-gutter-md py-2 rounded-md bg-warning-container border border-warning/40 text-on-warning-container"
              >
                <span className="text-body-sm">
                  Now click <strong>Approve</strong> on {peer.name}. Waiting for it…
                </span>
                <button
                  type="button"
                  onClick={handleCancelPairing}
                  className="shrink-0 px-2.5 py-1 rounded border border-warning/40 text-label-sm"
                >
                  Cancel
                </button>
              </div>
            )}
          </div>
        ))}

        {sharePeers.length > 0 && (
          <section aria-label="Tabs and text only" className="flex flex-col gap-1.5">
            <h3 className="text-label-sm text-dark-on-surface-variant">Tabs and text only</h3>
            {sharePeers.map((peer) => (
              <div
                key={peer.id}
                className="flex items-center justify-between gap-gutter-sm rounded-md bg-dark-surface-container-low border border-dark-outline-variant px-gutter-md py-gutter-sm"
              >
                <div className="min-w-0">
                  <div className="text-body-md text-dark-on-surface font-medium truncate">
                    {peer.name}
                  </div>
                  <div className="font-mono text-mono-sm text-dark-on-surface-variant truncate">
                    {awaitingPeerId === peer.id
                      ? `Approve on ${peer.name}…`
                      : `${peer.os} · ${networkLabel(peer.address)}`}
                  </div>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  {awaitingPeerId === peer.id ? (
                    <button
                      type="button"
                      onClick={handleCancelPairing}
                      className="px-2 py-1.5 rounded border border-warning/40 text-label-sm"
                    >
                      Cancel
                    </button>
                  ) : (
                    <button
                      type="button"
                      onClick={() => handlePair(peer, false)}
                      disabled={awaitingPeerId !== null}
                      title="Ask to share keyboard and mouse; it is approved on that device"
                      className="px-2 py-1.5 rounded border border-dark-outline-variant text-label-sm text-dark-on-surface-variant hover:text-dark-on-surface disabled:opacity-60"
                    >
                      Allow control
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => handleRemovePeer(peer.id)}
                    title="Remove device"
                    aria-label={`Remove ${peer.name}`}
                    className="inline-flex items-center justify-center w-7 h-7 rounded border border-dark-outline-variant text-dark-on-surface-variant hover:text-dark-on-surface hover:bg-dark-surface-container-high"
                  >
                    <X className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </section>
        )}

        {hub.remotes.length > 0 && (
          <section aria-label="Phones" className="flex flex-col gap-1.5">
            <h3 className="text-label-sm text-dark-on-surface-variant">Phones</h3>
            {hub.remotes.map((phone) => (
              <div
                key={phone.id}
                className="flex items-center justify-between gap-gutter-sm rounded-md bg-dark-surface-container-low border border-dark-outline-variant px-gutter-md py-gutter-sm"
              >
                <div className="min-w-0">
                  <div className="text-body-md text-dark-on-surface font-medium truncate">
                    {phone.name}
                  </div>
                  <div className="font-mono text-mono-sm text-dark-on-surface-variant truncate">
                    Android remote
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => handleRemoveRemote(phone.id)}
                  title="Remove phone"
                  aria-label={`Remove ${phone.name}`}
                  className="inline-flex items-center justify-center w-7 h-7 shrink-0 rounded border border-dark-outline-variant text-dark-on-surface-variant hover:text-dark-on-surface hover:bg-dark-surface-container-high"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            ))}
          </section>
        )}

        {silentDevices.length > 0 && (
          <details open={hub.peers.length === 0} className="flex flex-col gap-1.5">
            <summary className="text-label-sm text-dark-on-surface-variant cursor-pointer rounded">
              On your Tailscale, not replying ({silentDevices.length})
            </summary>
            <ul className="mt-1.5 flex flex-col gap-1 max-h-36 overflow-y-auto">
              {silentDevices.map((device) => (
                <li
                  key={device.address}
                  className="rounded-md border border-dashed border-dark-outline-variant px-gutter-md py-1.5"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-body-sm text-dark-on-surface truncate">
                      {device.name}
                    </span>
                    <span className="font-mono text-[11px] text-dark-on-surface-variant shrink-0">
                      {device.os} · {device.address}
                    </span>
                  </div>
                  <div className="text-[11px] text-warning">
                    {device.blocked
                      ? "No reply: InputInSync is closed there, or its firewall blocks it"
                      : "Online, but InputInSync is not open there"}
                  </div>
                </li>
              ))}
            </ul>
            <p className="text-[11px] text-dark-on-surface-variant">
              Open InputInSync on it and allow incoming connections. It then appears above.
            </p>
          </details>
        )}

        {/* Monitor Arrangement Mini-Canvas */}
        {primaryPeer?.paired && (
          <div className="relative overflow-hidden rounded-md bg-dark-surface-container-lowest border border-dark-outline-variant p-gutter-md flex flex-col gap-gutter-sm">
            <div className={primaryPeer.connected ? "" : "opacity-40 grayscale"}>
            <div
              className={`flex items-center justify-center gap-0 py-1 ${
                isPeerLeft ? "flex-row-reverse" : "flex-row"
              }`}
            >
              <div className="w-[126px] h-[74px] rounded bg-dark-surface-container-high border border-dark-primary flex flex-col items-center justify-center gap-0.5 select-none px-2">
                <Laptop className="w-4 h-4 text-dark-primary" />
                <span className="text-label-sm text-dark-on-surface truncate max-w-full">
                  {hub.hostOs === "macos" ? "MacBook" : "This PC"}
                </span>
                <span className="font-mono text-mono-sm text-dark-on-surface-variant tabular-nums">
                  {hub.localResolution}
                </span>
              </div>

              <button
                type="button"
                onClick={() => handleFlipEdge(primaryPeer.id)}
                disabled={!primaryPeer.connected}
                title="Click to flip monitor handoff side (Left / Right)"
                className="flex flex-col items-center justify-center px-2 gap-0.5 group disabled:cursor-not-allowed"
              >
                <div className="w-0.5 h-4 bg-dark-secondary rounded-full group-hover:bg-dark-primary transition-colors" />
                <ArrowLeftRight className="w-4 h-4 text-dark-secondary group-hover:text-dark-primary transition-colors" />
                <div className="w-0.5 h-4 bg-dark-secondary rounded-full group-hover:bg-dark-primary transition-colors" />
              </button>

              <div className="w-[144px] h-[80px] rounded bg-dark-surface-container border border-dark-secondary flex flex-col items-center justify-center gap-0.5 select-none px-2">
                <Monitor className="w-4 h-4 text-dark-secondary" />
                <span className="text-label-sm text-dark-on-surface truncate max-w-full">
                  {primaryPeer.name}
                </span>
                <span className="font-mono text-mono-sm text-dark-on-surface-variant tabular-nums">
                  {primaryPeer.resolution}
                </span>
              </div>
            </div>

            <div className="flex items-center justify-between gap-2 text-dark-on-surface-variant">
              <div className="flex items-center gap-2.5 text-body-sm min-w-0">
                <button
                  type="button"
                  onClick={() => {
                    setShowSwitchMenu((prev) => !prev);
                  }}
                  disabled={!primaryPeer.connected}
                  className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-dark-surface-container-high border border-dark-outline-variant text-dark-primary hover:border-dark-primary transition-colors truncate max-w-[175px] disabled:cursor-not-allowed"
                  title="Configure Mouse / Keyboard Switch Binding"
                >
                  <MousePointerClick className="w-3.5 h-3.5 shrink-0" />
                  <span className="truncate">{activeTriggerLabel}</span>
                  <ChevronDown className="w-3 h-3 shrink-0" />
                </button>
                <button
                  type="button"
                  onClick={() => handleUpdatePrefs({ clipboardSync: !hub.clipboardSync })}
                  disabled={!primaryPeer.connected}
                  className={`inline-flex items-center gap-1 transition-colors shrink-0 ${
                    hub.clipboardSync ? "text-dark-secondary" : "text-dark-outline"
                  }`}
                  title="Toggle Automatic Clipboard Sync"
                >
                  <Clipboard className="w-3.5 h-3.5" />
                  <span>Clip</span>
                </button>
              </div>
              {hub.hostOs === "macos" && (
                <button
                  type="button"
                  onClick={handleSendActiveBrowser}
                  disabled={!primaryPeer.connected}
                  className="inline-flex items-center gap-1 font-mono text-mono-sm text-dark-secondary hover:text-dark-primary transition-colors shrink-0"
                  title="Send active browser tab URL to peer"
                >
                  <Send className="w-3 h-3" />
                  <span>Send Tab</span>
                </button>
              )}
            </div>
            </div>
            {!primaryPeer.connected && (
              <div
                role="status"
                className="absolute inset-0 z-10 flex items-center justify-center rounded-md bg-dark-surface/75 px-gutter-md text-center"
              >
                <span className="rounded-md border border-dark-outline-variant bg-dark-surface-container px-gutter-md py-gutter-sm text-label-md text-dark-on-surface shadow-lg">
                  Run app or connect device
                </span>
              </div>
            )}
          </div>
        )}

        {/* Switch Shortcut Preset & Custom Keybind Popover */}
        {showSwitchMenu && (
          <div className="absolute left-3 right-3 bottom-12 z-30 max-h-[80vh] overflow-y-auto rounded-lg bg-dark-surface-container-highest border border-dark-outline-variant p-3 shadow-2xl flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <span className="text-headline-sm text-dark-on-surface">
                Fast Switch Keybind
              </span>
              <button
                type="button"
                onClick={() => setShowSwitchMenu(false)}
                className="text-dark-on-surface-variant hover:text-dark-on-surface"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <div className="grid grid-cols-2 gap-1.5">
              {hub.switchPresets.map((preset) => {
                const active =
                  JSON.stringify(preset.trigger) === JSON.stringify(hub.switchTrigger);
                return (
                  <button
                    key={preset.id}
                    type="button"
                    onClick={() => handleApplyPreset(preset.id)}
                    className={`text-left px-2.5 py-1.5 rounded text-label-sm border flex items-center justify-between gap-1 transition-colors ${
                      active
                        ? "bg-dark-primary-container text-dark-on-primary-container border-dark-primary-container"
                        : "bg-dark-surface-container text-dark-on-surface border-dark-outline-variant hover:bg-dark-surface-container-high"
                    }`}
                  >
                    <span className="truncate">{preset.label}</span>
                    {active && <Check className="w-3.5 h-3.5 shrink-0" />}
                  </button>
                );
              })}
            </div>

            <ShortcutRecorder
              slot="switch"
              label="Custom"
              value={hub.switchTrigger}
              mac={hub.hostOs === "macos"}
              allowMouse
              windowMs={hub.doubleClickWindowMs}
              watch={JSON.stringify([hub.tabSend.shortcut, hub.tabSend.textShortcut])}
              onSaved={setHub}
            />
            <ShortcutRecorder
              slot="backup"
              label="Backup"
              value={hub.secondaryHotkey}
              mac={hub.hostOs === "macos"}
              allowMouse
              windowMs={hub.doubleClickWindowMs}
              watch={JSON.stringify([hub.tabSend.shortcut, hub.tabSend.textShortcut])}
              onSaved={setHub}
            />

            <div className="flex items-center justify-between gap-3 pt-1 border-t border-dark-outline-variant text-body-sm">
              <label className="flex items-center gap-2 text-dark-on-surface-variant">
                <span>Double-click ({hub.doubleClickWindowMs}ms)</span>
                <input
                  type="range"
                  min={200}
                  max={500}
                  step={20}
                  value={hub.doubleClickWindowMs}
                  onChange={(e) => handleDoubleClickWindow(Number(e.target.value))}
                  className="w-20 accent-[#F59E0B]"
                />
              </label>
            </div>
          </div>
        )}
      </article>

      {/* Cross-Device App Handoff Warning Toast */}
      {hub.handoffWarning && (
        <div
          role="status"
          aria-live="polite"
          className="rounded-md bg-warning-container border border-warning/40 px-gutter-md py-gutter-sm flex items-center justify-between gap-gutter-sm text-on-warning-container"
        >
          <div className="flex items-center gap-gutter-sm min-w-0">
            <AlertTriangle className="w-4 h-4 text-warning shrink-0" />
            <div className="min-w-0">
              <div className="text-body-sm text-on-warning-container truncate">
                {hub.handoffWarning.message}
              </div>
              <div className="font-mono text-[11px] text-on-warning-container/75 truncate">
                {hub.handoffWarning.url}
              </div>
            </div>
          </div>
          <div className="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              onClick={() => handleOpenDefaultBrowser(hub.handoffWarning!.url)}
              className="px-gutter-sm py-1 rounded bg-warning text-on-warning text-label-sm hover:opacity-90 transition-opacity duration-100"
            >
              Open in Default Browser
            </button>
            <button
              type="button"
              onClick={handleDismissWarning}
              aria-label="Dismiss warning"
              className="p-1 text-on-warning-container/80 hover:text-on-warning-container"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* Footer */}
      <footer className="flex items-center justify-between gap-gutter-sm pt-2 border-t border-dark-outline-variant">
        <span className="font-mono text-mono-sm text-dark-on-surface-variant tabular-nums">
          {update && `v${update.current}`}
        </span>

        <div className="flex items-center gap-gutter-lg">
          <label className="inline-flex items-center gap-1.5 cursor-pointer select-none">
            <Toggle checked={hub.remoteUnlock} onChange={(remoteUnlock) => handleUpdatePrefs({ remoteUnlock })} />
            <span className="text-body-sm text-dark-on-surface">Remote unlock</span>
          </label>
          <LoginItemToggle />
        </div>
      </footer>
        </>
      )}
    </main>
  );
}
