import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChartNoAxesCombined, Cloud, EthernetPort, type LucideIcon } from "lucide-react";

interface Counts {
  border: number;
  shortcut: number;
  touch: number;
  remoteMs: number;
  keys: number;
  clicks: number;
  clipboard: number;
  pages: number;
  blocked: number;
}

interface Period {
  counts: Counts;
  switches: number;
  secondsSaved: number;
}

interface SavedSeconds {
  switch: number;
  clipboard: number;
  page: number;
}

interface StatsSnapshot {
  days: Period[];
  week: Period;
  allTime: Period;
  values: SavedSeconds;
  synced: { name: string; secondsAgo: number }[];
}

type Range = "today" | "week" | "allTime";

const RANGES: [Range, string][] = [
  ["today", "Today"],
  ["week", "7 days"],
  ["allTime", "All time"],
];

/** Seconds each thing takes, shortest first. */
const COMPARISONS: [number, string, string][] = [
  [150, "bag of popcorn popped", "bags of popcorn popped"],
  [210, "song played", "songs played"],
  [300, "pot of coffee brewed", "pots of coffee brewed"],
  [420, "egg soft-boiled", "eggs soft-boiled"],
  [1320, "sitcom episode watched", "sitcom episodes watched"],
  [7200, "feature film watched", "feature films watched"],
];

const segment = (active: boolean) =>
  `px-gutter-sm py-1 rounded-full text-label-sm transition-colors duration-100 motion-reduce:transition-none ${
    active
      ? "bg-dark-surface-container-highest text-dark-on-surface"
      : "text-dark-on-surface-variant hover:text-dark-on-surface"
  }`;

const segments =
  "inline-flex self-center items-center p-0.5 rounded-full bg-dark-surface-container-low border border-dark-outline-variant gap-0.5";

type Transport = "tailscale" | "lan_vpn";
export type Tab = Transport | "stats";

const TABS: [Tab, string, LucideIcon][] = [
  ["tailscale", "Tailscale", Cloud],
  ["lan_vpn", "LAN", EthernetPort],
  ["stats", "Statistics", ChartNoAxesCombined],
];

/** The two networks and statistics, with the active transport marked in green. */
export function TabBar({
  selected,
  transport,
  onSelect,
}: {
  selected: Tab;
  transport: Transport;
  onSelect: (tab: Tab) => void;
}) {
  return (
    <nav
      aria-label="Network and statistics"
      className="grid grid-cols-3 gap-0.5 p-0.5 rounded-full bg-dark-surface-container-low border border-dark-outline-variant"
    >
      {TABS.map(([id, label, Icon]) => (
        <button
          key={id}
          type="button"
          aria-current={selected === id ? "page" : undefined}
          onClick={() => onSelect(id)}
          className={`inline-flex items-center justify-center gap-1.5 ${segment(selected === id)}`}
        >
          <Icon
            className={`w-3.5 h-3.5 shrink-0 ${transport === id ? "text-success" : ""}`}
            aria-hidden="true"
          />
          {label}
          {transport === id && (
            <span className="sr-only">(network in use)</span>
          )}
        </button>
      ))}
    </nav>
  );
}

