# Kagami

Use your Android phone from a phone-shaped window on Windows: see the screen, tap, type, hear
audio, copy and paste, and drop files onto it. Works over USB or Wi-Fi. Free, with no account,
no ads and no cloud: everything stays between the PC and the phone. *Kagami* is Japanese for "mirror".

**Status:** early version. So far it has only been tested with a simulated phone on Windows 11.

## First-time setup on the phone

1. Search Settings for **Build number** and tap it seven times (Xiaomi, Redmi and POCO: tap **OS version** or **MIUI version**).
2. Search Settings for **Developer options**, open it and turn on **USB debugging**. On Xiaomi, Redmi and POCO, also turn
   on **USB debugging (Security settings)** and restart the phone; without it you can see the screen but not control it.
3. Start `Kagami.exe`, plug the phone in, and tap **Allow** on the phone (tick "Always allow").

To skip the cable, choose **Use Wi-Fi instead** and scan the code from **Developer options ›
Wireless debugging › Pair device with QR code**. The first time, Windows may ask whether `adb.exe`
may use the network: allow it on private networks.

## Using it

| On the PC | On the phone |
| --- | --- |
| Click, drag | Tap, swipe |
| Wheel or two-finger scroll | Scroll |
| Ctrl + wheel, or touchpad pinch | Zoom |
| Right-click, Esc | Back |
| Middle-click, Ctrl+1 | Home |
| Ctrl+2 / Ctrl+3 | Recent apps / notifications |
| Ctrl+C / X / V | Copy, cut, paste between PC and phone |
| Ctrl+Up / Down | Volume |
| Ctrl+plus / minus / 0 | Window size |
| Ctrl+Shift+S | Screenshot, saved in Pictures\Kagami |
| Drop a file / an .apk | Copied to Downloads / installed |

Move the window by the phone's frame, and resize it from the frame's corners. The toolbar appears
when the mouse is above the phone. The keys on the right edge are power and volume.

Text copied on the PC is offered to the phone when you switch to the window, and text copied on the
phone goes to the PC. Text that a password manager marks as private is only sent if you press Ctrl+V.

## Limits

- Android only. Apple does not allow other computers to control an iPhone.
- Apps that block screenshots (banking, streaming video) show a black picture. Android enforces this.
- "Switch to Wi-Fi" lasts until the phone restarts. Pairing with the QR code is permanent.

## Building

Needs Rust and the Visual Studio C++ tools (both free):

    .\build.ps1 -Shortcut

| Part | How |
| --- | --- |
| Window, input, sound | Rust, calling Windows directly |
| Picture | Hardware H.264 decoding (Media Foundation) and Direct3D 11, straight to the compositor |
| Phone side | `scrcpy-server` 5.2 (Apache 2.0), copied over at connect time; nothing is installed |
| Transport | `adb` |

This makes `dist\Kagami.exe`, one file with everything inside, and updates the copy on the
website in `website\`. Commit and push that folder to
update the site: on Vercel, the project uses this repository with `website` as its root directory.

`examples\mock_phone.rs` is a pretend phone for testing without hardware. Settings and `log.txt` are
in `%APPDATA%\Kagami`.
