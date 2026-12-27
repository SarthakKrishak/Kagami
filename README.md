# Kagami

Use your Android phone from a phone-shaped window on Windows: see the screen, tap, type, hear
audio, copy and paste, and drop files onto it. Works over USB or Wi-Fi. Free, with no account,
no ads and no cloud: the picture, sound and files stay between the PC and the phone. *Kagami* is Japanese for "mirror".

**Version 1.0.** So far it has only been tested with a simulated phone on Windows 11.

## First-time setup on the phone

1. In the phone's Settings, search for **Build number** and tap it seven times. Some phones call it **OS version**.
2. Search Settings for **USB debugging** and turn it on.
3. Start `Kagami.exe`, plug the phone in, and tap **Allow** on the phone (tick "Always allow").

If the picture shows but clicks do nothing, the phone has a second switch in Developer options, **USB debugging
(Security settings)**. Kagami says so when that happens.

**Wi-Fi:** choose **Use Wi-Fi instead** and plug the phone in once. Kagami moves it to Wi-Fi and says when to unplug.

**No cable at all** (Android 11 or later): choose **Use Wi-Fi instead**, then **I have no cable**, and scan the code from
**Developer options › Wireless debugging › Pair device with QR code**. Only this way makes adb search the network, so
Windows Firewall asks about `adb.exe` the first time: allow it.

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

## Safety

- A PC can connect only after you tap **Allow** on the phone. Undo it with **Revoke USB debugging authorizations** in
  Developer options, and turn USB debugging off when you're done.
- Kagami adds no app to the phone and doesn't need root.
- The app goes online only to read [latest.txt](website/latest.txt) from its website and, if you click **Update now**, to
  download the new version. Turn that off with **Tell me about new versions** in the menu.
- **Switch to Wi-Fi** uses adb's older network mode, which isn't encrypted. Use it only on a network you trust.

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

### Releasing a new version

1. Raise `version` in `Cargo.toml`, for example to `1.1.0`.
2. Run `.\build.ps1`. It also updates the version, size and checksum on the website.
3. Commit and push. Once the website is updated, running copies of Kagami offer the new version within 12 hours, or the
   next time they start.

`examples\mock_phone.rs` is a pretend phone for testing without hardware. Settings and `log.txt` are
in `%APPDATA%\Kagami`.
