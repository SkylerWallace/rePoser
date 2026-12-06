use crate::{
    desktop,
    setup::{Detected, Job},
};
use serde_json::Value;
use std::{
    env, fs, io,
    path::{Component, Path, PathBuf},
};
use walkdir::WalkDir;
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
};

const BIN: &str = "End/Binaries/Win64";
const BRIDGE: &str = "ue4ss/Mods/RetroFitsPortraitPose/Scripts/main.lua";
const SCRIPT: &[u8] = include_bytes!("../RetroFitsPortraitPose/Scripts/main.lua");
const STEAM_APP_ID: &str = "2909400";
const GAME_NAME: &str = "FINAL FANTASY VII REBIRTH";
const FIX_PAGE: &str = "https://www.nexusmods.com/finalfantasy7rebirth/mods/2521?tab=files";
const PAGE: &str = "https://www.nexusmods.com/finalfantasy7rebirth/mods/267?tab=files";

pub fn run(job: Job, home: &Path, preferred: Option<&Path>) -> io::Result<Option<Detected>> {
    let saved = home.join("game-root.txt");
    let mut game = find_game(preferred, &saved);
    match job {
        Job::Initial | Job::Probe => {}
        Job::Open | Job::OpenFix => {
            shell_open(if matches!(job, Job::OpenFix) {
                FIX_PAGE
            } else {
                PAGE
            })
            .map_err(|error| {
                io::Error::other(format!("Could not open the download page: {error}"))
            })?;
            return Ok(None);
        }
        Job::Browse => {
            let dialog =
                rfd::FileDialog::new().set_title("Choose the Rebirth directory that contains End");
            let dialog = if let Some(path) = &game {
                dialog.set_directory(path)
            } else {
                dialog
            };
            let Some(path) = dialog.pick_folder() else {
                return Ok(None);
            };
            if !is_game(&path) {
                return Err(io::Error::other(
                    "Select the Rebirth directory that contains End.",
                ));
            }
            fs::write(saved, path.to_string_lossy().as_bytes())?;
            game = Some(path);
        }
        Job::RestartForBridge => {
            let root = game
                .as_deref()
                .ok_or_else(|| io::Error::other("Choose the game directory first."))?;
            let bin = root.join(BIN);
            if !has_loader(&bin) {
                return Err(io::Error::other(
                    "Install a compatible Rebirth UE4SS package first.",
                ));
            }
            let steam = is_steam_install(root);
            let launcher = root.join("ff7rebirth.exe");
            if !steam && !launcher.is_file() {
                return Err(io::Error::other("Could not find the Rebirth launcher."));
            }
            desktop::force_close_game_at(root)?;
            assert_closed(root)?;
            install_bridge(&bin)?;
            let launched = if steam {
                shell_open(&format!("steam://rungameid/{STEAM_APP_ID}"))
            } else {
                std::process::Command::new(launcher)
                    .current_dir(root)
                    .spawn()
                    .map(|_| ())
            };
            launched.map_err(|error| {
                io::Error::other(format!(
                    "Bridge installed, but Rebirth could not relaunch: {error}"
                ))
            })?;
        }
        Job::InstallBridge | Job::InstallArchive => {
            let root = game
                .as_deref()
                .ok_or_else(|| io::Error::other("Choose the game directory first."))?;
            assert_closed(root)?;
            let bin = root.join(BIN);
            if matches!(job, Job::InstallArchive) {
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Select the Rebirth UE4SS download")
                    .add_filter("ZIP archives", &["zip"]);
                if let Some(profile) = env::var_os("USERPROFILE") {
                    let downloads = PathBuf::from(profile).join("Downloads");
                    if downloads.is_dir() {
                        dialog = dialog.set_directory(downloads);
                    }
                }
                let Some(archive) = dialog.pick_file() else {
                    return Ok(None);
                };
                install_archive(root, &bin, &archive)?;
            } else {
                install_bridge(&bin)?;
            }
        }
    }
    let mut report = Detected {
        game,
        ..Detected::default()
    };
    if let Some(root) = &report.game {
        let bin = root.join(BIN);
        report.loader = has_loader(&bin);
        report.needs_1005_fix = is_version_1005(&bin) && !has_1005_fix(&bin);
        report.bridge = fs::read(bin.join(BRIDGE)).is_ok_and(|bytes| bytes == SCRIPT);
        report.running = desktop::game_running_at(root)?;
        report.active = desktop::game_active_at(root)?;
    }
    Ok(Some(report))
}

fn shell_open(target: &str) -> io::Result<()> {
    let operation = desktop::wide("open");
    let target = desktop::wide(target);
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result <= 32 {
        return Err(io::Error::other(format!("Windows shell error {result}.")));
    }
    Ok(())
}

fn is_steam_install(root: &Path) -> bool {
    let Some(common) = root.parent() else {
        return false;
    };
    let Some(steamapps) = common.parent() else {
        return false;
    };
    if !common
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("common"))
        || !steamapps
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("steamapps"))
    {
        return false;
    }
    let Ok(manifest) =
        fs::read_to_string(steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf")))
    else {
        return false;
    };
    manifest.lines().any(|line| {
        let mut fields = line.split('"').skip(1).step_by(2);
        fields
            .next()
            .is_some_and(|key| key.eq_ignore_ascii_case("installdir"))
            && fields.next().is_some_and(|dir| {
                root.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(dir))
            })
    })
}

