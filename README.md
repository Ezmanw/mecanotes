# Mecanotes

A notes app that clicks. Material 3 Expressive, written in Rust with [Slint](https://slint.dev).

- **Notes** you type, with colours, pins, search and a bin
- **Recordings** on two turning tape reels, with marks, pause and playback speed
- **Lists** that turn a gear as you tick things off
- **Sharing** a list with family and friends as text. Pasting one into a note and pressing the list button turns it back into a list. There is no server.
- **Settings** in a sidebar wound open by a cog rolling along a rack
- Small mechanical clicks and haptics. Every sound is a trimmed recording of a real object.

Narrow windows get the phone layout, wide ones get the desktop layout. Settings > Look > Layout forces either.

## Download

The [latest release](../../releases/tag/latest) has a `.deb`, an Android `.apk` (64-bit ARM, Android 8 or newer), an iOS `.ipa` (iOS 15 or newer) and the web version as a zip.

The `.ipa` has no Apple signature. Install it with TrollStore, on a jailbroken phone with AppSync Unified, or with a tool that signs it for you such as AltStore or Sideloadly.

## Build

| For | Run | Needs |
|---|---|---|
| Any desktop | `cargo run --release` | Rust; on Linux also `libasound2-dev libfontconfig-dev` |
| Debian and Ubuntu | `tools/build_deb.sh` | the same |
| Android | `tools/build_apk.sh` | cargo-ndk, Android SDK 36, NDK 30, a JDK |
| iOS | `tools/build_ios.sh` | a Mac with Xcode, or the iOS workflow on GitHub |
| Web | `tools/build_web.sh` | the `wasm32-unknown-unknown` target |

Linux, Android and web are tested. The iOS version is built on GitHub and only started in the simulator there, not tried on a real iPhone. Windows and macOS use the same code but have not been built yet.

## Keys

Ctrl+N new note, Ctrl+F search, Ctrl+1 to 4 screens, Ctrl+, settings, Esc back.

## Where things live

`ui/` is what you see, `src/app.rs` is what happens, `src/audio.rs` is the sound engine and recorder, `src/platform.rs` is what differs per system. Notes are saved as `notes.json` in `~/.local/share/mecanotes`, with recordings beside it as WAV files. They are not encrypted, and the PIN lock only hides them.

For testing, `MECANOTES_DIR` moves the data folder and `MECANOTES_SILENT` runs without speakers or microphone.
