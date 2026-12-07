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
            if super::uuu_pose::is_uuu(&path) {
                return super::uuu_pose::has_header(&header).then_some(SavedPose {
                    name,
                    path,
                    thumbnail,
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
