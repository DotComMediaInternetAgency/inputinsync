//! Sending the current browser tab, or text, to a chosen paired device.
//!
//! A device does not need to be connected for keyboard and mouse to receive
//! them: being paired is enough, and the receiver's settings decide the rest.
//! Addresses and text are never logged or saved.

use super::*;
use inputinsync_platform::HandoffOutcome;

/// The longest text that can be sent, in bytes.
const MAX_TEXT: usize = 16 * 1024;
/// Unread texts kept; the oldest makes room.
const MAX_UNREAD: usize = 10;

/// Whether a received tab waits for the user before it opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AskBeforeOpen {
    Never,
    /// Only from devices not connected for keyboard and mouse.
    #[default]
    Disconnected,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TabSettings {
    /// Opens the device picker. A key combination, or `Disabled`.
    pub shortcut: SwitchTrigger,
    /// Send here at once, without the picker, when it can be reached.
    pub default_peer: Option<String>,
    pub effect: bool,
    pub sound: bool,
    /// `0..=100`.
    pub volume: u8,
    pub receive: bool,
    pub ask: AskBeforeOpen,
    /// Use the default browser when the sender's browser is not installed.
    pub fallback: bool,
    /// Opens the send-text picker. A key combination, or `Disabled`.
    pub text_shortcut: SwitchTrigger,
    /// Preselected in the text picker.
    pub text_default_peer: Option<String>,
    pub receive_text: bool,
}

impl Default for TabSettings {
    fn default() -> Self {
        Self {
            // Ctrl + Option/Alt + T.
            shortcut: SwitchTrigger::KeyCombo {
                hid_usage: 0x17,
                modifiers: 1 | 4,
                double_tap: false,
            },
            default_peer: None,
            effect: true,
            sound: true,
            volume: 100,
            receive: true,
            ask: AskBeforeOpen::default(),
            fallback: true,
            // Ctrl + Option/Alt + X.
            text_shortcut: SwitchTrigger::KeyCombo {
                hid_usage: 0x1B,
                modifiers: 1 | 4,
                double_tap: false,
            },
            text_default_peer: None,
            receive_text: true,
        }
    }
}

impl TabSettings {
    /// Refuses shortcuts that would swallow ordinary typing.
    fn sanitized(mut self) -> Self {
        for shortcut in [&mut self.shortcut, &mut self.text_shortcut] {
            let usable = matches!(
                shortcut,
                SwitchTrigger::KeyCombo { hid_usage, modifiers, double_tap: false }
                    // Shift alone only types capitals.
                    if *hid_usage != 0 && *modifiers & !2 != 0
            );
            if !usable {
                *shortcut = SwitchTrigger::Disabled;
            }
        }
        self.volume = self.volume.min(100);
        self
    }
}

/// How a paired device can be reached right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    Checking,
    Lan,
    Tailscale,
    Offline,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabTarget {
    pub id: String,
    pub name: String,
    pub os: String,
    pub route: Route,
}

/// A received tab waiting for the user.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingTab {
    pub from: String,
    pub url: String,
    pub app_name: String,
    #[serde(skip)]
    app_key: String,
    #[serde(skip)]
    edge: ScreenEdge,
    #[serde(skip)]
    peer_id: String,
    #[serde(skip)]
    id: u64,
}

/// Received text waiting to be read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingText {
    pub from: String,
    pub text: String,
}

/// What the user is sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PickerKind {
    Tab,
    Text,
}

/// What the picker window shows.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabPicker {
    /// `None` when the window only shows something received.
    pub kind: Option<PickerKind>,
    /// Changes with each opening, so that the window starts afresh.
    pub round: u64,
    /// The text to start from: what is on the clipboard.
    pub draft: String,
    pub default_peer: Option<String>,
    pub incoming_text: Option<IncomingText>,
    /// The page to send, if the front browser showed one.
    pub url: Option<String>,
    pub app_name: Option<String>,
    pub devices: Vec<TabTarget>,
    /// The device being sent to.
    pub sending: Option<String>,
    /// Sent, and waiting for the other user to answer.
    pub waiting: bool,
    pub message: Option<String>,
    pub incoming: Option<IncomingTab>,
}

