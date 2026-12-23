//! The four shortcuts: what may be bound, what clashes, and what to suggest.
//!
//! Matching lives in `kvm.rs` and [`TriggerMatcher`]; these rules follow it,
//! so keyboard shortcuts clash only when keys and modifiers are both equal.

use super::*;

const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;
const META: u8 = 8;
/// How long shortcuts stay off if a recorder never says that it has finished.
const RECORDING_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutSlot {
    Switch,
    Backup,
    Tab,
    Text,
}

impl ShortcutSlot {
    const ALL: [Self; 4] = [Self::Switch, Self::Backup, Self::Tab, Self::Text];

    fn switches(self) -> bool {
        matches!(self, Self::Switch | Self::Backup)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Switch => "switch shortcut",
            Self::Backup => "backup switch shortcut",
            Self::Tab => "tab shortcut",
            Self::Text => "text shortcut",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutCheck {
    /// Why it cannot be used at all.
    pub blocked: Option<String>,
    /// Other InputInSync shortcuts on the same keys.
    pub conflicts: Vec<ShortcutSlot>,
    /// What `conflicts` means, in words.
    pub conflict_message: Option<String>,
    /// It works, but something else is likely to use these keys.
    pub warning: Option<String>,
}

/// A key pressed alone, or with Shift only, is ordinary typing.
pub(crate) fn swallows_typing(trigger: &SwitchTrigger) -> bool {
    matches!(
        trigger,
        SwitchTrigger::KeyCombo { hid_usage, modifiers, double_tap: false }
            if *hid_usage == 0 || modifiers & !SHIFT == 0
    )
}

/// What the system or common apps do with these keys.
fn reserved(host_os: &str, hid: u16, modifiers: u8) -> Option<&'static str> {
    // Letters as USB HID usages: A is 0x04.
    const EDITING: [u16; 10] = [0x04, 0x06, 0x09, 0x11, 0x13, 0x16, 0x17, 0x19, 0x1A, 0x1B];
    const Z: u16 = 0x1D;
    let primary = if host_os == "macos" { META } else { CTRL };
    if modifiers == primary && (EDITING.contains(&hid) || hid == Z) {
        return Some("Apps use these keys for editing and window commands");
    }
    if modifiers == primary | SHIFT && (hid == 0x17 || hid == 0x11) {
        return Some("Browsers use these keys");
    }
    if host_os == "macos" {
        match (modifiers, hid) {
            (META, 0x2C) => Some("macOS opens Spotlight with these keys"),
            (CTRL, 0x2C) => Some("macOS changes the input source with these keys"),
            (META, 0x2B) => Some("macOS switches apps with these keys"),
            (META, 0x14 | 0x0B | 0x10 | 0x36) => Some("macOS uses these keys in every app"),
            (CTRL, 0x4F..=0x52) => Some("Mission Control uses these keys"),
            (m, 0x20..=0x22) if m == META | SHIFT => {
                Some("macOS takes screenshots with these keys")
            }
            (m, 0x14) if m == CTRL | META => Some("macOS locks the screen with these keys"),
            (m, 0x07) if m == ALT | META => Some("macOS hides the Dock with these keys"),
            _ => None,
        }
    } else {
        match (modifiers, hid) {
            (META, _) => Some("Windows reserves most Win key shortcuts"),
            (ALT, 0x2B) => Some("Windows switches apps with these keys"),
            (ALT, 0x3D) => Some("Windows closes apps with these keys"),
            (m, 0x4C) if m == CTRL | ALT => Some("Windows keeps these keys for itself"),
            (m, 0x16) if m == META | SHIFT => Some("Windows takes screenshots with these keys"),
            _ => None,
        }
    }
}

/// Judges `trigger` for `slot` against the shortcuts already set.
pub(crate) fn check(
    slot: ShortcutSlot,
    trigger: &SwitchTrigger,
    current: &[(ShortcutSlot, SwitchTrigger)],
    host_os: &str,
) -> ShortcutCheck {
    let mut result = ShortcutCheck::default();
    let block = |why: &str| ShortcutCheck {
        blocked: Some(why.to_string()),
        ..ShortcutCheck::default()
    };
    let (hid, modifiers) = match *trigger {
        SwitchTrigger::Disabled => return result,
        SwitchTrigger::MouseButton { .. }
        | SwitchTrigger::KeyCombo {
            double_tap: true, ..
        } => {
            return if slot.switches() {
                result
            } else {
                block("This shortcut needs a key")
            };
        }
        SwitchTrigger::KeyCombo {
            hid_usage,
            modifiers,
            ..
        } => (hid_usage, modifiers),
    };
    if swallows_typing(trigger) {
        return block(if host_os == "macos" {
            "Add ⌃, ⌥ or ⌘, so that typing is not taken over"
        } else {
            "Add Ctrl, Alt or Win, so that typing is not taken over"
        });
    }
    // H with Ctrl, Alt and Cmd/Win always brings the input back.
    if hid == 0x0B && modifiers & (CTRL | ALT | META) == CTRL | ALT | META {
        return block("These keys always return input to this computer");
    }
    // The two switch shortcuts do the same thing, so they may share keys.
    result.conflicts = current
        .iter()
        .filter(|(other, keys)| {
            *other != slot && !(other.switches() && slot.switches()) && keys == trigger
        })
        .map(|(other, _)| *other)
        .collect();
    if !result.conflicts.is_empty() {
        let names: Vec<&str> = result.conflicts.iter().map(|s| s.name()).collect();
        result.conflict_message = Some(format!("Also the {}", names.join(" and the ")));
    }
    result.warning = reserved(host_os, hid, modifiers).map(str::to_string);
    result
}

/// Shortcuts for `slot` that clash with nothing known.
pub(crate) fn suggest(
    slot: ShortcutSlot,
    current: &[(ShortcutSlot, SwitchTrigger)],
    host_os: &str,
) -> Vec<SwitchTrigger> {
    let keys = |hid_usage, modifiers| SwitchTrigger::KeyCombo {
        hid_usage,
        modifiers,
        double_tap: false,
    };
    let base = CTRL | ALT;
    let candidates = match slot {
        ShortcutSlot::Tab => vec![keys(0x17, base), keys(0x05, base), keys(0x17, base | SHIFT)],
        ShortcutSlot::Text => vec![keys(0x1B, base), keys(0x19, base), keys(0x06, base | SHIFT)],
        ShortcutSlot::Switch | ShortcutSlot::Backup => vec![
            keys(0x16, base),
            keys(0x0E, base),
            SwitchTrigger::KeyCombo {
                hid_usage: 0,
                modifiers: ALT,
                double_tap: true,
            },
        ],
    };
    candidates
        .into_iter()
        .filter(|trigger| {
            let found = check(slot, trigger, current, host_os);
            found == ShortcutCheck::default()
                && !current.iter().any(|(s, k)| *s == slot && k == trigger)
        })
        .collect()
}

fn current(s: &HubSnapshot) -> [(ShortcutSlot, SwitchTrigger); 4] {
    ShortcutSlot::ALL.map(|slot| {
        let trigger = match slot {
            ShortcutSlot::Switch => &s.switch_trigger,
            ShortcutSlot::Backup => &s.secondary_hotkey,
            ShortcutSlot::Tab => &s.tab_send.shortcut,
            ShortcutSlot::Text => &s.tab_send.text_shortcut,
        };
        (slot, trigger.clone())
    })
}

fn assign(s: &mut HubSnapshot, slot: ShortcutSlot, trigger: SwitchTrigger) {
    match slot {
        ShortcutSlot::Switch => s.switch_trigger = trigger,
        ShortcutSlot::Backup => s.secondary_hotkey = trigger,
        ShortcutSlot::Tab => s.tab_send.shortcut = trigger,
        ShortcutSlot::Text => s.tab_send.text_shortcut = trigger,
    }
}

impl CoreEngine {
    pub fn check_shortcut(&self, slot: ShortcutSlot, trigger: SwitchTrigger) -> ShortcutCheck {
        let s = self.state.read().unwrap();
        check(slot, &trigger, &current(&s), &s.host_os)
    }

