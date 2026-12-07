use crate::{archives, scene_timing};
use serde_json::Value;
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fmt::Write as _,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use walkdir::WalkDir;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::*,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::{
        Shell::{FOLDERID_Documents, SHGetKnownFolderPath},
        WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        },
    },
};

pub fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

pub fn documents_folder() -> io::Result<PathBuf> {
    let mut ptr = std::ptr::null_mut();
    // Windows allocates the returned UTF-16 string with the COM task allocator.
    unsafe {
        let status = SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut ptr);
        if status < 0 || ptr.is_null() {
            return Err(io::Error::other(format!(
                "Could not locate Documents ({status:#x})."
            )));
        }
        let len = (0..).find(|i| *ptr.add(*i) == 0).unwrap();
        let path = OsString::from_wide(std::slice::from_raw_parts(ptr, len));
        CoTaskMemFree(ptr.cast());
        Ok(PathBuf::from(path))
    }
}

pub fn screenshot_folder() -> io::Result<PathBuf> {
    Ok(documents_folder()?
        .join("My Games/FINAL FANTASY VII REBIRTH/Saved/Screenshots/WindowsNoEditor"))
}

pub fn choose_folder(initial: &Path) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new();
    if initial.is_dir() {
        dialog.set_directory(initial).pick_folder()
    } else {
        dialog.pick_folder()
    }
}

pub fn game_processes(include_launcher: bool) -> io::Result<Vec<u32>> {
    // ToolHelp initializes each process entry and the snapshot is closed here.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut result = Vec::new();
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next != 0 {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case("ff7rebirth_.exe")
                || (include_launcher && name.eq_ignore_ascii_case("ff7rebirth.exe"))
            {
                result.push(entry.th32ProcessID);
            }
            next = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        Ok(result)
    }
}

pub fn game_active_at(root: &Path) -> io::Result<bool> {
    Ok(!game_pids_at(root)?.is_empty())
}

fn game_pids_at(root: &Path) -> io::Result<Vec<u32>> {
    let exe = root
        .join(crate::installation::BIN)
        .join("ff7rebirth_.exe")
        .canonicalize()?;
    Ok(game_processes(false)?
        .into_iter()
        .filter(|&pid| {
            let path = unsafe {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if handle.is_null() {
                    return false;
                }
                let mut path = vec![0; 32768];
                let mut len = path.len() as u32;
                let status = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len);
                CloseHandle(handle);
                if status == 0 {
                    return false;
                }
                PathBuf::from(OsString::from_wide(&path[..len as usize]))
            };
            path.canonicalize().is_ok_and(|path| {
                path.to_string_lossy()
                    .eq_ignore_ascii_case(&exe.to_string_lossy())
            })
        })
        .collect())
}

