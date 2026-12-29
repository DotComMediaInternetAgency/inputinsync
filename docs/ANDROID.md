# Android app

A native remote for InputInSync, in [`android/`](../android). It does what the Mobile Web
Controller does, without a QR code or token.

## Connecting

1. Open InputInSync on the computer and on the phone, on the same network.
2. Tap **Connect** next to the computer (or **Add by address**), then press **Approve** on the
   computer. This happens once.
3. From then on, opening the app goes straight to that computer and reconnects by itself.

The computer tells the phone its LAN addresses, Tailscale name and Tailscale IP. The phone tries
them in turn, so Tailscale works like a dynamic DNS name: install it on both, signed in to the
same tailnet, and no address needs to be typed again. The computer also announces itself to every
Tailscale device. To pair from another network, type the computer's Tailscale name.

Over a plain LAN the traffic is not encrypted (see [`SECURITY.md`](../SECURITY.md)). Tailscale
encrypts it; choose **Tailscale** as the computer's network mode to have the phone prefer it.

## What it does

Trackpad (move, click, right and middle click, scroll, drag), live screen with zoom, follow and
direct touch, running apps (switch, hide, end), switching to the other computer, typing and
special keys, clipboard in both directions, and **Share → InputInSync** to open a link.

With **Settings → Phone → Stay awake while connected** on, the computer does not sleep or lock
from being idle while the phone is connected. Standing by is not connected, so it can lock then.

It cannot reach the macOS login window after a restart: InputInSync starts when you log in.

On the live screen, **⋮** holds direct touch, follow pointer, fill the phone screen, data saver
and reset zoom.
Tap with a second finger, holding the first still or together with it, to right-click. The arrow button hides the mouse buttons and keys; the tabs stay. These choices are remembered.

Once connected, a notification leads back to the computer. Closing the app drops the connection
(standing by) and keeps the notification; tapping it reconnects. The back arrow disconnects and
removes it, and **⋮ → Notification shortcut** turns it off. No background service runs. On Android
14 and newer the notification can also be swiped away.

## Structure

| Package | Holds |
| :--- | :--- |
| `protocol/` | Wire encoding and the HMAC handshake, plain Kotlin with unit tests |
| `net/` | Framed TCP, pairing, the session, discovery |
| `data/` | Paired computers in DataStore, keys encrypted by the Android Keystore |
| `ui/` | Jetpack Compose screens and their view models |

## Google's guidelines

| Guidance | Here |
| :--- | :--- |
| [App architecture](https://developer.android.com/topic/architecture) | UI and data layers, `ViewModel` with `StateFlow`, one-way data flow, manual dependency injection |
| [Jetpack Compose](https://developer.android.com/develop/ui/compose) and [Material 3](https://m3.material.io/) | All screens; InputInSync's colours as the dark colour scheme |
| [Edge to edge](https://developer.android.com/develop/ui/views/layout/edge-to-edge) and [predictive back](https://developer.android.com/guide/navigation/custom-back/predictive-back-gesture) | `enableEdgeToEdge`, insets and IME padding, `BackHandler` |
| [Adaptive layouts](https://developer.android.com/develop/ui/compose/layouts/adaptive) | Bottom bar on phones, rail on larger windows; no orientation lock |
| [Accessibility](https://developer.android.com/guide/topics/ui/accessibility) | 48 dp targets, labels, live regions, buttons for every gesture's click |
| [Security](https://developer.android.com/privacy-and-security/security-tips) | Keystore AES-GCM, no backup of keys, three permissions, no cleartext HTTP |
| [Notifications](https://developer.android.com/develop/ui/views/notifications/notification-permission) | Permission asked once connected; a quiet channel |
| [Lifecycle](https://developer.android.com/topic/libraries/architecture/lifecycle) | The connection and screen stream stop when the app is not visible |
| [Target API](https://developer.android.com/google/play/requirements/target-sdk) | `targetSdk 36`, `minSdk 26` |
| [Icons](https://developer.android.com/develop/ui/views/launch/icon_design_adaptive) | Adaptive and themed icon from the InputInSync symbol |
| [Shrinking](https://developer.android.com/build/shrink-code) | R8 and resource shrinking for release |

When raising `targetSdk` to 37, request
[`ACCESS_LOCAL_NETWORK`](https://developer.android.com/privacy-and-security/local-network-permission)
at runtime, or the app cannot reach the computer.

Publishing on Google Play also needs a signed bundle, a privacy policy and a Data safety form.

## Verify, build and release

`npm run verify:android` runs unit tests and lint without producing an APK. Building, signing and
installing are externally managed and happen only on an explicit request. Release signing reads
`INPUTINSYNC_ANDROID_KEYSTORE`, `..._STORE_PASSWORD`, `..._KEY_ALIAS` and `..._KEY_PASSWORD`;
no key is kept in the repository. The app's version is the one in `package.json`.
