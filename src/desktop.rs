use iced::{Task, futures::channel::oneshot};
use std::{
    fs,
    io::{self, BufRead},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
#[path = "desktop_windows.rs"]
mod windows;
pub use crate::frame::Frame;
pub use windows::*;

#[derive(Clone)]
pub struct Desktop {
    pub game: PathBuf,
    pub timing_cache: PathBuf,
}
impl Desktop {
    pub fn frame(&self) -> io::Result<Frame> {
        Frame::new()
    }
}

pub fn worker<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
    map: fn(T) -> super::Message,
) -> Task<super::Message> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
    Task::future(async move { rx.await.expect("rePoser worker finished without a result") })
        .map(map)
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPose {
    pub name: String,
    pub path: PathBuf,
    pub thumbnail: Option<PathBuf>,
    pub modified: Option<std::time::SystemTime>,
}

pub fn saved_poses(folder: &Path, character: &str) -> Vec<SavedPose> {
    let Ok(files) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut poses: Vec<_> = files
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            if !super::uuu_pose::is_uuu(&path) && path.extension()?.to_str()? != "tsv" {
                return None;
            }
            let name = path
                .file_stem()?
                .to_str()?
                .trim_start_matches("pose-")
                .to_owned();
            let mut rows = io::BufReader::new(fs::File::open(&path).ok()?).lines();
            let header = rows.next()?.ok()?;
            let thumbnail = pose_thumbnail_path(&path);
            let thumbnail = thumbnail.is_file().then_some(thumbnail);
            let modified = file
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok();
            if super::uuu_pose::is_uuu(&path) {
                return super::uuu_pose::has_header(&header).then_some(SavedPose {
                    name,
                    path,
                    thumbnail,
                    modified,
                });
            }
            if header != super::uuu_pose::TSV_HEADER || rows.next()?.ok()?.is_empty() {
                return None;
            }
            if let Ok(metadata) = fs::read_to_string(sidecar(&path, ".metadata.tsv")) {
                if let Some(owner) = metadata.as_bytes().windows(6).find(|window| {
                    window[..2].eq_ignore_ascii_case(b"PC")
                        && window[2..].iter().all(u8::is_ascii_digit)
                }) {
                    if !owner.eq_ignore_ascii_case(character.as_bytes()) {
                        return None;
                    }
                } else if metadata.to_ascii_lowercase().contains("/beachbabes/")
                    && character != "PC0002"
                {
                    return None;
                }
            }
            Some(SavedPose {
                name,
                path,
                thumbnail,
                modified,
            })
        })
        .collect();
    poses.sort_by_key(|pose| pose.name.to_lowercase());
    poses
}

fn sidecar(p: &Path, suffix: &str) -> PathBuf {
    let mut path = p.as_os_str().to_os_string();
    path.push(suffix);
    path.into()
}

pub fn pose_thumbnail_path(pose: &Path) -> PathBuf {
    sidecar(pose, ".png")
}

fn pose_files(pose: &Path) -> impl Iterator<Item = (&'static str, PathBuf)> {
    ["", ".png", ".metadata.tsv", ".scene.tsv"]
        .into_iter()
        .map(|suffix| (suffix, sidecar(pose, suffix)))
        .filter(|(suffix, path)| suffix.is_empty() || path.is_file())
}

pub fn rename_pose(pose: &Path, stem: &str) -> io::Result<PathBuf> {
    let stem = stem.trim();
    if stem.is_empty()
        || stem.ends_with('.')
        || stem
            .chars()
            .any(|ch| ch.is_control() || r#"\/:*?"<>|"#.contains(ch))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Enter a valid file name.",
        ));
    }
    let extension = pose
        .extension()
        .and_then(|extension| extension.to_str())
        .ok_or_else(|| io::Error::other("Pose extension is missing."))?;
    let target = pose.with_file_name(format!("{stem}.{extension}"));
    if target == pose {
        return Ok(target);
    }
    for suffix in ["", ".png", ".metadata.tsv", ".scene.tsv"] {
        if sidecar(&target, suffix).exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "A pose or sidecar with that name already exists.",
            ));
        }
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (suffix, from) in pose_files(pose) {
        let to = sidecar(&target, suffix);
        if let Err(error) = move_pose_file(&from, &to) {
            let mut rollback_error = None;
            for (original, renamed) in moved.into_iter().rev() {
                if let Err(rollback) = move_pose_file(&renamed, &original) {
                    rollback_error = Some(rollback);
                }
            }
            if let Some(rollback) = rollback_error {
                return Err(io::Error::other(format!(
                    "{error}; could not undo rename: {rollback}"
                )));
            }
            return Err(error);
        }
        moved.push((from, to));
    }
    Ok(target)
}