#[derive(Default)]
pub(crate) struct TabState {
    picker: TabPicker,
    request: Option<AppHandoffRequest>,
    unread: std::collections::VecDeque<IncomingText>,
    /// Sent tabs still unanswered: id and the device asked.
    asked: std::collections::VecDeque<(u64, String)>,
    last_id: u64,
    /// Tells apart the answers of an earlier opening.
    round: u64,
}

struct Reached {
    route: Route,
    address: String,
}

/// The first address at which the peer answers and proves itself: the known
/// one, then its Tailscale one.
async fn reach(address: &str, fallback: Option<&str>, key: &str) -> Option<Reached> {
    let candidates = std::iter::once(address).chain(fallback.filter(|f| *f != address));
    for candidate in candidates {
        let timeout = Duration::from_millis(1500);
        if auth::connect(candidate, key, timeout).await.is_ok() {
            let tailnet = candidate
                .rsplit_once(':')
                .is_some_and(|(host, _)| is_tailnet(host));
            return Some(Reached {
                route: if tailnet {
                    Route::Tailscale
                } else {
                    Route::Lan
                },
                address: candidate.to_string(),
            });
        }
    }
    None
}

impl CoreEngine {
    /// Registers how the picker window is shown (`true`) and hidden.
    pub fn set_tab_window_handler(&self, handler: impl Fn(bool) + Send + Sync + 'static) {
        let _ = self.tab_window.set(Box::new(handler));
    }

    fn show_tab_window(&self, show: bool) {
        if let Some(handler) = self.tab_window.get() {
            handler(show);
        }
    }

    pub fn tab_picker(&self) -> TabPicker {
        let tabs = self.tabs.lock().unwrap();
        TabPicker {
            round: tabs.round,
            incoming_text: tabs.unread.front().cloned(),
            ..tabs.picker.clone()
        }
    }

    /// Hides the window once it has nothing left to show.
    fn close_if_done(&self) {
        let done = {
            let tabs = self.tabs.lock().unwrap();
            tabs.picker.kind.is_none() && tabs.picker.incoming.is_none() && tabs.unread.is_empty()
        };
        if done {
            self.show_tab_window(false);
        }
    }

    pub fn close_tab_picker(self: &Arc<Self>) {
        // Closing also declines a received tab.
        let declined = self.tabs.lock().unwrap().picker.incoming.take();
        if let Some(tab) = declined {
            self.report_tab(tab.peer_id, tab.id, false);
        }
        {
            let mut tabs = self.tabs.lock().unwrap();
            tabs.round += 1;
            tabs.request = None;
            tabs.picker = TabPicker::default();
            tabs.unread.clear();
        }
        self.show_tab_window(false);
    }

