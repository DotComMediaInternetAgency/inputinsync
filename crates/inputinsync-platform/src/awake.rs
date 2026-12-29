//! Holds off sleep, the screen saver and the idle lock while someone is
//! controlling this computer from elsewhere. Called every couple of seconds.

/// Uses `caffeinate`, which also lets go if InputInSync quits.
#[cfg(target_os = "macos")]
pub(crate) fn set(active: bool) {
    use std::process::{Child, Command};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Counts as a touch of the keyboard, well inside the shortest idle lock.
    const PULSE: Duration = Duration::from_secs(30);

    static HELD: Mutex<Option<(Child, Instant)>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap();
    if !active {
        if let Some((mut child, _)) = held.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        return;
    }
    // Declaring activity also wakes a display that is already asleep.
    let pulse = || {
        std::thread::spawn(|| {
            let _ = Command::new("/usr/bin/caffeinate")
                .args(["-u", "-t", "1"])
                .status();
        });
    };
    if let Some((child, last)) = held.as_mut() {
        if matches!(child.try_wait(), Ok(None)) {
            if last.elapsed() >= PULSE {
                *last = Instant::now();
                pulse();
            }
            return;
        }
    }
    let pid = std::process::id().to_string();
    match Command::new("/usr/bin/caffeinate")
        .args(["-d", "-i", "-w", &pid])
        .spawn()
    {
        Ok(child) => {
            *held = Some((child, Instant::now()));
            pulse();
        }
        Err(error) => tracing::warn!("Could not keep the computer awake: {error}"),
    }
}

/// The request belongs to the thread that made it, so one thread makes them all.
#[cfg(target_os = "windows")]
pub(crate) fn set(active: bool) {
    use std::sync::mpsc::{channel, Sender};
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };

    static REQUESTS: OnceLock<Sender<bool>> = OnceLock::new();
    let requests = REQUESTS.get_or_init(|| {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            for active in receiver {
                let needed = if active {
                    ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                } else {
                    0
                };
                // SAFETY: only flags are passed.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | needed) };
            }
        });
        sender
    });
    let _ = requests.send(active);
}
