# <img src="assets/rePoser.png" alt="" width="32"> rePoser

rePoser is a Windows tool for previewing cutscene animations, saving character poses, and capturing portraits in FINAL FANTASY VII REBIRTH.

[![Download for Windows](https://img.shields.io/badge/Download-Windows%20x64-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/SkylerWallace/rePoser/releases/latest/download/rePoser.exe)

## Install

1. Open the standalone Windows x64 `rePoser.exe` from a folder outside the Rebirth installation.
2. rePoser detects Steam and Epic installations of **FINAL FANTASY VII REBIRTH**. If needed, select **Browse for Rebirth…** and choose the game’s installation folder.
3. Choose the setup action shown for your game. rePoser launches or attaches to Rebirth automatically.

The standalone EXE includes the native bridge and stages it in Local AppData for each game session. Normal setup and studio use leave the Rebirth installation untouched.

## Updates

Open **Settings** to check for updates or choose **Update & restart**. **Check automatically** is the default. rePoser checks GitHub at startup and every six hours while open and shows a badge on Settings when a release is available. **Update automatically** installs and restarts from the setup screen, or installs when you close an open Studio session. **Manual** checks only when you click **Check for updates**.

rePoser verifies the standalone executable against the SHA-256 digest published with the GitHub release. It replaces the executable in place and keeps the previous copy beside it as `rePoser.exe.reposer-backup`.

## Using rePoser

See the [rePoser guide](rePoser.md) for controls. With Rebirth and the rePoser bridge running, the selected character's default outfit opens automatically. Select a cutscene or saved pose to load it, then choose a frame using the timeline and transport controls. After attaching rePoser, press **Ctrl+Alt+F10** in Rebirth to launch or restore it.

The **Cutscenes** tab plays whole cutscenes in the game, with their cast, scenery, camera, and music, on a timeline you can scrub. This is experimental, and some scenes still have wrong lighting or missing pieces. Load a separate save first and don't save your main progress afterward. See [Full cutscenes](rePoser.md#full-cutscenes-experimental).

The desktop app uses Rust and Windows APIs for setup, file dialogs, the framing guide, and PNG export. The embedded retoc library extracts uncached scenes and lists model packages. The Oodle decoder is verified and cached under `%LOCALAPPDATA%\rePoser\resources` on first use. rePoser reuses a verified copy from an older build's EXE folder when available, or downloads the decoder on demand.

Closing rePoser unloads the preview and restores the game camera, UI, and temporary capture settings. If rePoser is force-closed, the bridge cleans up once the rePoser heartbeat expires. Restart Rebirth after updating the bridge. Poses save to `Documents\rePoser\Poses` by default, and screenshots save to `Documents\rePoser\Screenshots`. Use **Up** in Saved Poses to reach poses saved in the old default folder.

## Screenshots

**Cutscene playback**

<img src=".github/assets/cutscene-playback.png" alt="The Animations tab and cutscene timeline beside Tifa's in-game preview" width="720">

**Saved poses**

<img src=".github/assets/saved-poses.png" alt="The Saved Poses tab beside Tifa's in-game preview" width="720">

**Portrait capture**

<img src=".github/assets/portrait-capture.png" alt="Pose and screenshot controls beside the portrait framing guide" width="720">

## Building from source

Build with Rust 1.88 or newer, the Visual Studio C++ build tools, and a sibling sk-iced checkout. Cargo builds the native bridge and embeds it with the Studio script in the EXE.

Set `RUSTFLAGS` to `-C target-feature=+crt-static` and run `cargo build --release --locked`. The result is `target/release/rePoser.exe`.

To rebuild the separate CUE4Parse download, run `./tools/cue4parse-export/package.ps1` with the .NET 10 SDK. It produces `reposer-cue4parse.zip` with the Windows export helper and its runtime. Render in Blender gets the exporter and Tifa's studio face pack from [GitHub Releases](https://github.com/SkylerWallace/rePoser/releases/tag/blender-assets-v1) on first use. Update the release URL, sizes, and SHA-256 hashes in `src/blender_assets.rs` when publishing a new asset release.

To choose a different game installation from the command line, pass its folder to the app.

    rePoser.exe --game-root "C:\path\to\FINAL FANTASY VII REBIRTH"
