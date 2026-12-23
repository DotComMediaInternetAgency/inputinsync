//! Usage counts and the estimate of time saved. Only numbers are kept, never
//! what was typed or copied. Each device keeps its own counts and a copy of
//! those of its paired devices, and shows the sum.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rand::Rng;
use serde::{Deserialize, Serialize};

/// Counts are filed by quarter hour, so that any time zone's days line up.
const BUCKET_SECS: u64 = 15 * 60;
const KEPT_SECS: u64 = 8 * 24 * 60 * 60;
/// Switches closer together than this are one bounce, not two switches.
const BOUNCE_MS: u64 = 3000;
/// Wobbling at a border counts as one stopped touch within this long.
const BLOCKED_GAP_MS: u64 = 2000;

/// What brought about a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Border,
    /// A keyboard or mouse shortcut, the tray or the phone's switch button.
    Shortcut,
    /// Using the other computer's own input.
    Touch,
}

/// Something worth counting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tally {
    Switch(Method),
    /// The pointer went to another device.
    Entered,
    /// It came back.
    Left,
    Key,
    Click,
    /// The edge failsafe stopped a touch on a border.
    Blocked,
    Clipboard,
    Page,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Counts {
    pub border: u64,
    pub shortcut: u64,
    pub touch: u64,
    pub remote_ms: u64,
    pub keys: u64,
    pub clicks: u64,
    pub clipboard: u64,
    pub pages: u64,
    pub blocked: u64,
}

impl Counts {
    pub fn switches(&self) -> u64 {
        self.border + self.shortcut + self.touch
    }

    fn seconds_saved(&self, values: &SavedSeconds) -> u64 {
        self.switches() * u64::from(values.switch)
            + self.clipboard * u64::from(values.clipboard)
            + self.pages * u64::from(values.page)
    }

    fn add(&mut self, other: &Counts) {
        self.border += other.border;
        self.shortcut += other.shortcut;
        self.touch += other.touch;
        self.remote_ms += other.remote_ms;
        self.keys += other.keys;
        self.clicks += other.clicks;
        self.clipboard += other.clipboard;
        self.pages += other.pages;
        self.blocked += other.blocked;
    }
}

/// How many seconds each action is taken to save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSeconds {
    pub switch: u32,
    pub clipboard: u32,
    pub page: u32,
}

impl Default for SavedSeconds {
    fn default() -> Self {
        Self {
            switch: 5,
            clipboard: 15,
            page: 20,
        }
    }
}

/// Totals over a stretch of time.
#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Period {
    pub counts: Counts,
    pub switches: u64,
    pub seconds_saved: u64,
}

