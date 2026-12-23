# Mobile Screen Mirroring

This guide describes the implemented screen mirror used by the zero-install mobile controller. It is a JPEG-over-WebSocket feature; WebRTC, H.264, HEVC, and hardware video encoding are not implemented.

## Runtime flow

1. The mobile controller opens the authenticated `/ws` session and enters **Mirror** mode.
2. It sends `MIRROR_STREAM_TOGGLE` (`0x41`) with the requested maximum width and normalized crop region. Zoom and pan changes update the requested region.
3. `inputinsync-core` captures the local screen through `PlatformDriver::capture_screen`, or requests a frame from the currently controlled peer over a separate authenticated TCP connection. Capture and pointer requests use their own peer connections so large images do not delay KVM input.
4. The platform driver returns a JPEG only when the requested view has changed. The pointer is sent separately as `POINTER` (`0x45`) and is drawn by the mobile page.
5. The mobile page sends `FRAME_ACK` (`0x47`) after drawing a frame or when image decoding fails. The host normally waits for one of two frame slots before sending more. If an acknowledgement is delayed for two seconds, capture resumes so an old phone or stalled page cannot freeze the stream indefinitely.
6. Leaving Mirror mode disables the frame and pointer streams. macOS stops the capture session after three seconds with no capture request.

## Frame and region contract

- `SCREEN_FRAME` (`0x40`) carries full-screen `width` and `height`, a JPEG payload, and the normalized region represented by that JPEG.
- Region values `x`, `y`, `w`, and `h` each span `0..=65535` relative to the full screen. The JPEG is cropped to that region and scaled to the requested maximum width. Full-screen dimensions remain in the message so the client can position and map the crop.
- An empty JPEG with non-zero dimensions means the requested screen content has not changed. A zero width indicates that capture is unavailable.
- Requests are clamped to widths from 320 to 1920 pixels. The stream is paced at up to 30 frames per second, and the mobile quality setting may request a lower width.
- The JPEG does not contain the cursor. The separately transmitted pointer position is normalized against the primary display.
- Direct Touch maps a tap to absolute pointer coordinates within the displayed crop. Trackpad mode continues to send relative pointer movement.

See [`PROTOCOL.md`](PROTOCOL.md) for the binary payload layouts and [`DESIGN_SYSTEM.md`](DESIGN_SYSTEM.md) for the mobile controls.

## Platform capture

| Platform | Capture implementation | Permission or limit |
| :--- | :--- | :--- |
| macOS | ScreenCaptureKit (`SCStream`) in `crates/inputinsync-platform/src/screen_mac.rs`; captures the main display without the pointer and converts the requested crop to JPEG. | macOS 12.3 or later and Screen Recording permission. The stream stops after three idle seconds. |
| Windows | GDI `StretchBlt` capture of the primary display, cropped/scaled and encoded as JPEG in process. | UAC secure desktop and lock screen cannot be captured. |

Both platform implementations satisfy `PlatformDriver::capture_screen`. Keep framing, mobile flow control, pointer delivery, and region semantics in shared crates; place OS capture calls behind the driver.

## Engineering invariants

- Keep screen capture off the input hook thread.
- Do not bake the pointer into captured images; keep pointer updates independent from image changes.
- Compare capture identity before encoding/sending where the platform provides a change signal. Windows computes a content identity because GDI does not provide one.
- Preserve `FRAME_ACK` backpressure and the two-second recovery timeout; do not add an unbounded queue of images.
- Keep screen content within the existing authenticated mobile session and peer authentication flow. Do not log captured pixels, image payloads, or session tokens.
- Update this guide, [`PROTOCOL.md`](PROTOCOL.md), [`ARCHITECTURE.md`](ARCHITECTURE.md), [`PLATFORM_MACOS.md`](PLATFORM_MACOS.md), and [`PLATFORM_WINDOWS.md`](PLATFORM_WINDOWS.md) together when the capture or frame contract changes.
