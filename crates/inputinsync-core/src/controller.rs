//! One remote-control session: the Mobile Web Controller over a WebSocket, and
//! the Android app over an authenticated peer connection. Both run this loop.

use super::*;
use axum::extract::ws::{Message, WebSocket};
use tokio::net::tcp::OwnedReadHalf;

/// The mouse buttons a controller is holding, so a lost one cannot stick.
#[derive(Default)]
struct Held(u8);

impl Held {
    fn note(&mut self, msg: &WireMessage) {
        match *msg {
            WireMessage::MouseDown { button } if button < 8 => self.0 |= 1 << button,
            WireMessage::MouseUp { button } if button < 8 => self.0 &= !(1 << button),
            _ => {}
        }
    }

    fn release(self, engine: &Arc<CoreEngine>) {
        for button in (0..8).filter(|b| self.0 & (1 << b) != 0) {
            engine.mobile_input(WireMessage::MouseUp { button });
        }
    }
}

pub(crate) async fn serve_web(socket: WebSocket, engine: Arc<CoreEngine>) {
    // Sending and receiving are separate, so a large frame on its way out never
    // holds up pointer input on its way in.
    let (mut sink, mut incoming) = socket.split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(16);
    let (frame_tx, mut frames) = mpsc::channel::<Vec<u8>>(1);
    let writer = tokio::spawn(async move {
        loop {
            // Small messages go ahead of the next frame.
            let out = tokio::select! {
                biased;
                Some(out) = rx.recv() => out,
                Some(frame) = frames.recv() => frame,
                else => break,
            };
            if sink.send(Message::Binary(out.into())).await.is_err() {
                break;
            }
        }
    });
    let (in_tx, input) = mpsc::channel(64);
    let reader = tokio::spawn(async move {
        while let Some(Ok(Message::Binary(bytes))) = incoming.next().await {
            let Ok(msg) = WireMessage::decode(&bytes) else {
                continue;
            };
            if in_tx.send(msg).await.is_err() {
                break;
            }
        }
    });
    engine.web_remotes.fetch_add(1, Ordering::SeqCst);
    run(Arc::clone(&engine), input, tx, frame_tx, || true).await;
    engine.web_remotes.fetch_sub(1, Ordering::SeqCst);
    reader.abort();
    writer.abort();
}