fn game_windows(pids: &[u32]) -> Vec<HWND> {
    struct Search<'a> {
        pids: &'a [u32],
        windows: Vec<HWND>,
    }
    unsafe extern "system" fn collect(hwnd: HWND, context: isize) -> i32 {
        let search = unsafe { &mut *(context as *mut Search<'_>) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if search.pids.contains(&pid) && unsafe { IsWindowVisible(hwnd) } != 0 {
            search.windows.push(hwnd);
        }
        1
    }
    let mut search = Search {
        pids,
        windows: Vec::new(),
    };
    unsafe { EnumWindows(Some(collect), &mut search as *mut Search<'_> as isize) };
    search.windows
}

pub fn close_game_at(root: &Path) -> io::Result<()> {
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let pids = game_pids_at(root)?;
    if pids.is_empty() {
        return Ok(());
    }
    let windows = game_windows(&pids);
    if windows.is_empty() {
        return Err(io::Error::other(
            "Rebirth is still starting. Try again once its window opens.",
        ));
    }
    for window in windows {
        if unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while game_active_at(root)? {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Rebirth did not close. Finish exiting the game, then retry setup.",
            ));
        }
        thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

pub fn wait_for_game_window(root: &Path, deadline: std::time::Instant) -> io::Result<()> {
    loop {
        if !game_windows(&game_pids_at(root)?).is_empty() {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Rebirth did not open a window.",
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

pub fn game_running() -> bool {
    game_processes(false).is_ok_and(|pids| !pids.is_empty())
}

impl super::Desktop {
    pub fn scene(&self, scene: &str, character: &str) -> Result<String, String> {
        let archive = include_str!("../data/scene-packs.tsv")
            .lines()
            .filter_map(|row| row.split_once('\t'))
            .find(|(name, _)| name.eq_ignore_ascii_case(scene))
            .ok_or_else(|| format!("Authored timing was not indexed for {scene}."))?
            .1;
        let cache = self.timing_cache.join(scene);
        let root_name = format!("{scene}.uasset");
        let child_name = format!("{scene}_Character.uasset");
        let locate = |name: &str| {
            WalkDir::new(&cache)
                .into_iter()
                .filter_map(Result::ok)
                .find(|file| {
                    file.file_type().is_file() && file.file_name().eq_ignore_ascii_case(name)
                })
                .map(|file| file.into_path())
        };
        let (root, child) = match (locate(&root_name), locate(&child_name)) {
            (Some(root), Some(child)) => (root, child),
            _ => {
                archives::extract_scene(
                    &self.game.join("End/Content/Paks").join(archive),
                    scene,
                    &cache,
                )
                .map_err(|error| error.to_string())?;
                (cache.join(root_name), cache.join(child_name))
            }
        };
        let timing =
            scene_timing::read(&root, &child, character).map_err(|error| error.to_string())?;
        build_manifest(scene, character, &timing)
    }

    pub fn meshes(&self, id: &str, character: &str) -> Result<String, String> {
        let mut output = String::new();
        if game_running() {
            output.push_str("@game\trunning\n");
        }
        let mods = self.game.join("End/Mods");
        let key = character.split_whitespace().collect::<String>();
        for profile in entries(&mods.join(".retroprofiles")).filter(|path| extension(path, "json"))
        {
            let Ok(contents) = fs::read_to_string(profile) else {
                continue;
            };
            let Ok(profile): Result<Value, _> =
                serde_json::from_str(contents.trim_start_matches('\u{feff}'))
            else {
                continue;
            };
            let Some(outfits) = profile["outfits"].as_array() else {
                continue;
            };
            for outfit in outfits {
                let target = &outfit["match"];
                let Some(owner) = target["character"].as_str() else {
                    continue;
                };
                if !owner.eq_ignore_ascii_case(id) && !owner.eq_ignore_ascii_case(&key) {
                    continue;
                }
                let Some(asset) = target["asset"].as_str().filter(|asset| valid_asset(asset))
                else {
                    continue;
                };
                let name = outfit["displayName"]
                    .as_str()
                    .filter(|label| !label.is_empty())
                    .or_else(|| target["name"].as_str().filter(|label| !label.is_empty()))
                    .unwrap_or_else(|| asset.rsplit('.').next().unwrap());
                let label =
                    beach_label(asset).unwrap_or_else(|| name.replace(['\r', '\n', '\t'], " "));
                writeln!(output, "{asset}\t{label}").unwrap();
            }
        }
        for folder in entries(&mods).filter(|path| path.is_dir()) {
            for plugin in entries(&folder).filter(|path| extension(path, "uplugin")) {
                let Some(plugin) = plugin.file_stem().and_then(OsStr::to_str) else {
                    continue;
                };
                for archive in WalkDir::new(folder.join("Content/Paks"))
                    .into_iter()
                    .filter_map(Result::ok)
                    .filter(|file| file.file_type().is_file() && extension(file.path(), "utoc"))
                {
                    let Ok(list) = archives::list_models(archive.path()) else {
                        continue;
                    };
                    for entry in list.lines() {
                        let Some(package) = entry.strip_suffix(".uasset") else {
                            continue;
                        };
                        let Some((_, body)) = package.rsplit_once("/Model/") else {
                            continue;
                        };
                        if body.is_empty()
                            || !body
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                        {
                            continue;
                        }
                        let mut parts = body.split('_');
                        let owner = parts.next().unwrap();
                        if !owner.eq_ignore_ascii_case(id) && !owner.eq_ignore_ascii_case(&key) {
                            continue;
                        }
                        if parts.any(|part| {
                            ["BNM", "KDI", "Skeleton", "PhysicsAsset", "Condition", "vfx"]
                                .iter()
                                .any(|excluded| part.eq_ignore_ascii_case(excluded))
                        }) {
                            continue;
                        }
                        writeln!(
                            output,
                            "/{plugin}{package}.{body}\t{}",
                            body.replace('_', " ")
                        )
                        .unwrap();
                    }
                }
            }
        }
        Ok(output)
    }
}

fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
}

fn extension(path: &Path, suffix: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(suffix))
}

fn valid_asset(asset: &str) -> bool {
    let Some((package, name)) = asset.rsplit_once('.') else {
        return false;
    };
    let valid = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    package.starts_with('/')
        && package.len() > 1
        && !name.is_empty()
        && name.bytes().all(valid)
        && package
            .bytes()
            .all(|b| valid(b) || matches!(b, b'/' | b'.'))
}

fn beach_label(asset: &str) -> Option<String> {
    let asset = asset.to_ascii_lowercase();
    let tail = asset.strip_prefix("/beachbabes/bp/")?;
    let (style, name) = tail.rsplit_once('.').map(|(path, color)| {
        (
            path.rsplit_once('/').map_or("", |(folders, _)| folders),
            color,
        )
    })?;
    let style = match style {
        "" => "",
        "longhair" => " (Long hair)",
        "yass" => " (Yassified)",
        "longhair/yass" => " (Long hair, Yassified)",
        _ => return None,
    };
    let mut letters = if name == "afteradark" {
        "afterdark"
    } else {
        name
    }
    .chars();
    Some(format!(
        "{}{}{style}",
        letters.next()?.to_uppercase(),
        letters.as_str()
    ))
}

fn build_manifest(scene: &str, character: &str, timing: &str) -> Result<String, String> {
    let mut clips = HashMap::<&str, (Option<&str>, Option<&str>)>::new();
    let scene_path = format!("/{scene}/");
    let character_key = format!("_{character}_");
    for line in include_str!("../data/character-clips.txt").lines() {
        let Some((_, tail)) = line.split_once(&scene_path) else {
            continue;
        };
        let Some(package) = line.strip_suffix(".uasset") else {
            continue;
        };
        let stem = package.rsplit('/').next().unwrap();
        if !stem.contains(&character_key) {
            continue;
        }
        let entry = clips
            .entry(stem.strip_suffix("_FA").unwrap_or(stem))
            .or_default();
        if tail.starts_with("Motion/") {
            entry.0 = Some(package);
        } else if tail.starts_with("Facial/US/")
            || (tail.starts_with("Facial/JP/") && entry.1.is_none())
        {
            entry.1 = Some(package);
        }
    }
    let mut lines = timing.lines();
    let header = lines
        .next()
        .and_then(|header| header.strip_prefix("scene\t"))
        .ok_or_else(|| format!("Could not read the authored timeline for {scene}."))?;
    let rows: Vec<_> = lines
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .collect();
    let faces: HashMap<_, _> = rows
        .iter()
        .filter_map(|row| match row.as_slice() {
            ["track", key, ..] => Some((key.strip_suffix("_FA")?, row)),
            _ => None,
        })
        .collect();
    let object = |path: &str| format!("/Game{path}.{}", path.rsplit('/').next().unwrap());
    let mut output = header.to_owned();
    let mut shots = 0;
    for row in rows.iter() {
        match row.as_slice() {
            ["visible", begin, end] => write!(output, "\n@visible\t{begin}\t{end}").unwrap(),
            ["track", key, begin, end, offset, rate, trim] if !key.ends_with("_FA") => {
                let (body, face) = clips.get(key).copied().unwrap_or_default();
                let body = body.ok_or_else(|| {
                    format!("The authored body asset {key} is missing from the local catalog.")
                })?;
                let face = if let Some(facial) = faces.get(key) {
                    if facial.get(2..7) != row.get(2..7) {
                        return Err(format!(
                            "The facial track for {key} has independent timing."
                        ));
                    }
                    object(face.ok_or_else(|| {
                        format!(
                            "The authored facial asset {key} is missing from the local catalog."
                        )
                    })?)
                } else {
                    String::new()
                };
                if trim.parse::<f64>() != Ok(0.) {
                    return Err(format!("The shot {key} uses a trimmed loop."));
                }
                write!(
                    output,
                    "\n{key}\t{begin}\t{end}\t{offset}\t{rate}\t{}\t{face}",
                    object(body)
                )
                .unwrap();
                shots += 1;
            }
            _ => {}
        }
    }
    if shots == 0 {
        return Err("The scene has no playable shots for this character.".into());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authored_manifest_preserves_visibility_and_pairs_facial_tracks() {
        let scene = "EV_COMON_0010";
        let stem = "EV_COMON_0010_PC0002_00_C0060";
        let timing = format!(
            "scene\t{scene}\t0\t3\ntrack\t{stem}\t1\t2\t0\t1\t0\ntrack\t{stem}_FA\t1\t2\t0\t1\t0\nvisible\t1\t2"
        );
        let output = build_manifest(scene, "PC0002", &timing).unwrap();
        assert!(output.starts_with(&format!("{scene}\t0\t3\n{stem}\t1\t2\t0\t1\t/Game/")));
        assert!(output.contains(&format!(".{stem}_FA\n@visible\t1\t2")));
        assert!(
            build_manifest(scene, "PC0002", &timing.replace("_FA\t1\t2", "_FA\t1\t3")).is_err()
        );
    }
}