    pub fn shortcut_suggestions(&self, slot: ShortcutSlot) -> Vec<SwitchTrigger> {
        let s = self.state.read().unwrap();
        suggest(slot, &current(&s), &s.host_os)
    }

    /// Binds `trigger` to `slot`. With `replace`, shortcuts on the same keys are
    /// cleared; without it, such a clash is refused.
    pub fn set_shortcut(
        &self,
        slot: ShortcutSlot,
        trigger: SwitchTrigger,
        replace: bool,
    ) -> Result<HubSnapshot, String> {
        let mut s = self.state.write().unwrap();
        let found = check(slot, &trigger, &current(&s), &s.host_os);
        if let Some(why) = found.blocked {
            return Err(why);
        }
        if !replace {
            if let Some(why) = found.conflict_message {
                return Err(why);
            }
        }
        for other in found.conflicts {
            assign(&mut s, other, SwitchTrigger::Disabled);
        }
        assign(&mut s, slot, trigger);
        self.persist(&s);
        Ok(s.clone())
    }

    /// While a shortcut is being recorded, none of them act, so that the keys
    /// reach the recorder.
    pub fn set_shortcut_recording(&self, recording: bool) {
        *self.recording_until.lock().unwrap() =
            recording.then(|| Instant::now() + RECORDING_TIMEOUT);
    }

