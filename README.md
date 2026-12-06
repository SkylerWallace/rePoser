# <img src="assets/rePoser.png" alt="" width="32"> rePoser

rePoser is a Windows tool for previewing cutscene animations, saving character poses, and capturing portraits in FINAL FANTASY VII REBIRTH.

[![Download for Windows](https://img.shields.io/badge/Download-Windows%20x64-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/SkylerWallace/rePoser/releases/latest/download/rePoser.exe)

## Install

1. Download and open `rePoser.exe`.
2. rePoser detects Steam and Epic installations of **FINAL FANTASY VII REBIRTH**. If yours isn’t detected, click **Browse for Rebirth…** and select the game’s installation folder.
3. Follow the setup prompts to install the Rebirth-compatible UE4SS loader and the rePoser bridge. If the game already has a compatible loader, choose **Install bridge** when prompted.
4. Rebirth 1.005 requires a compatible UE4SS build. Use the [UE4SS 1.005 Fix](https://www.nexusmods.com/finalfantasy7rebirth/mods/2521?tab=files) with RE-UE4SS FF7R, or install the [1.005 Compatible loader](https://www.nexusmods.com/finalfantasy7rebirth/mods/267?tab=files).
5. Launch Rebirth after setup finishes. If it was already running, restart it so the bridge can load. When rePoser is waiting, the studio opens automatically once the game starts.

## Using rePoser

See the [rePoser guide](rePoser.md) for controls. With Rebirth and the rePoser bridge running, the selected character's default outfit opens automatically. Select a cutscene or saved pose to load it, then choose a frame using the timeline and transport controls. After opening rePoser once to register its executable, press **Ctrl+Alt+F10** in Rebirth to launch or restore it.

The desktop app uses Rust and Windows APIs for setup, file dialogs, the framing guide, and PNG export. The embedded retoc library extracts uncached scenes and lists model packages. It can fetch its hash-checked Oodle decoder on first use if the decoder is missing.

Closing rePoser unloads the preview and restores the game camera, UI, and temporary capture settings. If rePoser is force-closed, the UE4SS bridge cleans up once the rePoser heartbeat expires. Restart Rebirth after updating the bridge. On upgrade, open `rePoser.exe` once to refresh the in-game hotkey. Poses and screenshots save to `Documents\rePoser` by default. The Saved Poses tab also checks earlier default pose folders.

## Screenshots

**Cutscene playback**

<img src=".github/assets/cutscene-playback.png" alt="The Animations tab and cutscene timeline beside Tifa's in-game preview" width="720">

**Saved poses**

<img src=".github/assets/saved-poses.png" alt="The Saved Poses tab beside Tifa's in-game preview" width="720">

**Portrait capture**

<img src=".github/assets/portrait-capture.png" alt="Pose and screenshot controls beside the portrait framing guide" width="720">

## Building from source

Build from this directory with Rust 1.88 or newer and a sibling sk-iced checkout.

    cargo build --locked

To choose a different game installation from the command line, pass its folder to the app.

    cargo run --locked -- --game-root "C:\path\to\FINAL FANTASY VII REBIRTH"