fn is_game(root: &Path) -> bool {
    root.join(BIN).join("ff7rebirth_.exe").is_file()
}

fn find_game(preferred: Option<&Path>, saved: &Path) -> Option<PathBuf> {
    if let Some(path) = preferred {
        return is_game(path).then(|| path.to_owned());
    }
    if let Ok(path) = fs::read_to_string(saved) {
        let path = PathBuf::from(path.trim_start_matches('\u{feff}').trim());
        if is_game(&path) {
            return Some(path);
        }
    }
    let steam = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .and_then(|key| key.get_value::<String, _>("SteamPath"))
        .or_else(|_| {
            RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey(r"SOFTWARE\WOW6432Node\Valve\Steam")
                .and_then(|key| key.get_value("InstallPath"))
        });
    if let Ok(steam) = steam {
        let steam = PathBuf::from(steam);
        let vdf =
            fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        let libraries = vdf.lines().filter_map(|line| {
            let mut fields = line.split('"');
            fields.next()?;
            if !fields.next()?.eq_ignore_ascii_case("path") {
                return None;
            }
            fields
                .nth(1)
                .map(|path| PathBuf::from(path.replace("\\\\", "\\")))
        });
        if let Some(path) = std::iter::once(steam)
            .chain(libraries)
            .map(|path| path.join("steamapps/common").join(GAME_NAME))
            .find(|path| is_game(path))
        {
            return Some(path);
        }
    }
    let manifests =
        PathBuf::from(env::var_os("ProgramData")?).join("Epic/EpicGamesLauncher/Data/Manifests");
    fs::read_dir(manifests).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if !path.extension()?.eq_ignore_ascii_case("item") {
            return None;
        }
        let data = fs::read_to_string(path).ok()?;
        let manifest: Value = serde_json::from_str(data.trim_start_matches('\u{feff}')).ok()?;
        if !manifest["DisplayName"]
            .as_str()?
            .to_ascii_uppercase()
            .contains(GAME_NAME)
        {
            return None;
        }
        let root = PathBuf::from(manifest["InstallLocation"].as_str()?);
        is_game(&root).then_some(root)
    })
}

fn has_loader(bin: &Path) -> bool {
    bin.join("dwmapi.dll").is_file() && bin.join("ue4ss/UE4SS.dll").is_file()
}

fn is_version_1005(bin: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };

    let exe = desktop::wide(bin.join("ff7rebirth_.exe").as_os_str());
    let root = desktop::wide(r"\");
    let mut ignored = 0;
    // The version APIs write to the supplied buffer and return a pointer into it.
    unsafe {
        let size = GetFileVersionInfoSizeW(exe.as_ptr(), &mut ignored);
        if size == 0 {
            return false;
        }
        let mut data = vec![0u32; (size as usize).div_ceil(size_of::<u32>())];
        if GetFileVersionInfoW(exe.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return false;
        }
        let mut info = std::ptr::null_mut();
        let mut len = 0;
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut len) == 0
            || info.is_null()
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return false;
        }
        let info = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        info.dwSignature == 0xfeef04bd
            && info.dwProductVersionMS == 0x0001_0000
            && info.dwProductVersionLS == 5
    }
}

fn has_1005_fix(bin: &Path) -> bool {
    let ue4ss = bin.join("ue4ss");
    ue4ss
        .join("UE4SS_Signatures/FText_Constructor.lua")
        .is_file()
        && fs::read_to_string(ue4ss.join("VTableLayout.ini")).is_ok_and(|layout| {
            layout.lines().map(str::trim).any(|line| {
                line == "unk_FF7R_1005_ExtraVirtual"
                    || line.starts_with("; Game version 1.005 inserted one virtual")
            })
        })
}

fn assert_closed(root: &Path) -> io::Result<()> {
    if desktop::game_running_at(root)? {
        return Err(io::Error::other(
            "Close Rebirth before changing its dependencies.",
        ));
    }
    Ok(())
}

fn install_bridge(bin: &Path) -> io::Result<()> {
    use std::io::Write;
    if !has_loader(bin) {
        return Err(io::Error::other(
            "Install a compatible Rebirth UE4SS package first.",
        ));
    }
    let target = bin.join(BRIDGE);
    let scripts = target.parent().unwrap();
    fs::create_dir_all(scripts)?;
    if fs::read(&target).as_deref().ok() != Some(SCRIPT) {
        let mut staged = tempfile::NamedTempFile::new_in(scripts)?;
        staged.write_all(SCRIPT)?;
        if target.is_file() {
            let mut backup = tempfile::Builder::new()
                .prefix("main.lua.before-studio-setup-")
                .suffix(".bak")
                .tempfile_in(scripts)?;
            io::copy(&mut fs::File::open(&target)?, &mut backup)?;
            backup.keep().map_err(|error| error.error)?;
        }
        staged.persist(&target).map_err(|error| error.error)?;
    }
    let marker = scripts.parent().unwrap().join("enabled.txt");
    fs::File::options().create(true).append(true).open(marker)?;
    Ok(())
}

