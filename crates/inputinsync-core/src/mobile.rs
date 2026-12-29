//! What a mobile controller does goes to whichever device has the pointer: this
//! one, or the peer it is controlling.

use super::*;

impl CoreEngine {
    pub(crate) fn remote_peer(&self) -> Option<String> {
        self.kvm.lock().unwrap().remote_peer().map(str::to_string)
    }

    fn send_to_peer(&self, peer_id: &str, msg: WireMessage) {
        if let Some(tx) = self.kvm_tx.read().unwrap().as_ref() {
            let _ = tx.send((peer_id.to_string(), msg));
        }
    }

    pub(crate) fn host_state(&self) -> HostStatePayload {
        let remote = self.remote_peer();
        let s = self.state.read().unwrap();
        let mut connected = s.peers.iter().filter(|p| p.connected && p.paired);
        match remote.and_then(|id| s.peers.iter().find(|p| p.id == id)) {
            Some(peer) => HostStatePayload {
                name: peer.name.clone(),
                os: peer.os.clone(),
                remote: true,
                switch_to: Some(s.device_name.clone()),
            },
            None => HostStatePayload {
                name: s.device_name.clone(),
                os: s.host_os.clone(),
                remote: false,
                switch_to: connected.next().map(|p| p.name.clone()),
            },
        }
    }

    pub(crate) fn mobile_input(self: &Arc<Self>, msg: WireMessage) {
        if self.is_paused() {
            return;
        }
        if let Some(peer_id) = self.remote_peer() {
            self.forward_input(&peer_id, msg);
            return;
        }
        let driver = &self.driver;
        let _ = match msg {
            WireMessage::MouseMoveRel { dx, dy } => {
                // Pushing past a screen edge crosses over, as a mouse would.
                let (x, y) = driver.cursor_position();
                let event = KvmHookEvent::PointerMove {
                    x,
                    y,
                    dx: dx.into(),
                    dy: dy.into(),
                };
                if self.with_kvm(|kvm, ctx| kvm.on_local(event, ctx, Instant::now())) {
                    return;
                }
                driver.inject_mouse_rel(dx, dy)
            }
            WireMessage::MouseMoveAbs { x_norm, y_norm } => driver.inject_mouse_abs(x_norm, y_norm),
            WireMessage::MouseDown { button } => driver.inject_mouse_button(button, true),
            WireMessage::MouseUp { button } => driver.inject_mouse_button(button, false),
            WireMessage::Wheel { dx, dy, .. } => driver.inject_wheel(dx, dy),
            WireMessage::KeyDown {
                hid_usage,
                modifiers,
            } => {
                // The phone sends modifiers as bits, not as key presses.
                for (bit, key) in MODIFIER_KEYS {
                    if modifiers & bit != 0 {
                        let _ = driver.inject_key(key, modifiers, true);
                    }
                }
                driver.inject_key(hid_usage, modifiers, true)
            }
            WireMessage::KeyUp {
                hid_usage,
                modifiers,
            } => {
                let released = driver.inject_key(hid_usage, modifiers, false);
                for (bit, key) in MODIFIER_KEYS {
                    if modifiers & bit != 0 {
                        let _ = driver.inject_key(key, 0, false);
                    }
                }
                released
            }
            WireMessage::TextInput { text } => driver.inject_text(&text),
            _ => Ok(()),
        };
    }

    fn forward_input(&self, peer_id: &str, msg: WireMessage) {
        let (host_os, peer_os) = {
            let s = self.state.read().unwrap();
            let peer = s.peers.iter().find(|p| p.id == peer_id);
            (
                s.host_os.clone(),
                peer.map(|p| p.os.clone()).unwrap_or_default(),
            )
        };
        // The phone shows the peer's own keys, but the peer swaps Ctrl and Cmd
        // on everything it receives from another system, so swap them first.
        let key = |hid, modifiers| translate_key(hid, modifiers, &peer_os, &host_os);
        match msg {
            WireMessage::KeyDown {
                hid_usage,
                modifiers,
            } => {
                let (hid_usage, modifiers) = key(hid_usage, modifiers);
                let held = MODIFIER_KEYS.iter().filter(|(bit, _)| modifiers & bit != 0);
                for hid_usage in held.map(|(_, hid)| *hid).chain([hid_usage]) {
                    let down = WireMessage::KeyDown {
                        hid_usage,
                        modifiers,
                    };
                    self.send_to_peer(peer_id, down);
                }
            }
            WireMessage::KeyUp {
                hid_usage,
                modifiers,
            } => {
                let (hid_usage, modifiers) = key(hid_usage, modifiers);
                let held = MODIFIER_KEYS.iter().filter(|(bit, _)| modifiers & bit != 0);
                for hid_usage in [hid_usage].into_iter().chain(held.map(|(_, hid)| *hid)) {
                    let up = WireMessage::KeyUp {
                        hid_usage,
                        modifiers,
                    };
                    self.send_to_peer(peer_id, up);
                }
            }
            other => self.send_to_peer(peer_id, other),
        }
    }