    pub fn set_tab_settings(&self, settings: TabSettings) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.tab_send = settings.sanitized();
        self.persist(&s);
        s.clone()
    }

    /// Where to find a paired peer: its address, Tailscale fallback and key.
    fn tab_route(&self, peer_id: &str) -> Option<(PeerDevice, Option<String>, String)> {
        let peer = {
            let s = self.state.read().unwrap();
            s.peers
                .iter()
                .find(|p| p.id == peer_id && p.paired)
                .cloned()?
        };
        let fallback = self.tailnet_address(&peer.address, &peer.name);
        let key = self.peer_key(peer_id)?;
        Some((peer, fallback, key))
    }

    async fn front_page(self: &Arc<Self>) -> Option<AppHandoffRequest> {
        let worker = Arc::clone(self);
        tokio::task::spawn_blocking(move || worker.driver.extract_active_browser_handoff())
            .await
            .ok()
            .flatten()
    }

    /// The shortcut: reads the front tab, then sends it to the default device
    /// or asks which one.
    pub async fn open_tab_picker(self: &Arc<Self>) {
        // Read first: the picker takes the focus from the browser.
        let request = self.front_page().await;
        let (default_peer, peers) = {
            let s = self.state.read().unwrap();
            let peers: Vec<PeerDevice> = s.peers.iter().filter(|p| p.paired).cloned().collect();
            (s.tab_send.default_peer.clone(), peers)
        };
        let mut message = None;
        if let (Some(id), Some(req)) = (&default_peer, &request) {
            match self.deliver_tab(id, req).await {
                Ok((HandoffStatus::Opened, _)) => return,
                Ok((_, said)) | Err(said) => message = Some(said),
            }
        }

        self.show_picker(
            peers,
            TabPicker {
                kind: Some(PickerKind::Tab),
                url: request.as_ref().map(|r| r.url.clone()),
                app_name: request.as_ref().map(|r| r.app_name.clone()),
                message,
                ..TabPicker::default()
            },
            request,
        );
    }

    /// The send-text shortcut: starts from what is on the clipboard.
    pub async fn open_text_picker(self: &Arc<Self>) {
        let worker = Arc::clone(self);
        let clipboard = tokio::task::spawn_blocking(move || worker.driver.get_clipboard_text())
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let (default_peer, peers) = {
            let s = self.state.read().unwrap();
            let peers: Vec<PeerDevice> = s.peers.iter().filter(|p| p.paired).cloned().collect();
            (s.tab_send.text_default_peer.clone(), peers)
        };
        let mut end = clipboard.len().min(MAX_TEXT);
        while !clipboard.is_char_boundary(end) {
            end -= 1;
        }
        self.show_picker(
            peers,
            TabPicker {
                kind: Some(PickerKind::Text),
                draft: clipboard[..end].to_string(),
                default_peer,
                ..TabPicker::default()
            },
            None,
        );
    }

    /// Shows the device list, then finds out how each device can be reached.
    fn show_picker(
        self: &Arc<Self>,
        peers: Vec<PeerDevice>,
        mut picker: TabPicker,
        request: Option<AppHandoffRequest>,
    ) {
        picker.devices = peers
            .iter()
            .map(|p| TabTarget {
                id: p.id.clone(),
                name: p.name.clone(),
                os: p.os.clone(),
                route: Route::Checking,
            })
            .collect();
        let round = {
            let mut tabs = self.tabs.lock().unwrap();
            tabs.round += 1;
            picker.incoming = tabs.picker.incoming.take();
            tabs.picker = picker;
            tabs.request = request;
            tabs.round
        };
        self.show_tab_window(true);

        for peer in peers {
            let engine = Arc::clone(self);
            tokio::spawn(async move {
                let route = match engine.tab_route(&peer.id) {
                    Some((peer, fallback, key)) => reach(&peer.address, fallback.as_deref(), &key)
                        .await
                        .map_or(Route::Offline, |r| r.route),
                    None => Route::Offline,
                };
                let mut tabs = engine.tabs.lock().unwrap();
                if tabs.round == round {
                    if let Some(target) = tabs.picker.devices.iter_mut().find(|d| d.id == peer.id) {
                        target.route = route;
                    }
                }
            });
        }
    }

    /// Sends a page to one paired device and reports what it answered.
    pub(crate) async fn deliver_tab(
        self: &Arc<Self>,
        peer_id: &str,
        req: &AppHandoffRequest,
    ) -> Result<(HandoffStatus, String), String> {
        let (peer, fallback, key) = self
            .tab_route(peer_id)
            .ok_or_else(|| "Pair this device first".to_string())?;
        let reached = reach(&peer.address, fallback.as_deref(), &key)
            .await
            .ok_or_else(|| format!("{} is offline", peer.name))?;
        // Numbered from the clock, so that an answer outlives a restart here.
        let id = {
            let mut tabs = self.tabs.lock().unwrap();
            tabs.last_id = now_epoch_ms().max(tabs.last_id + 1);
            let id = tabs.last_id;
            if tabs.asked.len() >= MAX_UNREAD {
                tabs.asked.pop_front();
            }
            tabs.asked.push_back((id, peer_id.to_string()));
            id
        };
        let msg = WireMessage::AppHandoffReq(AppHandoffRequest { id, ..req.clone() });
        let (reply, _) = authenticated_roundtrip(&reached.address, &key, &msg, 8000)
            .await
            .map_err(|_| format!("{} did not answer", peer.name))?;
        let WireMessage::AppHandoffRes { status, message } = reply else {
            return Err(format!(
                "{} could not take the tab. Update InputInSync on it",
                peer.name
            ));
        };
        if status != HandoffStatus::Pending {
            self.tabs.lock().unwrap().asked.retain(|a| a.0 != id);
        }
        if matches!(status, HandoffStatus::Opened | HandoffStatus::Pending) {
            self.tally(Tally::Page);
            self.tab_effect(peer.edge, false, format!("Tab sent to {}", peer.name));
        }
        Ok((status, message))
    }

    /// The device chosen in the picker.
    pub async fn send_tab(self: &Arc<Self>, peer_id: &str) -> TabPicker {
        let (round, request) = {
            let mut tabs = self.tabs.lock().unwrap();
            if tabs.picker.sending.is_some() {
                return tabs.picker.clone();
            }
            let Some(request) = tabs.request.clone() else {
                return tabs.picker.clone();
            };
            tabs.picker.sending = Some(peer_id.to_string());
            tabs.picker.waiting = false;
            tabs.picker.message = None;
            (tabs.round, request)
        };
        let result = self.deliver_tab(peer_id, &request).await;
        if self.tabs.lock().unwrap().round != round {
            return self.tab_picker();
        }
        match result {
            Ok((HandoffStatus::Opened, _)) => self.close_tab_picker(),
            Ok((status, said)) => {
                let mut tabs = self.tabs.lock().unwrap();
                tabs.picker.sending = None;
                // The answer may already be in.
                if tabs.picker.message.is_none() {
                    tabs.picker.waiting = status == HandoffStatus::Pending;
                    tabs.picker.message = Some(said);
                }
            }
            Err(said) => {
                let mut tabs = self.tabs.lock().unwrap();
                tabs.picker.sending = None;
                tabs.picker.message = Some(said);
            }
        }
        self.tab_picker()
    }

    /// The other user opened or ignored a tab sent from here.
    pub(crate) fn tab_answered(self: &Arc<Self>, peer_id: &str, id: u64, opened: bool) {
        let name = self
            .state
            .read()
            .unwrap()
            .peers
            .iter()
            .find(|p| p.id == peer_id)
            .map_or_else(|| "The other device".to_string(), |p| p.name.clone());
        let round = {
            let mut tabs = self.tabs.lock().unwrap();
            // Only the device that was asked may answer, and once.
            let before = tabs.asked.len();
            tabs.asked.retain(|a| !(a.0 == id && a.1 == peer_id));
            if tabs.asked.len() == before {
                return;
            }
            if tabs.picker.kind != Some(PickerKind::Tab) {
                return;
            }
            tabs.picker.waiting = false;
            tabs.picker.message = Some(if opened {
                format!("{name} opened it")
            } else {
                format!("{name} ignored it")
            });
            tabs.round
        };
        // A window-less drag or button send left this note in the hub.
        {
            let mut s = self.state.write().unwrap();
            if s.last_error
                .as_ref()
                .is_some_and(|e| e.starts_with("Waiting for"))
            {
                s.last_error = None;
            }
        }
        if opened {
            let engine = Arc::clone(self);
            self.spawn(async move {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                if engine.tabs.lock().unwrap().round == round {
                    engine.close_tab_picker();
                }
            });
        }
    }

    /// Runs in the background, from any thread.
    fn spawn(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        if let Some(runtime) = tokio::runtime::Handle::try_current()
            .ok()
            .or_else(|| self.runtime.get().cloned())
        {
            runtime.spawn(task);
        }
    }

    /// Tells the sender what the user chose.
    fn report_tab(self: &Arc<Self>, peer_id: String, id: u64, opened: bool) {
        if id == 0 {
            return;
        }
        let engine = Arc::clone(self);
        self.spawn(async move {
            if let Some((peer, fallback, key)) = engine.tab_route(&peer_id) {
                if let Some(reached) = reach(&peer.address, fallback.as_deref(), &key).await {
                    let msg = WireMessage::TabAnswer { id, opened };
                    let _ = authenticated_roundtrip(&reached.address, &key, &msg, 3000).await;
                }
            }
        });
    }

    /// The text chosen in the picker goes to one device.
    pub async fn send_text(self: &Arc<Self>, peer_id: &str, text: String) -> TabPicker {
        let round = {
            let mut tabs = self.tabs.lock().unwrap();
            if tabs.picker.sending.is_some() {
                drop(tabs);
                return self.tab_picker();
            }
            tabs.picker.sending = Some(peer_id.to_string());
            tabs.picker.message = None;
            tabs.round
        };
        let result = self.deliver_text(peer_id, text).await;
        if self.tabs.lock().unwrap().round != round {
            return self.tab_picker();
        }
        match result {
            Ok(()) => {
                {
                    let mut tabs = self.tabs.lock().unwrap();
                    tabs.picker.kind = None;
                    tabs.picker.sending = None;
                }
                self.close_if_done();
            }
            Err(said) => {
                let mut tabs = self.tabs.lock().unwrap();
                tabs.picker.sending = None;
                tabs.picker.message = Some(said);
            }
        }
        self.tab_picker()
    }

    pub(crate) async fn deliver_text(
        self: &Arc<Self>,
        peer_id: &str,
        text: String,
    ) -> Result<(), String> {
        if text.trim().is_empty() {
            return Err("There is no text to send".into());
        }
        if text.len() > MAX_TEXT {
            return Err("The text is too long to send (16 KB at most)".into());
        }
        let (peer, fallback, key) = self
            .tab_route(peer_id)
            .ok_or_else(|| "Pair this device first".to_string())?;
        let reached = reach(&peer.address, fallback.as_deref(), &key)
            .await
            .ok_or_else(|| format!("{} is offline", peer.name))?;
        let msg = WireMessage::TextShare { text };
        match authenticated_roundtrip(&reached.address, &key, &msg, 8000).await {
            Ok((WireMessage::AppHandoffRes { status, message }, _)) => {
                if status != HandoffStatus::Opened {
                    return Err(message);
                }
                self.tab_effect(peer.edge, false, format!("Text sent to {}", peer.name));
                Ok(())
            }
            // An older build does not know the message and hangs up.
            _ => Err(format!(
                "{} did not take it. Update InputInSync on it",
                peer.name
            )),
        }
    }

    /// A paired device sent text. It is only shown, never typed or pasted.
    pub(crate) fn receive_text(&self, peer_id: &str, text: String) -> WireMessage {
        let reply = |status, message: String| WireMessage::AppHandoffRes { status, message };
        let (from, edge, receive, device) = {
            let s = self.state.read().unwrap();
            let Some(peer) = s.peers.iter().find(|p| p.id == peer_id) else {
                return reply(HandoffStatus::Error, "Pair this device first".into());
            };
            (
                peer.name.clone(),
                peer.edge,
                s.tab_send.receive_text,
                s.device_name.clone(),
            )
        };
        if !receive || text.len() > MAX_TEXT {
            return reply(
                HandoffStatus::Error,
                format!("{device} is not accepting text"),
            );
        }
        {
            let mut tabs = self.tabs.lock().unwrap();
            if tabs.unread.len() >= MAX_UNREAD {
                tabs.unread.pop_front();
            }
            tabs.unread.push_back(IncomingText {
                from: from.clone(),
                text,
            });
        }
        self.show_tab_window(true);
        self.tab_effect(edge, true, format!("Text from {from}"));
        reply(HandoffStatus::Opened, String::new())
    }

    /// Done reading the oldest text, after copying it if asked.
    pub fn dismiss_text(&self, copy: bool) {
        let text = self.tabs.lock().unwrap().unread.pop_front();
        if let (true, Some(text)) = (copy, text) {
            if let Err(error) = self.driver.set_clipboard_text(&text.text) {
                self.fail(format!("Could not copy the text: {error}"));
            }
        }
        self.close_if_done();
    }

    /// A paired device sent a tab.
    pub(crate) fn receive_tab(
        self: &Arc<Self>,
        peer_id: &str,
        req: AppHandoffRequest,
    ) -> WireMessage {
        let reply = |status, message: String| WireMessage::AppHandoffRes { status, message };
        let wanted = self.accepts(peer_id);
        let (settings, from, edge, device) = {
            let s = self.state.read().unwrap();
            let Some(peer) = s.peers.iter().find(|p| p.id == peer_id) else {
                return reply(HandoffStatus::Error, "Pair this device first".into());
            };
            (
                s.tab_send.clone(),
                peer.name.clone(),
                peer.edge,
                s.device_name.clone(),
            )
        };
        if !settings.receive {
            return reply(
                HandoffStatus::Error,
                format!("{device} is not accepting tabs"),
            );
        }
        if !is_web_url(&req.url) {
            return reply(
                HandoffStatus::Error,
                "Only http and https links can be opened".into(),
            );
        }
        let incoming = IncomingTab {
            from,
            url: req.url,
            app_name: req.app_name,
            app_key: req.app_key,
            edge,
            peer_id: peer_id.to_string(),
            id: req.id,
        };
        let ask = match settings.ask {
            AskBeforeOpen::Never => false,
            AskBeforeOpen::Disconnected => !wanted,
            AskBeforeOpen::Always => true,
        };
        if ask {
            let replaced = self.tabs.lock().unwrap().picker.incoming.replace(incoming);
            if let Some(old) = replaced {
                self.report_tab(old.peer_id, old.id, false);
            }
            self.show_tab_window(true);
            return reply(
                HandoffStatus::Pending,
                format!("Waiting for {device} to accept"),
            );
        }
        let outcome = self.open_received(incoming);
        reply(outcome.status, outcome.message)
    }

    fn open_received(&self, tab: IncomingTab) -> HandoffOutcome {
        let request = AppHandoffRequest {
            app_key: tab.app_key,
            app_name: tab.app_name,
            url: tab.url,
            open_new_window: true,
            id: 0,
        };
        let mut outcome = self.driver.handoff_open_url(&request);
        let fallback = self.state.read().unwrap().tab_send.fallback;
        if outcome.status == HandoffStatus::AppNotFound
            && fallback
            && self.driver.open_in_default_browser(&request.url).is_ok()
        {
            outcome = HandoffOutcome {
                status: HandoffStatus::Opened,
                message: "Opened in the default browser".into(),
            };
        }
        if outcome.status == HandoffStatus::Opened {
            self.tab_effect(tab.edge, true, format!("Tab from {}", tab.from));
        }
        self.state.write().unwrap().handoff_warning =
            (outcome.status == HandoffStatus::AppNotFound).then(|| HandoffWarning {
                app_name: request.app_name,
                url: request.url,
                message: outcome.message.clone(),
            });
        outcome
    }

    /// The user's answer to a received tab.
    pub fn answer_tab(self: &Arc<Self>, accept: bool) {
        let incoming = self.tabs.lock().unwrap().picker.incoming.take();
        if let Some(tab) = incoming {
            let (peer_id, id) = (tab.peer_id.clone(), tab.id);
            let mut opened = false;
            if accept {
                let outcome = self.open_received(tab);
                opened = outcome.status == HandoffStatus::Opened;
                if !opened {
                    self.fail(outcome.message);
                }
            }
            self.report_tab(peer_id, id, opened);
        }
        // Keep the window if the user was also choosing a device to send to.
        self.close_if_done();
    }

    /// The wind at the side of the screen where the other device sits.
    fn tab_effect(&self, edge: ScreenEdge, entering: bool, label: String) {
        let settings = self.state.read().unwrap().tab_send.clone();
        if settings.sound && settings.volume > 0 {
            self.driver.play_warp_sound(settings.volume);
        }
        if !settings.effect {
            return;
        }
        let screens = self.driver.screens();
        let (cursor_x, cursor_y) = self.driver.cursor_position();
        let Some(screen) = screens
            .iter()
            .find(|s| s.contains(cursor_x, cursor_y))
            .or_else(|| screens.first())
            .copied()
        else {
            return;
        };
        if let Some(handler) = self.effects.get() {
            handler(WarpEffect {
                edge,
                x: screen.x + screen.w / 2,
                y: screen.y + screen.h / 2,
                entering,
                screen,
                label: Some(label),
            });
        }
    }
}

