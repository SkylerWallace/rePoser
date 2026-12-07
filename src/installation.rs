use crate::desktop;
use serde_json::Value;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
};

pub const BIN: &str = "End/Binaries/Win64";
const STEAM_APP_ID: &str = "2909400";
const GAME_NAME: &str = "FINAL FANTASY VII REBIRTH";

pub fn detect(home: &Path, preferred: Option<&Path>, browse: bool) -> io::Result<Option<PathBuf>> {
    let saved = home.join("game-root.txt");
    let game = find_game(preferred, &saved);
    if !browse {
        return Ok(game);
    }
    let mut dialog =
        rfd::FileDialog::new().set_title("Choose the Rebirth directory that contains End");
    if let Some(path) = &game {
        dialog = dialog.set_directory(path);
    }
    let Some(path) = dialog.pick_folder() else {
        return Ok(game);
    };
    save_game_root(home, &path)?;
    Ok(Some(path))
}

pub fn save_game_root(home: &Path, path: &Path) -> io::Result<()> {
    if !path.is_absolute() || !is_game(path) {
        return Err(io::Error::other(
            "Enter the full path to the Rebirth directory that contains End.",
        ));
    }
    fs::write(
        home.join("game-root.txt"),
        path.to_string_lossy().as_bytes(),
    )
}

pub fn launch(root: &Path) -> io::Result<()> {
    if is_steam_install(root) {
        return shell_open(&format!("steam://rungameid/{STEAM_APP_ID}"));
    }
    std::process::Command::new(root.join("ff7rebirth.exe"))
        .current_dir(root)
        .spawn()
        .map(|_| ())
}

pub fn can_launch(root: &Path) -> bool {
    is_steam_install(root) || root.join("ff7rebirth.exe").is_file()
}

pub fn connect(home: &Path, root: &Path) -> io::Result<crate::bridge::Bridge> {
    use crate::standalone;
    use std::time::{Duration, Instant};

    let existing = standalone::existing_mods(home, root)?;
    let install = existing.is_some() && !standalone::has_existing_bridge(home, root)?;
    let active = desktop::game_active_at(root)?;
    if (install || !active) && !can_launch(root) {
        return Err(io::Error::other(
            "Could not find the Rebirth launcher for this installation.",
        ));
    }
    if install {
        if active {
            desktop::close_game_at(root)?;
        }
        standalone::install_existing_bridge_at(home, root, existing.as_deref().unwrap())?;
    }
    if !desktop::game_active_at(root)? {
        launch(root)?;
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    desktop::wait_for_game_window(root, deadline)?;
    if existing.is_some() {
        standalone::wait_for_existing_loader(home, root, deadline)?;
    }
    standalone::attach(home, root)
}

pub fn attach_running(home: &Path, root: &Path) -> io::Result<crate::bridge::Bridge> {
    use crate::standalone;
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(60);
    desktop::wait_for_game_window(root, deadline)?;
    if standalone::existing_mods(home, root)?.is_some() {
        if !standalone::has_existing_bridge(home, root)? {
            return Err(io::Error::other(
                "Choose Install and restart to add the bridge to the existing UE4SS installation.",
            ));
        }
        standalone::wait_for_existing_loader(home, root, deadline)?;
    }
    standalone::attach(home, root)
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