/// The Android app's session, on a connection that has proven the phone's key.
/// `replies` is the connection's writer, so frames are bounded by the phone's
/// own acknowledgements.
pub(crate) async fn serve_phone(
    engine: Arc<CoreEngine>,
    mut socket: OwnedReadHalf,
    replies: mpsc::UnboundedSender<WireMessage>,
    remote_id: String,
) {
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(16);
    let (frame_tx, mut frames) = mpsc::channel::<Vec<u8>>(1);
    // Sent again whenever the networks change, so the phone can follow.
    let addresses = {
        let engine = Arc::clone(&engine);
        let replies = replies.clone();
        tokio::spawn(async move {
            let mut sent = Vec::new();
            let mut tick = tokio::time::interval(Duration::from_secs(5));
            loop {
                tick.tick().await;
                let addresses = engine.state.read().unwrap().phone_addresses.clone();
                if addresses != sent {
                    sent = addresses.clone();
                    if replies
                        .send(WireMessage::HostAddresses { addresses })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
    };
    let writer = tokio::spawn(async move {
        loop {
            let out = tokio::select! {
                biased;
                Some(out) = rx.recv() => out,
                Some(frame) = frames.recv() => frame,
                else => break,
            };
            let Ok(msg) = WireMessage::decode(&out) else {
                continue;
            };
            if replies.send(msg).is_err() {
                break;
            }
        }
    });
    let (in_tx, input) = mpsc::channel(64);
    let reader = tokio::spawn(async move {
        // The app sends heartbeats, so silence means it is gone.
        while let Ok(Ok(msg)) = tokio::time::timeout(
            CONTROLLER_SILENCE,
            auth::read_frame(&mut socket, 1024 * 1024),
        )
        .await
        {
            if in_tx.send(msg).await.is_err() {
                break;
            }
        }
    });
    engine
        .state
        .write()
        .unwrap()
        .connected_remotes
        .push(remote_id.clone());
    let checker = Arc::clone(&engine);
    let id = remote_id.clone();
    run(Arc::clone(&engine), input, tx, frame_tx, move || {
        let s = checker.state.read().unwrap();
        s.phone_remote && s.remotes.iter().any(|r| r.id == id)
    })
    .await;
    {
        let mut s = engine.state.write().unwrap();
        if let Some(at) = s.connected_remotes.iter().position(|r| *r == remote_id) {
            s.connected_remotes.remove(at);
        }
    }
    reader.abort();
    writer.abort();
    addresses.abort();
}

/// Carries out what a controller sends and reports what it shows. Ends when the
/// controller disconnects or `allowed` turns false.
async fn run(
    engine: Arc<CoreEngine>,
    mut input: mpsc::Receiver<WireMessage>,
    tx: mpsc::Sender<Vec<u8>>,
    frame_tx: mpsc::Sender<Vec<u8>>,
    allowed: impl Fn() -> bool,
) {
    let (view, watched) = watch::channel(MirrorView::default());
    let drawn = Arc::new(Semaphore::new(FRAMES_IN_FLIGHT));
    tokio::spawn(stream_mirror(
        Arc::clone(&engine),
        watched.clone(),
        Arc::clone(&drawn),
        frame_tx,
    ));
    tokio::spawn(stream_pointer(Arc::clone(&engine), watched, tx.clone()));

    // Listing and switching apps runs system commands, so none of it may block
    // this loop: frames and input keep flowing meanwhile.
    let mut peer_apps = engine.peer_apps.subscribe();
    let mut shown = HostStatePayload::default();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut held = Held::default();
    let send = |msg: WireMessage| {
        if let Ok(bin) = msg.encode() {
            let _ = tx.try_send(bin);
        }
    };

    loop {
        tokio::select! {
            _ = tx.closed() => break,
            // The pointer also moves between devices without the phone asking.
            _ = tick.tick() => {
                if !allowed() {
                    break;
                }
                let state = engine.host_state();
                if state != shown {
                    shown = state.clone();
                    send(WireMessage::HostState(state));
                    engine.request_apps(&tx);
                }
            }
            Ok((peer_id, apps)) = peer_apps.recv() => {
                if engine.remote_peer().as_deref() == Some(peer_id.as_str()) {
                    send(WireMessage::AppsListRes(apps));
                }
            }
            received = input.recv() => {
                let Some(msg) = received else { break };
                if !allowed() {
                    break;
                }
                held.note(&msg);
                match msg {
                    input @ (WireMessage::MouseMoveRel { .. }
                    | WireMessage::MouseMoveAbs { .. }
                    | WireMessage::MouseDown { .. }
                    | WireMessage::MouseUp { .. }
                    | WireMessage::Wheel { .. }
                    | WireMessage::KeyDown { .. }
                    | WireMessage::KeyUp { .. }
                    | WireMessage::TextInput { .. }) => engine.mobile_input(input),
                    WireMessage::SwitchDevice => {
                        engine.with_kvm(|kvm, ctx| kvm.toggle(None, ctx));
                    }
                    WireMessage::Heartbeat { ts_ms } => send(WireMessage::HeartbeatAck { ts_ms }),
                    WireMessage::AppsListReq => engine.request_apps(&tx),
                    command @ (WireMessage::AppActivate { .. } | WireMessage::AppAction { .. }) => {
                        engine.mobile_app_command(command, &tx)
                    }
                    // A link shared to the app opens in this computer's browser.
                    WireMessage::AppHandoffReq(req) if req.app_key == "default" => {
                        send(engine.open_link(&req.url));
                    }
                    WireMessage::AppHandoffReq(req) => send(engine.handle_app_handoff(req)),
                    WireMessage::ClipboardText { fetch, text } => {
                        if let Some(reply) = engine.remote_clipboard(fetch, &text) {
                            send(reply);
                        }
                    }
                    WireMessage::MirrorStreamToggle {
                        enabled, max_width, region, ..
                    } => view.send_modify(|v| {
                        v.starts += u32::from(enabled && !v.active);
                        v.active = enabled;
                        v.max_width = max_width.clamp(320, 1920);
                        v.region = region;
                    }),
                    WireMessage::FrameAck if drawn.available_permits() < FRAMES_IN_FLIGHT => {
                        drawn.add_permits(1);
                    }
                    _ => {}
                }
            }
        }
    }
    view.send_modify(|v| v.active = false);
    held.release(&engine);
}

impl CoreEngine {
    fn open_link(&self, url: &str) -> WireMessage {
        let (status, message) = if !is_web_url(url) {
            (
                HandoffStatus::Error,
                "Only http and https links can be opened",
            )
        } else if self.driver.open_in_default_browser(url).is_ok() {
            (HandoffStatus::Opened, "Opened")
        } else {
            (HandoffStatus::Error, "The link could not be opened")
        };
        WireMessage::AppHandoffRes {
            status,
            message: message.into(),
        }
    }

    /// Reads or writes this computer's clipboard for a controller, within the
    /// Clipboard Sync preference. A write reaches peers through the usual poll.
    fn remote_clipboard(&self, fetch: bool, text: &str) -> Option<WireMessage> {
        if !self.state.read().unwrap().clipboard_sync || self.is_paused() {
            return None;
        }
        if fetch {
            return Some(WireMessage::ClipboardText {
                fetch: false,
                text: self.driver.get_clipboard_text().unwrap_or_default(),
            });
        }
        let _ = self.driver.set_clipboard_text(text);
        None
    }
}