    /// Whether the user wants to be connected to this peer.
    pub(crate) fn accepts(&self, peer_id: &str) -> bool {
        let s = self.state.read().unwrap();
        s.peers.iter().any(|p| p.id == peer_id && p.auto_connect)
    }

    /// A picture of this device's screen; empty if it cannot be captured.
    /// A frame of this device's screen, or `None` if it looks like `after`.
    /// A width of zero means the screen cannot be captured.
    pub(crate) async fn screen_frame(
        self: &Arc<Self>,
        max_width: u16,
        region: ScreenRegion,
        after: u64,
    ) -> Option<(u64, WireMessage)> {
        // No screen capture while a game is being played.
        if self.is_paused() {
            return Some((0, no_picture(0, 0)));
        }
        let engine = Arc::clone(self);
        let width = max_width.clamp(320, 1920);
        let captured =
            tokio::task::spawn_blocking(move || engine.driver.capture_screen(width, region, after))
                .await;
        match captured {
            Ok(Ok(shot)) => shot.map(|shot| {
                let frame = WireMessage::ScreenFrame {
                    width: shot.screen.0,
                    height: shot.screen.1,
                    jpeg_bytes: shot.jpeg,
                    region: shot.region,
                };
                (shot.id, frame)
            }),
            _ => Some((0, no_picture(0, 0))),
        }
    }

    pub(crate) fn pointer(&self) -> WireMessage {
        let (x, y) = self.driver.cursor_position();
        let (width, height) = self.driver.main_screen_size();
        let along = |at: i32, size: i32| {
            let size = i64::from(size.max(2)) - 1;
            (i64::from(at).clamp(0, size) * i64::from(u16::MAX) / size) as u16
        };
        WireMessage::Pointer {
            x: along(x, width),
            y: along(y, height),
            visible: (0..width).contains(&x) && (0..height).contains(&y),
        }
    }

    /// Asks a peer over a connection of its own, which keeps pictures from
    /// delaying the input sent to it.
    async fn ask_peer(
        &self,
        peer_id: &str,
        request: &WireMessage,
        link: &mut Option<(String, TcpStream)>,
    ) -> Result<WireMessage, String> {
        if link.as_ref().is_none_or(|(id, _)| id != peer_id) {
            let address = {
                let s = self.state.read().unwrap();
                s.peers
                    .iter()
                    .find(|p| p.id == peer_id)
                    .map(|p| p.address.clone())
            }
            .ok_or("unknown device")?;
            let key = self.peer_key(peer_id).ok_or("device is not paired")?;
            let stream = auth::connect(&address, &key, Duration::from_millis(1500)).await?;
            let _ = stream.set_nodelay(true);
            *link = Some((peer_id.to_string(), stream));
        }
        let (_, stream) = link.as_mut().ok_or("not connected")?;
        let reply = tokio::time::timeout(Duration::from_secs(5), async {
            auth::write_frame(stream, request).await?;
            auth::read_frame(stream, 16 * 1024 * 1024).await
        })
        .await
        .map_err(|_| "timed out".to_string())
        .and_then(|reply| reply.map_err(|e| e.to_string()));
        if reply.is_err() {
            *link = None;
        }
        reply
    }

    pub(crate) fn apps_list(&self) -> Option<AppsListPayload> {
        let apps = self.driver.list_active_apps().ok()?;
        Some(AppsListPayload {
            host_os: self.driver.host_os().to_string(),
            active_pid: apps.iter().find(|a| a.is_active).map_or(0, |a| a.pid),
            apps,
        })
    }

    /// Switches, hides or ends an app without blocking the caller.
    pub(crate) fn spawn_app_command(
        self: &Arc<Self>,
        command: impl FnOnce(&dyn PlatformDriver) -> Result<(), PlatformError> + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        let engine = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            if let Err(error) = command(engine.driver.as_ref()) {
                tracing::warn!("App command failed: {error}");
            }
        })
    }

    /// Asks for the running apps of the device being driven.
    pub(crate) fn request_apps(self: &Arc<Self>, tx: &mpsc::Sender<Vec<u8>>) {
        if let Some(peer_id) = self.remote_peer() {
            self.send_to_peer(&peer_id, WireMessage::AppsListReq);
            return;
        }
        let engine = Arc::clone(self);
        let tx = tx.clone();
        tokio::task::spawn_blocking(move || {
            let list = engine.apps_list().map(WireMessage::AppsListRes);
            if let Some(Ok(bin)) = list.map(|msg| msg.encode()) {
                let _ = tx.blocking_send(bin);
            }
        });
    }

    pub(crate) fn mobile_app_command(
        self: &Arc<Self>,
        command: WireMessage,
        tx: &mpsc::Sender<Vec<u8>>,
    ) {
        let running = match (self.remote_peer(), &command) {
            (Some(peer_id), _) => {
                self.send_to_peer(&peer_id, command);
                None
            }
            (None, &WireMessage::AppActivate { pid, .. }) => {
                Some(self.spawn_app_command(move |d| d.activate_app(pid)))
            }
            (None, &WireMessage::AppAction { pid, action }) => {
                Some(self.spawn_app_command(move |d| d.app_action(pid, action)))
            }
            _ => None,
        };
        // Quitting and switching take a moment to show up in the list.
        let engine = Arc::clone(self);
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Some(running) = running {
                let _ = running.await;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            engine.request_apps(&tx);
        });
    }
}