function duration(seconds: number) {
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min ${seconds % 60} s`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

function comparison(seconds: number) {
  const fitting = COMPARISONS.filter(([each]) => each <= seconds);
  if (!fitting.length) return "Keep switching: the first fun fact arrives after a few minutes.";
  // A different one as the total grows.
  const [each, one, many] = fitting[Math.floor(seconds / 60) % fitting.length];
  const times = Math.floor(seconds / each);
  return `That is about ${times} ${times === 1 ? one : many}.`;
}

/** Local midnight of each of the last seven days, oldest first, in seconds. */
function dayStarts() {
  const now = new Date();
  return Array.from({ length: 7 }, (_, i) =>
    Math.floor(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 6 + i).getTime() / 1000),
  );
}

const card = "rounded-lg bg-dark-surface-container border border-dark-outline-variant p-gutter-md";

export default function Statistics() {
  const [stats, setStats] = useState<StatsSnapshot | null>(null);
  const [failed, setFailed] = useState(false);
  const [range, setRange] = useState<Range>("today");
  const [confirming, setConfirming] = useState(false);

  const load = useCallback(() => {
    invoke<StatsSnapshot>("get_stats", { dayStarts: dayStarts() })
      .then((next) => {
        setStats(next);
        setFailed(false);
      })
      .catch(() => setFailed(true));
  }, []);

  useEffect(() => {
    load();
    const timer = setInterval(load, 2000);
    return () => clearInterval(timer);
  }, [load]);

  if (!stats) {
    return (
      <p role="status" className="text-body-sm text-dark-on-surface-variant text-center">
        {failed ? "Statistics are not available." : "Loading statistics..."}
      </p>
    );
  }

  const period = range === "today" ? stats.days[stats.days.length - 1] : stats[range];
  const { counts } = period;
  const starts = dayStarts();
  const most = Math.max(1, ...stats.days.map((day) => day.switches));

  const setValue = (key: keyof SavedSeconds, value: number) => {
    const values = { ...stats.values, [key]: Math.min(600, Math.max(0, Math.round(value) || 0)) };
    setStats({ ...stats, values });
    invoke("set_saved_seconds", { values }).then(load).catch(() => setFailed(true));
  };

  const reset = () => {
    if (!confirming) return setConfirming(true);
    setConfirming(false);
    invoke("reset_stats").then(load).catch(() => setFailed(true));
  };

  const rows: [string, string | number][] = [
    ["At the border", counts.border],
    ["Shortcut or button", counts.shortcut],
    ["Touch to take over", counts.touch],
    ["Time on the other device", duration(Math.round(counts.remoteMs / 1000))],
    ["Keys sent", counts.keys],
    ["Clicks sent", counts.clicks],
    ["Clipboard copies sent", counts.clipboard],
    ["Browser pages moved", counts.pages],
    ["Accidental touches stopped", counts.blocked],
  ];

  return (
    <div className="flex flex-col gap-gutter-md">
      <div role="group" aria-label="Time range" className={segments}>
        {RANGES.map(([id, label]) => (
          <button
            key={id}
            type="button"
            aria-pressed={range === id}
            onClick={() => setRange(id)}
            className={segment(range === id)}
          >
            {label}
          </button>
        ))}
      </div>

      <p role="status" className="text-center text-body-sm text-dark-on-surface-variant">
        {stats.synced.length
          ? `Includes ${stats.synced
              .map((d) => `${d.name} (synced ${d.secondsAgo < 60 ? "just now" : `${duration(d.secondsAgo - (d.secondsAgo % 60)).replace(" 0 s", "")} ago`})`)
              .join(", ")}`
          : "This computer only. A paired device joins in once it has synced."}
      </p>

      <section className={`${card} text-center`}>
        <h2 className="text-label-sm text-dark-on-surface-variant">Estimated time saved</h2>
        <p className="text-3xl font-semibold text-dark-primary-container tabular-nums">
          {duration(period.secondsSaved)}
        </p>
        <p className="text-body-sm text-dark-on-surface">{comparison(period.secondsSaved)}</p>
      </section>

      <section className={card}>
        <div className="flex justify-between text-body-md font-medium pb-1">
          <h2>Switches</h2>
          <span className="tabular-nums">{period.switches}</span>
        </div>
        <dl className="text-body-sm">
          {rows.map(([label, value]) => (
            <div key={label} className="flex justify-between gap-2 py-0.5">
              <dt className="text-dark-on-surface-variant">{label}</dt>
              <dd className="tabular-nums">{value}</dd>
            </div>
          ))}
        </dl>
      </section>

      <section className={card}>
        <h2 className="text-label-sm text-dark-on-surface-variant pb-2">Switches, last 7 days</h2>
        <ol className="flex items-end gap-2 h-24">
          {stats.days.map((day, i) => {
            const date = new Date(starts[i] * 1000);
            return (
              <li
                key={starts[i]}
                aria-label={`${date.toLocaleDateString()}: ${day.switches} switches`}
                className="flex-1 h-full flex flex-col justify-end items-center gap-0.5"
              >
                <span className="text-[10px] tabular-nums">{day.switches || ""}</span>
                <span
                  className="w-full rounded-t bg-dark-primary-container"
                  style={{ height: `${(day.switches / most) * 65}%`, minHeight: 2 }}
                />
                <span className="text-[10px] text-dark-on-surface-variant">
                  {date.toLocaleDateString(undefined, { weekday: "narrow" })}
                </span>
              </li>
            );
          })}
        </ol>
      </section>

      <details className={card}>
        <summary className="text-body-sm cursor-pointer">How time saved is estimated</summary>
        <div className="flex flex-col gap-1.5 pt-2 text-body-sm">
          {(
            [
              ["switch", "Seconds saved per switch"],
              ["clipboard", "Per clipboard copy"],
              ["page", "Per browser page"],
            ] as const
          ).map(([key, label]) => (
            <label key={key} className="flex items-center justify-between gap-2">
              <span>{label}</span>
              <input
                type="number"
                min={0}
                max={600}
                value={stats.values[key]}
                onChange={(e) => setValue(key, Number(e.target.value))}
                className="w-20 rounded bg-dark-surface-container-high border border-dark-outline-variant py-1 px-2 text-right tabular-nums"
              />
            </label>
          ))}
          <p className="text-dark-on-surface-variant">
            Each computer counts the switches made from it, and paired computers share their
            numbers so all show the same totals. Only numbers are kept.
          </p>
        </div>
      </details>

      <button
        type="button"
        onClick={reset}
        onBlur={() => setConfirming(false)}
        className={`self-center px-gutter-md py-1 rounded-full border text-label-sm ${
          confirming
            ? "bg-warning text-on-warning border-warning"
            : "border-dark-outline-variant text-dark-on-surface-variant hover:text-dark-on-surface"
        }`}
      >
        {confirming ? "Click again to erase counts on all devices" : "Reset statistics"}
      </button>
    </div>
  );
}