    pub(crate) fn recording_shortcut(&self) -> bool {
        self.recording_until
            .lock()
            .unwrap()
            .is_some_and(|until| Instant::now() < until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(hid_usage: u16, modifiers: u8) -> SwitchTrigger {
        SwitchTrigger::KeyCombo {
            hid_usage,
            modifiers,
            double_tap: false,
        }
    }

    fn set() -> [(ShortcutSlot, SwitchTrigger); 4] {
        [
            (ShortcutSlot::Switch, SwitchTrigger::default()),
            (ShortcutSlot::Backup, keys(0x16, 5)),
            (ShortcutSlot::Tab, keys(0x17, 5)),
            (ShortcutSlot::Text, keys(0x1B, 5)),
        ]
    }

    #[test]
    fn typing_and_the_way_home_cannot_be_bound() {
        for trigger in [
            keys(0x04, 0),
            keys(0x04, SHIFT),
            keys(0x0B, 13),
            keys(0x0B, 15),
        ] {
            let found = check(ShortcutSlot::Switch, &trigger, &set(), "macos");
            assert!(found.blocked.is_some(), "{trigger:?}");
        }
        let mouse = SwitchTrigger::default();
        assert!(check(ShortcutSlot::Tab, &mouse, &set(), "macos")
            .blocked
            .is_some());
    }

    #[test]
    fn only_equal_keys_clash_and_the_switch_shortcuts_may_share() {
        let found = check(ShortcutSlot::Text, &keys(0x17, 5), &set(), "macos");
        assert_eq!(found.conflicts, [ShortcutSlot::Tab]);
        let found = check(ShortcutSlot::Text, &keys(0x17, 7), &set(), "macos");
        assert!(found.conflicts.is_empty());
        let found = check(ShortcutSlot::Switch, &keys(0x16, 5), &set(), "macos");
        assert!(found.conflicts.is_empty());
    }

    #[test]
    fn system_shortcuts_are_warned_about_per_system() {
        let warned = |hid, modifiers, os| {
            check(ShortcutSlot::Tab, &keys(hid, modifiers), &set(), os)
                .warning
                .is_some()
        };
        assert!(warned(0x2C, META, "macos"));
        assert!(warned(0x0F, META, "windows"));
        assert!(!warned(0x2C, META | ALT, "macos"));
    }

    #[test]
    fn suggestions_leave_out_keys_in_use() {
        let suggested = suggest(ShortcutSlot::Text, &set(), "macos");
        assert!(!suggested.contains(&keys(0x1B, 5)), "already set here");
        assert!(!suggested.is_empty());
        let suggested = suggest(ShortcutSlot::Switch, &set(), "windows");
        assert!(!suggested.contains(&keys(0x17, 5)));
    }
}
