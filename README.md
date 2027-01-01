<p align="center">
  <img src="brand/ledge-icon.png" width="112" alt="Ledge icon">
</p>

<h1 align="center">Ledge</h1>

<p align="center">
  A small floating dock for the edge of your screen: mic and speaker mute, media keys, a Google Meet camera switch,
  on-screen pen, live meeting transcription, Bluetooth batteries, and clipboard and file sharing between your own computers over Tailscale.
</p>

<p align="center">
  <a href="https://github.com/Amirnajafi/ledge/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/Amirnajafi/ledge?label=download"></a>
  <img alt="macOS and Windows" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey">
  <img alt="Built with Tauri 2" src="https://img.shields.io/badge/built%20with-Tauri%202-24c8db">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-green"></a>
</p>

---

Ledge sits on any edge of any screen. Collapsed, it's a thin tab. Click it and a row of tools slides out.
To move it, collapse it and drag the tab to another edge or another monitor; it snaps to the nearest edge and remembers where you left it.

## Features

| Tool | Click | Right-click |
|---|---|---|
| **Microphone** | Mute or unmute the default input | Pick the input device, star a favourite, see which apps are listening |
| **Speaker** | Mute or unmute the default output | Pick the output device, star a favourite, see which apps are playing |
| **Pen** | Draw on top of everything, on every monitor and across them (right-click undoes a stroke) | Colour, width, highlighter |
| **Bluetooth** | Battery level of every connected accessory, lowest first | — |
| **Media** | Play / pause | Previous / next |
| **Meet camera** | Turn your camera on or off in the Google Meet call, wherever its tab is | Camera mirror |
| **Clipboard** | Copied text appears on your other computers | Sync on/off, devices |
| **Files** | Send files to another of your computers' Downloads folder | — |
| **Transcribe** | Live transcript of everything your computer plays plus your own voice, saved as Markdown | Speech models, language, folder |
| **Monitors off** | Turn every monitor off while the computer keeps running; any key or mouse movement brings them back | The same on all your computers at once |

Plus:

- **Customisable toolbar.** Show or hide each tool and drag to reorder them (Settings → Toolbar).
- **Global shortcuts** for every action, recorded in Settings → Keys. Ledge itself, the microphone and the speaker each have a toggle plus separate on and off keys.
- **Battery warning.** The Bluetooth icon turns yellow below 20% and red below 10%.
- **Magic Mouse and trackpad extras (macOS).** Tap to click and right/middle-click taps for the Magic Mouse. Slide along a trackpad edge for volume, brightness, blue light or tracks (brightness and blue light change only the screen the pointer is on), and tap a corner to run an action. A bar at the right of that screen shows the percentage as it changes. Record a hold key (say ⌃) and gestures run only while you hold it, anywhere on that half of the trackpad.
- **Settings sync.** One button copies your shortcuts, toolbar, pen and device choices to every other machine.
- **Automatic updates** from this repository's releases (see [Updates](#updates)).

## Install