pub fn configure_launcher(root: &Path) -> io::Result<()> {
    use std::io::Write;
    let exe = env::current_exe()?;
    let script = root
        .join(BIN)
        .join(BRIDGE)
        .with_file_name("portrait-studio-native-launcher.txt");
    let mut staged = tempfile::NamedTempFile::new_in(script.parent().unwrap())?;
    writeln!(staged, "{}", exe.display())?;
    staged.persist(script).map_err(|error| error.error)?;
    Ok(())
}

fn install_archive(root: &Path, bin: &Path, path: &Path) -> io::Result<()> {
    assert_closed(root)?;
    if has_loader(bin) {
        return install_bridge(bin);
    }
    let runtime = bin.join("ue4ss");
    let proxy = bin.join("dwmapi.dll");
    let check_empty = || {
        if runtime.exists() || proxy.exists() {
            return Err(io::Error::other(
                "Existing UE4SS files block setup. Use your mod manager to repair UE4SS, then recheck.",
            ));
        }
        Ok(())
    };
    check_empty()?;
    let staging = tempfile::TempDir::new_in(bin)?;
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let mut remaining = 512 * 1024 * 1024u64;
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        let relative = entry
            .enclosed_name()
            .filter(|name| {
                name.components()
                    .all(|part| matches!(part, Component::Normal(s) if safe_component(s)))
            })
            .ok_or_else(|| io::Error::other("The archive contains an invalid staging path."))?;
        if entry.is_dir() {
            continue;
        }
        if entry.is_symlink() {
            return Err(io::Error::other("The archive contains a symbolic link."));
        }
        let target = staging.path().join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut output = fs::File::options()
            .write(true)
            .create_new(true)
            .open(target)?;
        let written = io::copy(&mut std::io::Read::take(entry, remaining + 1), &mut output)?;
        remaining = remaining.checked_sub(written).ok_or_else(|| {
            io::Error::other("The dependency archive expands beyond the setup size limit.")
        })?;
    }
    let candidates: Vec<_> = WalkDir::new(staging.path())
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_type().is_file() && entry.file_name().eq_ignore_ascii_case("dwmapi.dll")
        })
        .filter_map(|entry| entry.path().parent().map(Path::to_owned))
        .filter(|parent| has_loader(parent))
        .collect();
    let [source] = candidates.as_slice() else {
        return Err(io::Error::other(
            "This ZIP does not contain one Rebirth UE4SS runtime and proxy.",
        ));
    };
    install_bridge(source)?;
    assert_closed(root)?;
    check_empty()?;
    fs::rename(source.join("ue4ss"), &runtime)?;
    if let Err(error) = fs::rename(source.join("dwmapi.dll"), &proxy) {
        if let Err(rollback) = fs::rename(&runtime, source.join("ue4ss")) {
            return Err(io::Error::other(format!(
                "Could not publish UE4SS: {error}. Could not restore the staging directory: {rollback}."
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn safe_component(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.contains(':')
        && !name.ends_with(['.', ' '])
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|number| {
                matches!(
                    number,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn recognizes_rebirth_in_a_secondary_steam_library() {
        let temp = tempfile::tempdir().unwrap();
        let steamapps = temp.path().join("steamapps");
        let root = steamapps.join("common").join(GAME_NAME);
        fs::create_dir_all(&root).unwrap();
        assert!(!is_steam_install(&root));
        fs::write(
            steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf")),
            format!("\t\"installdir\"\t\t\"{GAME_NAME}\"\n"),
        )
        .unwrap();
        assert!(is_steam_install(&root));
        assert!(!is_steam_install(&steamapps.join("common/Other Game")));
        assert!(!is_steam_install(&temp.path().join(GAME_NAME)));
    }

    #[test]
    fn native_setup_installs_loader_and_bridge_and_detects_them() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Rebirth");
        let bin = root.join(BIN);
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("ff7rebirth_.exe"), []).unwrap();
        let archive = temp.path().join("ue4ss.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        for name in ["package/dwmapi.dll", "package/ue4ss/UE4SS.dll"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"fixture").unwrap();
        }
        zip.finish().unwrap();
        let before = run(Job::Probe, temp.path(), Some(&root)).unwrap().unwrap();
        assert!(!before.loader && !before.bridge);
        install_archive(&root, &bin, &archive).unwrap();
        let after = run(Job::Probe, temp.path(), Some(&root)).unwrap().unwrap();
        assert!(after.loader && after.bridge);
        let target = bin.join(BRIDGE);
        fs::write(&target, b"old bridge").unwrap();
        install_bridge(&bin).unwrap();
        assert_eq!(fs::read(&target).unwrap(), SCRIPT);
        assert!(
            fs::read_dir(target.parent().unwrap())
                .unwrap()
                .flatten()
                .any(
                    |file| file.path().extension().is_some_and(|ext| ext == "bak")
                        && fs::read(file.path()).unwrap() == b"old bridge"
                )
        );
    }
}
