# <img src="assets/rePoser.png" alt="" width="32"> rePoser

rePoser is a Windows tool for previewing cutscene animations, saving character poses, and capturing portraits in FINAL FANTASY VII REBIRTH.

[![Download for Windows](https://img.shields.io/badge/Download-Windows%20x64-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/SkylerWallace/rePoser/releases/latest/download/rePoser.exe)

## Install

1. Open the standalone Windows x64 `rePoser.exe`.
2. rePoser detects Steam and Epic installations of **FINAL FANTASY VII REBIRTH**. If needed, select **Browse for Rebirth…** and choose the game’s installation folder.
3. Choose the setup action shown for your game. rePoser launches or attaches to Rebirth automatically.

The standalone EXE includes UE4SS, the Lua bridge, and the Oodle decoder. It extracts its runtime under `%LOCALAPPDATA%\rePoser`. If an existing UE4SS needs the bridge, rePoser offers to add it and start Rebirth. Save your game before choosing the restart action. rePoser adds a small Lua loader and enable marker to the existing Mods folder and backs up a previous rePoser script to app data. Existing mods stay enabled. The bundled 1.005 configuration was verified on Steam.

## Using rePoser

See the [rePoser guide](rePoser.md) for controls. With Rebirth and the rePoser bridge running, the selected character's default outfit opens automatically. Select a cutscene or saved pose to load it, then choose a frame using the timeline and transport controls. After attaching rePoser, press **Ctrl+Alt+F10** in Rebirth to launch or restore it.

The desktop app uses Rust and Windows APIs for setup, file dialogs, the framing guide, and PNG export. The embedded retoc library extracts uncached scenes and lists model packages. The standalone build reads compressed scenes using its bundled Oodle decoder.

Closing rePoser unloads the preview and restores the game camera, UI, and temporary capture settings. If rePoser is force-closed, the UE4SS bridge cleans up once the rePoser heartbeat expires. Restart Rebirth after updating the bridge. Poses and screenshots save to `Documents\rePoser` by default. The Saved Poses tab also checks earlier default pose folders.

## Screenshots

**Cutscene playback**

<img src=".github/assets/cutscene-playback.png" alt="The Animations tab and cutscene timeline beside Tifa's in-game preview" width="720">

**Saved poses**

<img src=".github/assets/saved-poses.png" alt="The Saved Poses tab beside Tifa's in-game preview" width="720">

**Portrait capture**

<img src=".github/assets/portrait-capture.png" alt="Pose and screenshot controls beside the portrait framing guide" width="720">

## Building from source

Build with Rust 1.88 or newer and a sibling sk-iced checkout. Supply both local runtime inputs to build a standalone EXE.

- Set `REPOSER_UE4SS_BUNDLE` to the absolute path of a ZIP containing a compatible Rebirth UE4SS runtime. Include `UE4SS.dll`, `UE4SS-settings.ini`, `VTableLayout.ini`, `UE4SS_Signatures/`, `Mods/shared/`, the runtime notices, and the x64 Microsoft redistributables under VC143/ at the ZIP root. Include vcruntime140.dll, msvcp140_atomic_wait.dll, and msvcp140_codecvt_ids.dll in VC143/. For the tested 1.005 configuration, include `Mods/UE4SS1005Fix/dlls/main.dll`. rePoser adds its bridge and mod load list.
- Set `REPOSER_OODLE_DLL` to the absolute path of the Windows x64 `oo2core_9_win64.dll`. The tested decoder was Oodle 2.9.10.

Set RUSTFLAGS to -C target-feature=+crt-static and run `cargo build --release --locked`. The result is `target/release/rePoser.exe`. A source build can compile and run unit tests without the two inputs. Live posing requires the runtime bundle, and compressed archive extraction requires the decoder.

To choose a different game installation from the command line, pass its folder to the app.

    rePoser.exe --game-root "C:\path\to\FINAL FANTASY VII REBIRTH"