impl Period {
    fn of(counts: Counts, values: &SavedSeconds) -> Self {
        Self {
            counts,
            switches: counts.switches(),
            seconds_saved: counts.seconds_saved(values),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsSnapshot {
    /// One per requested day, in the order asked for.
    pub days: Vec<Period>,
    pub week: Period,
    pub all_time: Period,
    pub values: SavedSeconds,
    /// The other devices whose counts are included.
    pub synced: Vec<SyncedDevice>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedDevice {
    pub name: String,
    pub seconds_ago: u64,
}

/// What one device tells another: its own counts only, so that nothing is ever
/// counted twice.
#[derive(Debug, Serialize, Deserialize)]
struct Share {
    device: String,
    total: Counts,
    buckets: BTreeMap<u64, Counts>,
    values: SavedSeconds,
    /// When the values were last chosen and the counts last erased.
    values_ms: u64,
    reset_ms: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct PeerCounts {
    name: String,
    total: Counts,
    buckets: BTreeMap<u64, Counts>,
    synced_ms: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    total: Counts,
    buckets: BTreeMap<u64, Counts>,
    values: SavedSeconds,
    values_ms: u64,
    reset_ms: u64,
    /// Tells this device's counts apart from its peers'.
    device: String,
    /// The latest counts of other devices, by their `device`.
    peers: BTreeMap<String, PeerCounts>,
}

#[derive(Default)]
pub(crate) struct Stats {
    saved: Saved,
    /// Where to keep the counts; `None` keeps them in memory only.
    path: Option<PathBuf>,
    dirty: bool,
    /// The file could not be read, so this run has no lasting identity.
    unreadable: bool,
    last_switch_ms: Option<u64>,
    last_blocked_ms: Option<u64>,
    remote_since_ms: Option<u64>,
}

impl Stats {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut stats = Self::default();
        match path.as_ref().map(std::fs::read_to_string) {
            Some(Ok(text)) => match serde_json::from_str(&text) {
                Ok(saved) => stats.saved = saved,
                // Left as it is rather than overwritten.
                Err(error) => {
                    tracing::warn!("Statistics cannot be read and will not be saved: {error}");
                    stats.unreadable = true;
                    return stats;
                }
            },
            Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!("Statistics cannot be opened and will not be saved: {error}");
                stats.unreadable = true;
                return stats;
            }
            _ => {}
        }
        stats.path = path;
        if stats.saved.device.is_empty() {
            stats.saved.device = format!("{:016x}", rand::rng().random::<u64>());
            stats.dirty = true;
        }
        stats
    }

    /// This device's counts, for a paired device.
    pub fn share(&self) -> Option<String> {
        if self.unreadable {
            return None;
        }
        serde_json::to_string(&Share {
            device: self.saved.device.clone(),
            total: self.saved.total,
            buckets: self.saved.buckets.clone(),
            values: self.saved.values,
            values_ms: self.saved.values_ms,
            reset_ms: self.saved.reset_ms,
        })
        .ok()
    }

    /// Takes in what a paired device shared.
    pub fn absorb(&mut self, json: &str, name: &str, now_ms: u64) {
        let Ok(share) = serde_json::from_str::<Share>(json) else {
            return;
        };
        if share.device.is_empty() || share.device == self.saved.device {
            return;
        }
        // Erasing on one device erases on all of them.
        if share.reset_ms > self.saved.reset_ms {
            self.erase(share.reset_ms);
        }
        if share.values_ms > self.saved.values_ms {
            self.saved.values = share.values;
            self.saved.values_ms = share.values_ms;
        }
        // A device that has yet to hear of an erasure still holds old counts.
        if share.reset_ms < self.saved.reset_ms {
            self.saved.peers.remove(&share.device);
        } else {
            let peer = PeerCounts {
                name: name.to_string(),
                total: share.total,
                buckets: share.buckets,
                synced_ms: now_ms,
            };
            self.saved.peers.insert(share.device, peer);
        }
        self.dirty = true;
    }

    fn add(&mut self, now_ms: u64, change: Counts) {
        let now = now_ms / 1000;
        self.saved.total.add(&change);
        self.saved
            .buckets
            .entry(now - now % BUCKET_SECS)
            .or_default()
            .add(&change);
        let oldest = now.saturating_sub(KEPT_SECS);
        self.saved.buckets.retain(|start, _| *start >= oldest);
        self.dirty = true;
    }

    pub fn record(&mut self, tally: Tally, now_ms: u64) {
        let mut change = Counts::default();
        match tally {
            Tally::Switch(method) => {
                let bounce = self
                    .last_switch_ms
                    .is_some_and(|t| now_ms.saturating_sub(t) < BOUNCE_MS);
                self.last_switch_ms = Some(now_ms);
                if bounce {
                    return;
                }
                match method {
                    Method::Border => change.border = 1,
                    Method::Shortcut => change.shortcut = 1,
                    Method::Touch => change.touch = 1,
                }
            }
            Tally::Entered => {
                self.remote_since_ms = Some(now_ms);
                return;
            }
            Tally::Left => match self.remote_since_ms.take() {
                Some(since) => change.remote_ms = now_ms.saturating_sub(since),
                None => return,
            },
            Tally::Blocked => {
                if self
                    .last_blocked_ms
                    .is_some_and(|t| now_ms.saturating_sub(t) < BLOCKED_GAP_MS)
                {
                    return;
                }
                self.last_blocked_ms = Some(now_ms);
                change.blocked = 1;
            }
            Tally::Key => change.keys = 1,
            Tally::Click => change.clicks = 1,
            Tally::Clipboard => change.clipboard = 1,
            Tally::Page => change.pages = 1,
        }
        self.add(now_ms, change);
    }

    /// `day_starts` are the local midnights, in seconds, of the days wanted,
    /// oldest first.
    pub fn snapshot(&self, day_starts: &[u64], now_ms: u64) -> StatsSnapshot {
        let values = self.saved.values;
        // Time away counts while it is still going on.
        let running = self
            .remote_since_ms
            .map_or(0, |since| now_ms.saturating_sub(since));
        let mut week = Counts::default();
        let days = day_starts
            .iter()
            .enumerate()
            .map(|(i, start)| {
                let end = day_starts.get(i + 1).copied().unwrap_or(u64::MAX);
                let mut counts = Counts::default();
                let range = *start..end.max(*start);
                let peers = self.saved.peers.values().map(|p| &p.buckets);
                for buckets in std::iter::once(&self.saved.buckets).chain(peers) {
                    for (_, bucket) in buckets.range(range.clone()) {
                        counts.add(bucket);
                    }
                }
                if end == u64::MAX {
                    counts.remote_ms += running;
                }
                week.add(&counts);
                Period::of(counts, &values)
            })
            .collect();
        let mut total = self.saved.total;
        total.remote_ms += running;
        for peer in self.saved.peers.values() {
            total.add(&peer.total);
        }
        let synced = self
            .saved
            .peers
            .values()
            .map(|p| SyncedDevice {
                name: p.name.clone(),
                seconds_ago: now_ms.saturating_sub(p.synced_ms) / 1000,
            })
            .collect();
        StatsSnapshot {
            synced,
            days,
            week: Period::of(week, &values),
            all_time: Period::of(total, &values),
            values,
        }
    }

    pub fn set_values(&mut self, values: SavedSeconds, now_ms: u64) {
        self.saved.values_ms = now_ms;
        self.saved.values = SavedSeconds {
            switch: values.switch.min(600),
            clipboard: values.clipboard.min(600),
            page: values.page.min(600),
        };
        self.dirty = true;
    }

    /// Clears all counts, here and then on paired devices, keeping the values.
    pub fn reset(&mut self, now_ms: u64) {
        self.erase(now_ms.max(self.saved.reset_ms + 1));
    }

    fn erase(&mut self, reset_ms: u64) {
        self.saved = Saved {
            values: self.saved.values,
            values_ms: self.saved.values_ms,
            reset_ms,
            device: std::mem::take(&mut self.saved.device),
            ..Saved::default()
        };
        self.dirty = true;
    }

    pub fn flush(&mut self) {
        let Some(path) = self.path.as_ref().filter(|_| self.dirty) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Written aside first, so a crash cannot leave half a file.
        let aside = path.with_extension("json.tmp");
        let written = serde_json::to_vec(&self.saved)
            .map_err(std::io::Error::from)
            .and_then(|json| std::fs::write(&aside, json))
            .and_then(|()| std::fs::rename(&aside, path));
        match written {
            Ok(()) => self.dirty = false,
            Err(error) => tracing::warn!("Could not save statistics: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;
    const NOW: u64 = 100 * DAY * 1000;

    #[test]
    fn bounces_count_once_and_time_saved_follows_the_values() {
        let mut stats = Stats::default();
        stats.record(Tally::Switch(Method::Border), NOW);
        stats.record(Tally::Switch(Method::Border), NOW + 1000);
        stats.record(Tally::Switch(Method::Shortcut), NOW + 10_000);
        stats.record(Tally::Clipboard, NOW + 11_000);
        stats.record(Tally::Page, NOW + 12_000);
        let all = stats.snapshot(&[], NOW + 20_000).all_time;
        assert_eq!(all.switches, 2);
        assert_eq!(all.seconds_saved, 2 * 5 + 15 + 20);

        stats.set_values(
            SavedSeconds {
                switch: 10,
                clipboard: 0,
                page: 9999,
            },
            NOW,
        );
        assert_eq!(
            stats.snapshot(&[], NOW).all_time.seconds_saved,
            2 * 10 + 600
        );
        stats.reset(NOW);
        let cleared = stats.snapshot(&[], NOW);
        assert_eq!(cleared.all_time.switches, 0);
        assert_eq!(cleared.values.switch, 10);
    }

    #[test]
    fn days_add_up_and_time_away_includes_the_present() {
        let mut stats = Stats::default();
        let today = 100 * DAY;
        stats.record(Tally::Key, NOW - 1000);
        stats.record(Tally::Key, NOW + 1000);
        stats.record(Tally::Entered, NOW + 2000);
        let shot = stats.snapshot(&[today - DAY, today], NOW + 62_000);
        assert_eq!(shot.days[0].counts.keys, 1);
        assert_eq!(shot.days[1].counts.keys, 1);
        assert_eq!(shot.days[1].counts.remote_ms, 60_000);
        assert_eq!(shot.week.counts.keys, 2);

        stats.record(Tally::Left, NOW + 62_000);
        stats.record(Tally::Left, NOW + 99_000);
        assert_eq!(stats.snapshot(&[], NOW).all_time.counts.remote_ms, 60_000);

        // Old quarter hours are dropped; the total keeps them.
        stats.record(Tally::Click, NOW + 20 * DAY * 1000);
        assert_eq!(stats.saved.buckets.len(), 1);
        assert_eq!(stats.saved.total.keys, 2);
    }

    fn device(id: &str) -> Stats {
        let mut stats = Stats::default();
        stats.saved.device = id.into();
        stats
    }

    #[test]
    fn devices_show_the_sum_without_counting_anything_twice() {
        let (mut mac, mut pc) = (device("mac"), device("pc"));
        mac.record(Tally::Key, NOW);
        pc.record(Tally::Key, NOW);
        pc.record(Tally::Key, NOW + 1);
        pc.set_values(
            SavedSeconds {
                switch: 9,
                ..SavedSeconds::default()
            },
            NOW,
        );
        // Syncing again and again, and hearing itself, changes nothing.
        for _ in 0..2 {
            mac.absorb(&pc.share().unwrap(), "PC", NOW);
            pc.absorb(&mac.share().unwrap(), "Mac", NOW);
            mac.absorb(&mac.share().unwrap(), "Mac", NOW);
        }
        for stats in [&mac, &pc] {
            let shot = stats.snapshot(&[100 * DAY], NOW + 5000);
            assert_eq!(shot.all_time.counts.keys, 3);
            assert_eq!(shot.week.counts.keys, 3);
            assert_eq!(shot.values.switch, 9);
            assert_eq!(shot.synced.len(), 1);
        }
    }

    #[test]
    fn a_reset_reaches_the_other_device() {
        let (mut mac, mut pc) = (device("mac"), device("pc"));
        mac.record(Tally::Key, NOW);
        pc.record(Tally::Key, NOW);
        mac.absorb(&pc.share().unwrap(), "PC", NOW);
        mac.reset(NOW + 1000);
        // The other device's old counts do not come back.
        mac.absorb(&pc.share().unwrap(), "PC", NOW + 2000);
        assert_eq!(mac.snapshot(&[], NOW).all_time.counts.keys, 0);
        pc.absorb(&mac.share().unwrap(), "Mac", NOW + 3000);
        assert_eq!(pc.snapshot(&[], NOW).all_time.counts.keys, 0);

        pc.record(Tally::Key, NOW + 4000);
        mac.absorb(&pc.share().unwrap(), "PC", NOW + 5000);
        assert_eq!(mac.snapshot(&[], NOW).all_time.counts.keys, 1);
    }
}