Download the latest build from [Releases](https://github.com/Amirnajafi/ledge/releases/latest).

### macOS (Apple Silicon, macOS 13+)

1. Download `Ledge-<version>-macos-arm64.zip`, unzip it and move **Ledge.app** to **Applications**.
2. The app is not notarized by Apple, so the first launch needs **right-click → Open → Open**.
   If macOS says the app is damaged, clear the download flag and try again:
   ```bash
   xattr -dr com.apple.quarantine /Applications/Ledge.app
   ```
3. Grant what you use when Ledge asks (Settings → Privacy shows each one):
   - **Accessibility**: typing what you dictate, media keys and trackpad gestures.
   - **Camera**: the mirror.
   - **Automation → Google Chrome**: the Meet camera switch.
   - **Microphone**: dictating and transcribing. **Screen & System Audio Recording**: transcribing.

   For the Meet switch, also turn on **View → Developer → Allow JavaScript from Apple Events** in Chrome.

To start Ledge at login, add it in **System Settings → General → Login Items**.

### Windows 10 / 11 (x64)

Download `Ledge-<version>-windows-x64.exe`, put it somewhere permanent (for example `%LOCALAPPDATA%\Ledge\Ledge.exe`) and run it.
It's a single portable file with no installer. SmartScreen may warn about an unknown publisher: choose **More info → Run anyway**.

To start Ledge at login, put a shortcut to it in `shell:startup`.

| | macOS | Windows |
|---|:-:|:-:|
| Dock, drag to any edge/monitor, toolbar layout | ✓ | ✓ |
| Mic / speaker mute and device picker | ✓ | ✓ |
| Media keys, pen, Meet camera | ✓ | ✓ |
| Monitors off | ✓ | ✓ |
| Clipboard, files, settings sync over Tailscale | ✓ | ✓ |
| Transcription | ✓ (computer audio needs macOS 14.2+) | ✓ |
| Hold to talk | ✓ | ✓ |
| Bluetooth batteries | ✓ | — |
| Magic Mouse and trackpad gestures | ✓ | — |

## Transcription

Click **T**, then **Start transcribe**. Text appears as people talk, labelled *Me*, *Speaker 1*, *Speaker 2* and so on.
**End and save** writes a Markdown file to the folder you chose in Settings → Transcribe (Documents by default); it's also saved every few seconds while you record.

The first time, download a speech model in Settings → Transcribe. Everything runs on your computer: no sound or text leaves it, and the sound is never stored.

| Model | Languages | Speed | Download |
|---|---|---|---|
| NVIDIA Parakeet v3 (recommended) | 25 European | Very fast | 466 MB |
| NVIDIA Parakeet v2 | English | Very fast | 460 MB |
| Whisper Large v3 Turbo | 99 | Needs a fast computer | 538 MB |
| Whisper Small | 99 | Medium | 610 MB |
| Whisper Base | 99 | Fast, less accurate | 198 MB |
| Telegram TinyASR | 75, a few per download | Instant | about 35 MB |

- Speakers are told apart by voice, so expect a wrong label now and then on very short replies or when people talk over each other.
- *Me* is the first voice your microphone hears.
- Tell people when you transcribe them; in many places the law requires it.

The models come from the [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) project's releases and [TinyASR](https://huggingface.co/TelegramMessenger/TinyASR)'s page, and Ledge checks each download against a fixed checksum. The clean-up model is Google's [Gemma 4 E2B](https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF), run by [llama.cpp](https://github.com/ggml-org/llama.cpp).

## Hold to talk

Dictate into any app: hold a key, speak, let go. While you speak, a floating line in the active window shows the text; when you let go, it's typed where your cursor is.
With no text field there, it's copied to the clipboard instead.

Choose the key in **Settings → Transcribe → Hold to talk**: any shortcut, or one key on its own (Fn, right ⌥, right ⌘ or right ⌃; on Windows right Ctrl or right Alt). If a key does nothing, another app may be using it.
It uses the same models as transcription, and can have its own. TinyASR suits it best: it loads at once and writes while you speak.

**Two languages:** download TinyASR for each of them and pick both under *You speak*. Ledge hears which one it is every time you hold the key. Don't mix languages within one dictation.

**Clean up the text** is a switch. Off, what you say is typed as spoken, at once. On, a small language model on your computer first fixes the grammar, drops the "um"s and turns "number one … number two …" into a list. That takes about half a second on an Apple silicon Mac, and longer on a PC without a good graphics card; press the key again to skip it. It needs a 2.4 GB download and about 3 GB of memory while in use. If the result strays from what you said, Ledge types your own words instead.

On a Mac, your clipboard is put back after the text is typed.

## Clipboard and file sharing

Install [Tailscale](https://tailscale.com) and run Ledge on each computer. Ledge finds your other machines on your tailnet by itself.
It needs no account and no server, and nothing leaves your tailnet.

- It listens only on the machine's Tailscale address, port `58431`, so all traffic is WireGuard-encrypted.
- It only talks to devices owned by **your** Tailscale user.
- It skips clipboard items that password managers mark as concealed or transient.
- It shares text only, up to 1 MiB.

## Updates

At launch, and every 12 hours after that, Ledge checks this repository's [latest release](https://github.com/Amirnajafi/ledge/releases/latest).
When a newer version is out, it downloads the build for its platform and installs it:

- **macOS:** Ledge checks the downloaded app's bundle ID and version, swaps it in, and puts the old copy back if the swap fails.
- **Windows:** Ledge replaces its own `.exe`.

Either way, it then restarts.

Downloads come only from `github.com/Amirnajafi/ledge/releases` over HTTPS. Development builds (`tauri dev`) never update.

To check right away, use **Settings → About → Check for updates**.

Machines on the same tailnet can also pass a newer build to each other directly (Settings → About), which is handy for builds that aren't released yet.

## Build from source

Requirements: [Rust](https://rustup.rs), Node.js 20+, and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/).

```bash
git clone https://github.com/Amirnajafi/ledge.git
cd ledge
npm install
npm run tauri dev          # run with hot reload
npm run tauri build        # → src-tauri/target/release/bundle/macos/Ledge.app
```

Release builds are signed with a self-signed certificate named **Ledge Local**. macOS ties privacy permissions to the signature, so this keeps permissions across updates.
If you don't have that certificate, either create one in Keychain Access (Certificate Assistant → Create a Certificate, type *Code Signing*), or build ad-hoc:

```bash
APPLE_SIGNING_IDENTITY=- npm run tauri build
```

Cross-compile the Windows build from a Mac:

```bash
cargo install cargo-xwin && brew install llvm
PATH="/opt/homebrew/opt/llvm/bin:$PATH" npx tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --no-bundle
```

Tests:

```bash
cd src-tauri
cargo test                          # unit tests
cargo test live_ -- --ignored       # touches real audio hardware
```

### Releasing

```bash
npm run release
```

This bumps the patch version, builds macOS and Windows, commits, tags `vX.Y.Z`, pushes, and publishes a GitHub release with both builds attached.
Every running copy of Ledge picks the release up on its next check.
The script needs a clean working tree and `gh auth login`.

## Project layout

```
src/            UI: toolbar, panels, settings (TypeScript, no framework)
src-tauri/src/  native side: audio, media keys, transcription, Meet, pen overlay, Tailscale sync, updates (Rust)
brand/          icon source (ledge-icon.svg) → npx tauri icon brand/ledge-icon.png
scripts/        release.sh
```

## License

[MIT](LICENSE). Includes [TinyASR](https://github.com/dkaraush/tinyasr) by Telegram, [Apache-2.0](src-tauri/vendor/tinyasr/LICENSE).
