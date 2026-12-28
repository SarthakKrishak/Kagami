# Kagami

Use your Android phone from a phone-shaped window on Windows: see the screen, tap, type, hear
audio, copy and paste, and drop files onto it. Full screen shows nothing but the phone's picture. Works over USB or Wi-Fi. Free, with no account,
no ads and no cloud: the picture, sound and files stay between the PC and the phone. *Kagami* is Japanese for "mirror".

**Version 1.2.1.** So far it has been tested with one real phone (Android 17, over Wi-Fi) and a simulated one, on Windows 11.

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
| F11 or Alt+Enter, Esc to leave | Full screen: only the phone's picture |
| Ctrl+Shift+R | Turn sideways or upright |
| F10 | Menu |
| Middle-click, Ctrl+1 | Home |
| Ctrl+2 / Ctrl+3 | Recent apps / notifications |
| Ctrl+C / X / V | Copy, cut, paste between PC and phone |
| Ctrl+Up / Down | Volume |
| Ctrl+plus / minus / 0 | Window size |
| Ctrl+Shift+S | Screenshot, saved in Pictures\Kagami |
| Drop files or folders, the toolbar's send button, or Ctrl+Shift+O | Copied to Downloads; an .apk is installed |
| Ctrl+V after copying files or a picture | Copied to Downloads |

Move the window by the phone's frame, and resize it from the frame's corners. The toolbar appears
when the mouse is above the phone. The keys on the right edge are power and volume.

**Full screen** hides everything but the phone's picture. Move the mouse to the top edge for the toolbar.

**Rotate** works even if auto-rotate is off on the phone. The phone's own setting comes back when you turn it upright
again or close Kagami. Some screens, such as many home screens, always stay upright; Kagami says so.

**The ⋯ menu** has picture quality, sound, *Keep phone's screen dark*, *Keep window on top*, and the Wi-Fi settings.

Nothing on the phone is overwritten: a second `photo.jpg` becomes `photo (1).jpg`. The menu can also show the phone's
Downloads, or open a web link you copied on the PC.

Text copied on the PC is offered to the phone when you switch to the window, and text copied on the
phone goes to the PC. Text that a password manager marks as private is only sent if you press Ctrl+V.

## Safety

- A PC can connect only after you tap **Allow** on the phone. Undo it with **Revoke USB debugging authorizations** in
  Developer options, and turn USB debugging off when you're done.
- Kagami adds no app to the phone and doesn't need root.
- Kagami takes the libraries it needs only from Windows' own folder, so another file in your Downloads folder can't slip
  into it.
- The app goes online only to read [latest.txt](website/latest.txt) from its website and, if you click **Update now**, to
  download the new version. Turn that off with **Tell me about new versions** in the menu.
- **Switch to Wi-Fi** uses adb's older network mode, which isn't encrypted. Use it only on a network you trust.

## Speed

A cable responds fastest. Over Wi-Fi, use the 5 GHz band and stay near the router. If the connection can't keep up,
Kagami lowers the picture quality until you reconnect; you can also set **Picture** to **Light** in the menu.

Kagami starts adb in its *burst mode*, where the phone sends without waiting for a reply to every piece. On the phone
tested, that cut the slowest 1% of pictures over Wi-Fi from about 670 ms late to about 30 ms. If a phone can't connect
that way, Kagami goes back to the normal mode by itself. `log.txt` in `%APPDATA%\Kagami` shows how late pictures arrive.

Nothing is decoded while the window is minimized.

## Phones that need special treatment

Kagami should work with any phone from Android 5 up, but phones differ. It handles these cases by itself:

- The phone's video encoder fails or sends nothing: Kagami asks for a smaller picture at 30 frames per second, and if
  that fails too, for Android's own software encoder. It remembers what worked.
- The PC's graphics card can't decode the picture: Kagami uses the processor instead.
- Windows has no media parts ("N" editions): Kagami says which free Windows feature to add.

If a phone still doesn't work, `%APPDATA%\Kagami\log.txt` shows why.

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

1. Raise `version` in `Cargo.toml`, for example to `1.3.0`.
2. Run `.\build.ps1`. It also updates the version, size and checksum on the website.
3. Commit and push. Once the website is updated, running copies of Kagami offer the new version within 12 hours, or the
   next time they start.

`examples\mock_phone.rs` is a pretend phone for testing without hardware. Settings and `log.txt` are
in `%APPDATA%\Kagami`.
