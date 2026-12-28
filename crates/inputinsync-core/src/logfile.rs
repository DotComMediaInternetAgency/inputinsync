//! Keeps the app's log messages in a file, as a windowed app has nowhere else
//! to show them. Messages must never carry addresses, names or typed text.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// A log this long is set aside at the next start; one old log is kept.
const LIMIT: u64 = 1024 * 1024;

struct FileLog(Mutex<File>);

/// Starts logging to `inputinsync.log` beside the settings.
pub fn init() {
    let Some(dir) = dirs::config_dir().map(|d| d.join("InputInSync")) else {
        return;
    };
    let Ok(file) = open(&dir) else {
        return;
    };
    if tracing::subscriber::set_global_default(FileLog(Mutex::new(file))).is_err() {
        return;
    }
    // Where it failed only: a panic's message may quote data.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if let Some(at) = panic.location() {
            tracing::error!("Panic at {}:{}", at.file(), at.line());
        }
        report(panic);
    }));
    tracing::info!("InputInSync {} started", env!("CARGO_PKG_VERSION"));
}

fn open(dir: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("inputinsync.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LIMIT) {
        std::fs::rename(&path, dir.join("inputinsync.old.log"))?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        // Only the message: fields may carry addresses.
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        }
    }
}

/// `YYYY-MM-DD HH:MM:SS` in UTC.
fn stamp(secs: u64) -> String {
    let (days, time) = (secs / 86_400, secs % 86_400);
    // Howard Hinnant's days-to-civil algorithm.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let (h, m, s) = (time / 3600, time % 3600 / 60, time % 60);
    format!("{year:04}-{month:02}-{day:02} {h:02}:{m:02}:{s:02}")
}

impl Subscriber for FileLog {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        // InputInSync's own messages; libraries may log what must not be kept.
        *metadata.level() <= Level::INFO && metadata.target().starts_with("inputinsync")
    }

    fn event(&self, event: &Event<'_>) {
        let mut line = Line(String::new());
        event.record(&mut line);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let time = stamp(now.map_or(0, |d| d.as_secs()));
        if let Ok(mut file) = self.0.lock() {
            let _ = writeln!(file, "{time}Z {} {}", event.metadata().level(), line.0);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_as_dates() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00");
        assert_eq!(stamp(951_827_696), "2000-02-29 12:34:56");
    }
}
