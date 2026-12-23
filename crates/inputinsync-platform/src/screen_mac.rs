//! In-process screen capture with ScreenCaptureKit. A stream delivers the main
//! display whenever it changes; viewers crop what they need from the latest frame.
//! The pointer is left out, as it is sent separately.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use core_graphics::display::CGDisplay;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use inputinsync_protocol::ScreenRegion;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamOutput,
    SCStreamOutputType, SCWindow,
};

use crate::{encode_jpeg, scale_bgra, PlatformError, ScreenShot};

/// The stream stops, and macOS drops its recording indicator, once unused.
const IDLE_STOP: Duration = Duration::from_secs(3);
const PIXEL_FORMAT_BGRA: u32 = u32::from_be_bytes(*b"BGRA");

struct Frame {
    seq: u64,
    pixels: CFRetained<CVPixelBuffer>,
}

// SAFETY: the buffer is only read, under its base address lock.
unsafe impl Send for Frame {}

#[derive(Default)]
struct Latest {
    frame: Mutex<Option<Frame>>,
    arrived: Condvar,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Sink` has no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "InputInSyncFrameSink"]
    #[ivars = Arc<Latest>]
    struct Sink;

    unsafe impl NSObjectProtocol for Sink {}

    unsafe impl SCStreamOutput for Sink {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind != SCStreamOutputType::Screen {
                return;
            }
            // Updates that carry no picture mean the screen has not changed.
            let Some(pixels) = (unsafe { sample.image_buffer() }) else {
                return;
            };
            let latest = self.ivars();
            let mut frame = latest.frame.lock().unwrap();
            let seq = frame.as_ref().map_or(1, |f| f.seq + 1);
            *frame = Some(Frame { seq, pixels });
            latest.arrived.notify_all();
        }
    }
);

struct Session {
    stream: Retained<SCStream>,
    _sink: Retained<Sink>,
    _queue: DispatchRetained<DispatchQueue>,
    latest: Arc<Latest>,
    display: u32,
    used: Instant,
}

// SAFETY: ScreenCaptureKit objects may be used from any thread, and every use
// here is behind the `SESSION` lock.
unsafe impl Send for Session {}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn failed(what: &str) -> PlatformError {
    PlatformError::Failed(format!("Screen capture: {what}"))
}

fn denied() -> PlatformError {
    PlatformError::PermissionDenied("Screen Recording permission required".into())
}

fn wait<T>(receiver: Receiver<T>) -> Result<T, PlatformError> {
    receiver
        .recv_timeout(Duration::from_secs(4))
        .map_err(|_| failed("macOS did not answer"))
}

fn start(display_id: u32) -> Result<Session, PlatformError> {
    let (sender, receiver) = sync_channel(1);
    let handler = RcBlock::new(
        move |content: *mut SCShareableContent, _error: *mut NSError| {
            // SAFETY: a non-null argument is a valid object that we retain.
            let content = unsafe { Retained::retain(content) };
            let found = content.and_then(|content| {
                let displays = unsafe { content.displays() };
                displays
                    .iter()
                    .find(|d| unsafe { d.displayID() } == display_id)
            });
            let filter = found.map(|display| {
                let none: Retained<NSArray<SCWindow>> = NSArray::new();
                // SAFETY: both arguments are valid for the call.
                unsafe {
                    SCContentFilter::initWithDisplay_excludingWindows(
                        SCContentFilter::alloc(),
                        &display,
                        &none,
                    )
                }
            });
            let _ = sender.send(filter.map(SendFilter));
        },
    );
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
    let filter = wait(receiver)?.ok_or_else(denied)?.0;

    let mode = CGDisplay::new(display_id)
        .display_mode()
        .ok_or_else(|| failed("no display mode"))?;
    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setWidth(mode.pixel_width() as usize);
        config.setHeight(mode.pixel_height() as usize);
        config.setPixelFormat(PIXEL_FORMAT_BGRA);
        config.setShowsCursor(false);
        config.setQueueDepth(5);
        config.setMinimumFrameInterval(CMTime {
            value: 1,
            timescale: 30,
            flags: CMTimeFlags::Valid,
            epoch: 0,
        });
    }

    let latest = Arc::new(Latest::default());
    let sink: Retained<Sink> = {
        let this = Sink::alloc().set_ivars(Arc::clone(&latest));
        // SAFETY: NSObject's `init` takes no arguments.
        unsafe { msg_send![super(this), init] }
    };
    let queue = DispatchQueue::new("com.inputinsync.capture", DispatchQueueAttr::SERIAL);
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), &filter, &config, None)
    };
    unsafe {
        stream.addStreamOutput_type_sampleHandlerQueue_error(
            ProtocolObject::from_ref(&*sink),
            SCStreamOutputType::Screen,
            Some(&queue),
        )
    }
    .map_err(|e| failed(&e.localizedDescription().to_string()))?;

    let (sender, receiver) = sync_channel(1);
    let started = RcBlock::new(move |error: *mut NSError| {
        let _ = sender.send(error.is_null());
    });
    unsafe { stream.startCaptureWithCompletionHandler(Some(&started)) };
    if !wait(receiver)? {
        return Err(denied());
    }

    Ok(Session {
        stream,
        _sink: sink,
        _queue: queue,
        latest,
        display: display_id,
        used: Instant::now(),
    })
}

struct SendFilter(Retained<SCContentFilter>);
// SAFETY: the filter is immutable and handed to exactly one other thread.
unsafe impl Send for SendFilter {}

fn stop(session: Session) {
    unsafe { session.stream.stopCaptureWithCompletionHandler(None) };
}

/// Ends the session once nobody has asked for a frame for a while.
fn stop_when_idle() {
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(1));
        let mut session = SESSION.lock().unwrap();
        if session
            .as_ref()
            .is_none_or(|s| s.used.elapsed() < IDLE_STOP)
        {
            if session.is_none() {
                return;
            }
            continue;
        }
        if let Some(idle) = session.take() {
            stop(idle);
        }
        return;
    });
}

fn latest_frame() -> Result<Arc<Latest>, PlatformError> {
    let display = CGDisplay::main().id;
    let mut session = SESSION.lock().unwrap();
    if session.as_ref().is_some_and(|s| s.display != display) {
        if let Some(old) = session.take() {
            stop(old);
        }
    }
    if session.is_none() {
        *session = Some(start(display)?);
        stop_when_idle();
    }
    let session = session.as_mut().ok_or_else(|| failed("not running"))?;
    session.used = Instant::now();
    Ok(Arc::clone(&session.latest))
}

pub(crate) fn capture(
    max_width: u16,
    region: ScreenRegion,
    after: u64,
) -> Result<Option<ScreenShot>, PlatformError> {
    let latest = latest_frame()?;
    let guard = latest.frame.lock().unwrap();
    let (guard, _) = latest
        .arrived
        .wait_timeout_while(guard, Duration::from_secs(2), |f| f.is_none())
        .unwrap();
    let Some(frame) = guard.as_ref() else {
        return Err(failed("no picture arrived"));
    };
    let id = {
        let mut hasher = DefaultHasher::new();
        (frame.seq, max_width, region).hash(&mut hasher);
        // Sequence numbers restart with the stream.
        Arc::as_ptr(&latest).hash(&mut hasher);
        hasher.finish()
    };
    if id == after {
        return Ok(None);
    }

    // Let new frames arrive while this one is being encoded.
    let pixels = frame.pixels.clone();
    drop(guard);
    let pixels = &*pixels;
    let flags = CVPixelBufferLockFlags::ReadOnly;
    if unsafe { CVPixelBufferLockBaseAddress(pixels, flags) } != 0 {
        return Err(failed("the picture cannot be read"));
    }
    let width = CVPixelBufferGetWidth(pixels);
    let height = CVPixelBufferGetHeight(pixels);
    let stride = CVPixelBufferGetBytesPerRow(pixels);
    let base = CVPixelBufferGetBaseAddress(pixels).cast::<u8>();
    let scaled = (!base.is_null()).then(|| {
        // SAFETY: while locked, the buffer holds `height` rows of `stride` bytes.
        let source = unsafe { std::slice::from_raw_parts(base, stride * height) };
        scale_bgra(source, stride, region.pixels(width, height), max_width)
    });
    unsafe { CVPixelBufferUnlockBaseAddress(pixels, flags) };

    let (out_w, out_h, bgra) = scaled.ok_or_else(|| failed("the picture is empty"))?;
    let bounds = CGDisplay::main().bounds();
    Ok(Some(ScreenShot {
        id,
        screen: (bounds.size.width as u16, bounds.size.height as u16),
        region,
        jpeg: encode_jpeg(&bgra, out_w, out_h)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::ClassType;

    /// Registering checks the delegate method against the ScreenCaptureKit protocol.
    #[test]
    fn frame_sink_class_registers() {
        assert_eq!(Sink::class().name(), c"InputInSyncFrameSink");
    }
}