fn move_pose_file(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    if unsafe {
        MoveFileW(
            wide(from.as_os_str()).as_ptr(),
            wide(to.as_os_str()).as_ptr(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn delete_poses(poses: &[PathBuf], permanent: bool) -> io::Result<()> {
    let paths: Vec<_> = poses
        .iter()
        .flat_map(|pose| pose_files(pose).map(|(_, path)| path))
        .collect();
    if permanent {
        for path in paths {
            fs::remove_file(path)?;
        }
        return Ok(());
    }
    recycle_poses(&paths)
}

fn recycle_poses(paths: &[PathBuf]) -> io::Result<()> {
    use windows_sys::Win32::{Storage::FileSystem::GetDriveTypeW, UI::Shell::*};
    let mut names = Vec::new();
    for path in paths {
        if !fs::symlink_metadata(path)?.is_file() {
            return Err(io::Error::other(
                "The selected pose or sidecar is no longer a regular file.",
            ));
        }
        let absolute = std::path::absolute(path)?;
        let display = absolute.to_string_lossy().replace('/', "\\");
        let plain = display.strip_prefix(r"\\?\").unwrap_or(&display);
        let root = plain.get(..3).filter(|root| root.ends_with(":\\"));
        if !root.is_some_and(|root| unsafe {
            GetDriveTypeW(wide(std::ffi::OsStr::new(root)).as_ptr()) == 3
        }) {
            return Err(io::Error::other(
                "Recycle Bin is unavailable on this drive.",
            ));
        }
        names.extend(wide(std::ffi::OsStr::new(plain)));
    }
    names.push(0);
    let mut operation: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    operation.wFunc = FO_DELETE;
    operation.pFrom = names.as_ptr();
    operation.fFlags =
        (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING)
            as u16;
    let result = unsafe { SHFileOperationW(&mut operation) };
    if result != 0 || operation.fAnyOperationsAborted != 0 {
        return Err(io::Error::other(format!(
            "Recycle operation cancelled or failed ({result})."
        )));
    }
    Ok(())
}

pub fn stage_pose(source: &Path, target: &Path) -> io::Result<()> {
    if super::uuu_pose::is_uuu(source) {
        fs::write(
            target,
            super::uuu_pose::convert(&fs::read_to_string(source)?)?,
        )?;
    } else {
        fs::copy(source, target)?;
    }
    let metadata = sidecar(source, ".metadata.tsv");
    if metadata.is_file() {
        if let Err(error) = fs::copy(metadata, sidecar(target, ".metadata.tsv")) {
            let _ = fs::remove_file(target);
            return Err(error);
        }
    }
    Ok(())
}

pub fn export_pose(source: &Path, target: &Path) -> io::Result<()> {
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut written = Vec::new();
    for suffix in ["", ".metadata.tsv", ".scene.tsv"] {
        let from = sidecar(source, suffix);
        if !suffix.is_empty() && !from.is_file() {
            continue;
        }
        let to = sidecar(target, suffix);
        let result = (|| {
            let mut input = fs::File::open(from)?;
            let mut output = fs::File::create_new(&to)?;
            written.push(to);
            io::copy(&mut input, &mut output)?;
            Ok(())
        })();
        if result.is_err() {
            for path in written {
                let _ = fs::remove_file(path);
            }
            return result;
        }
    }
    for suffix in ["", ".metadata.tsv", ".scene.tsv"] {
        let _ = fs::remove_file(sidecar(source, suffix));
    }
    Ok(())
}

pub fn save_pose_snapshot(target: &Path, snapshot: &str) -> io::Result<()> {
    use io::Write;

    let folder = target
        .parent()
        .ok_or_else(|| io::Error::other("Missing pose folder"))?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(snapshot.as_bytes())?;
    file.persist_noclobber(target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renaming_preserves_pose_extension_and_moves_all_sidecars() {
        let folder = tempfile::tempdir().unwrap();
        let old = folder.path().join("old.uupose");
        let new = folder.path().join("new.uupose");
        for suffix in ["", ".png", ".metadata.tsv", ".scene.tsv"] {
            fs::write(sidecar(&old, suffix), suffix).unwrap();
        }
        assert_eq!(rename_pose(&old, "new").unwrap(), new);
        for suffix in ["", ".png", ".metadata.tsv", ".scene.tsv"] {
            assert!(!sidecar(&old, suffix).exists());
            assert_eq!(fs::read_to_string(sidecar(&new, suffix)).unwrap(), suffix);
        }
    }

    #[test]
    fn discovers_png_sidecars_for_both_uuu_pose_extensions() {
        let folder = tempfile::tempdir().unwrap();
        for extension in ["uupose", "uuupose"] {
            let pose = folder.path().join(format!("pose.{extension}"));
            fs::write(
                &pose,
                "Bone name,x,y,z,qX,qY,qZ,qW,scaleX,scaleY,scaleZ\n0:root,0,0,0,0,0,0,1,1,1,1\n",
            )
            .unwrap();
            image::RgbImage::new(1, 1)
                .save(pose_thumbnail_path(&pose))
                .unwrap();
        }
        let poses = saved_poses(folder.path(), "PC0002");
        assert_eq!(poses.len(), 2);
        for pose in poses {
            assert_eq!(pose.thumbnail, Some(pose_thumbnail_path(&pose.path)));
        }
    }

    #[test]
    fn stages_imported_pose_with_source_animation_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("Tifa.uuupose");
        let target = directory.path().join("studio-pose-1.tsv");
        fs::write(
            &source,
            "Bone name,x,y,z,qX,qY,qZ,qW,scaleX,scaleY,scaleZ\n0:root,0,0,0,0,0,0,1,1,1,1\n",
        )
        .unwrap();
        let metadata = "clip\tseconds\tmesh\tfacial_clip\nAnimSequence /Game/Shot.Shot\t1.25\tSkeletalMesh /Game/Tifa.Tifa\t\n";
        fs::write(sidecar(&source, ".metadata.tsv"), metadata).unwrap();

        stage_pose(&source, &target).unwrap();

        let staged = fs::read_to_string(&target).unwrap();
        assert_eq!(
            staged.lines().next(),
            Some(super::super::uuu_pose::TSV_HEADER)
        );
        assert_eq!(
            fs::read_to_string(sidecar(&target, ".metadata.tsv")).unwrap(),
            metadata
        );
    }
}