/// An empty frame: unchanged when it has a size, unavailable when it has none.
pub(crate) fn no_picture(width: u16, height: u16) -> WireMessage {
    WireMessage::ScreenFrame {
        width,
        height,
        jpeg_bytes: Vec::new(),
        region: ScreenRegion::FULL,
    }
}

/// What one phone is looking at.
#[derive(Clone, Copy)]
pub(crate) struct MirrorView {
    pub active: bool,
    pub max_width: u16,
    pub region: ScreenRegion,
    /// Counts the times mirroring was switched on.
    pub starts: u32,
}

impl Default for MirrorView {
    fn default() -> Self {
        Self {
            active: false,
            max_width: 960,
            region: ScreenRegion::FULL,
            starts: 0,
        }
    }
}

const FRAME_INTERVAL: Duration = Duration::from_millis(33);
/// Frames sent but not yet drawn by the phone. Waiting for it lowers the rate on
/// a slow network instead of building up delay.
pub(crate) const FRAMES_IN_FLIGHT: usize = 2;

/// Streams the screen of whichever device has the pointer.
pub(crate) async fn stream_mirror(
    engine: Arc<CoreEngine>,
    view: watch::Receiver<MirrorView>,
    drawn: Arc<Semaphore>,
    frames: mpsc::Sender<Vec<u8>>,
) {
    let mut link = None;
    let mut last = 0;
    let mut seen = (None, 0);
    while !frames.is_closed() {
        let wanted = *view.borrow();
        if !wanted.active {
            link = None;
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        }
        // An acknowledgement that never comes must not freeze the picture.
        let slot = tokio::time::timeout(Duration::from_secs(2), drawn.acquire()).await;
        let slot = slot.ok().and_then(Result::ok);
        let started = Instant::now();
        let target = engine.remote_peer();
        if seen != (target.clone(), wanted.starts) {
            seen = (target.clone(), wanted.starts);
            link = None;
            last = 0;
        }
        let frame = match target {
            Some(peer_id) => {
                let request = WireMessage::MirrorStreamToggle {
                    enabled: true,
                    max_fps: 30,
                    max_width: wanted.max_width,
                    region: wanted.region,
                };
                match engine.ask_peer(&peer_id, &request, &mut link).await {
                    Ok(frame) => Some(frame),
                    Err(_) => Some(no_picture(0, 0)),
                }
            }
            None => engine
                .screen_frame(wanted.max_width, wanted.region, last)
                .await
                .map(|(id, frame)| {
                    last = id;
                    frame
                }),
        };
        let pause = match frame {
            // Unchanged.
            None => FRAME_INTERVAL,
            Some(WireMessage::ScreenFrame {
                width: 1..,
                ref jpeg_bytes,
                ..
            }) if jpeg_bytes.is_empty() => FRAME_INTERVAL,
            Some(frame) => {
                let failed = matches!(frame, WireMessage::ScreenFrame { width: 0, .. });
                if let Ok(bin) = frame.encode() {
                    if frames.send(bin).await.is_err() {
                        break;
                    }
                }
                if failed {
                    Duration::from_secs(1)
                } else {
                    if let Some(slot) = slot {
                        slot.forget();
                    }
                    FRAME_INTERVAL.saturating_sub(started.elapsed())
                }
            }
        };
        tokio::time::sleep(pause).await;
    }
}

/// Sends the pointer's position on its own, so it moves between frames.
pub(crate) async fn stream_pointer(
    engine: Arc<CoreEngine>,
    view: watch::Receiver<MirrorView>,
    out: mpsc::Sender<Vec<u8>>,
) {
    let mut link = None;
    let mut sent = (Vec::new(), 0);
    while !out.is_closed() {
        let wanted = *view.borrow();
        if !wanted.active {
            link = None;
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        }
        let pointer = match engine.remote_peer() {
            Some(peer_id) => engine
                .ask_peer(&peer_id, &WireMessage::PointerReq, &mut link)
                .await
                .ok(),
            None => Some(engine.pointer()),
        };
        // A device that cannot answer, such as an older build, is not hammered.
        if pointer.is_none() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if let Some(bin) = pointer.and_then(|p| p.encode().ok()) {
            let state = (bin, wanted.starts);
            if state != sent && out.try_send(state.0.clone()).is_ok() {
                sent = state;
            }
        }
        tokio::time::sleep(FRAME_INTERVAL).await;
    }
}