#[cfg(test)]
impl CoreEngine {
    pub(crate) fn open_picker_for_test(&self, req: &AppHandoffRequest) {
        let mut tabs = self.tabs.lock().unwrap();
        tabs.picker.kind = Some(PickerKind::Tab);
        tabs.request = Some(req.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shortcuts_that_leave_typing_alone_are_kept() {
        let with = |hid_usage, modifiers| {
            TabSettings {
                shortcut: SwitchTrigger::KeyCombo {
                    hid_usage,
                    modifiers,
                    double_tap: false,
                },
                ..TabSettings::default()
            }
            .sanitized()
            .shortcut
        };
        assert_eq!(with(0x17, 0), SwitchTrigger::Disabled);
        assert_eq!(with(0x17, 2), SwitchTrigger::Disabled);
        assert_eq!(with(0, 5), SwitchTrigger::Disabled);
        assert_ne!(with(0x17, 8), SwitchTrigger::Disabled);
        assert_eq!(
            TabSettings::default().sanitized(),
            TabSettings::default(),
            "the default shortcut is usable"
        );
    }

    #[test]
    fn older_saved_settings_keep_the_defaults() {
        let settings: TabSettings = serde_json::from_str(r#"{"sound":false}"#).unwrap();
        assert!(!settings.sound && settings.effect && settings.receive);
        assert_eq!(settings.ask, AskBeforeOpen::Disconnected);
        assert!(settings.receive_text);
        assert_ne!(settings.text_shortcut, settings.shortcut);
    }
}
