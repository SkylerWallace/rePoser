use std::{
    env, fs,
    io::{BufWriter, Write},
    path::PathBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paks = PathBuf::from(
        env::args_os()
            .nth(1)
            .expect("Pass Rebirth's End/Content/Paks folder"),
    );
    oodle_loader::set_cache_dir(
        PathBuf::from(env::var_os("LOCALAPPDATA").unwrap())
            .join("RebirthCharacterPoseStudio/resources"),
    );
    let out = PathBuf::from("target/cutscene-audit");
    let lighting_only = env::args().nth(2).as_deref() == Some("--lighting-only");
    let attachments_only = env::args().nth(2).as_deref() == Some("--attachments-only");
    let music_only = env::args().nth(2).as_deref() == Some("--music-only");
    fs::create_dir_all(&out)?;
    if music_only {
        fs::create_dir_all(out.join("music"))?;
    }
    if attachments_only {
        fs::create_dir_all(out.join("constraints"))?;
    }
    if lighting_only {
        fs::create_dir_all(out.join("staging"))?;
    }
    let mut index = BufWriter::new(fs::File::create(out.join(if music_only {
        "music/tracks.txt"
    } else if attachments_only {
        "attachment-packages.txt"
    } else if lighting_only {
        "lighting-packages.txt"
    } else {
        "packages.txt"
    }))?);
    let mut paths = fs::read_dir(paks)?
        .map(|e| e.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    let mut jumping = Vec::new();
    for path in &paths {
        if !path.extension().is_some_and(|ext| ext == "utoc") {
            continue;
        }
        let store = retoc::iostore::open(path, Default::default())?;
        for chunk in store.chunks() {
            let Some(p) = chunk.path() else { continue };
            if !p.ends_with(".umap") && !p.ends_with(".uasset") {
                continue;
            }
            let file = p.rsplit('/').next().unwrap();
            // Keep just the name table for direct dependency checks.
            let parent = p.rsplit('/').nth(1).unwrap();
            if music_only {
                if parent == "BGM" && p.contains("/Content/Sound/BGM/") {
                    writeln!(index, "{}", file.trim_end_matches(".uasset"))?;
                } else if p.contains("/Cut/Game/")
                    && parent.starts_with("EV_")
                    && file.strip_suffix("_ManualSE.uasset") == Some(parent)
                    || p.ends_with("/DataObject/Resident/BGMList.uasset")
                {
                    assert!(!file.contains(['\\', ':']));
                    let data = chunk.read()?;
                    let tag = b"/Game/Cut/Clips/Clip_BGM";
                    if file == "BGMList.uasset" || data.windows(tag.len()).any(|s| s == tag) {
                        fs::write(out.join("music").join(file), data)?;
                    }
                } else if p.contains("/Cut/Game/")
                    && parent.starts_with("EV_")
                    && (file.strip_suffix("_CutEvent.uasset") == Some(parent)
                        || file.strip_suffix("_PlannerEvent.uasset") == Some(parent))
                {
                    assert!(!file.contains(['\\', ':']));
                    let data = chunk.read()?;
                    let has = |tag: &[u8]| data.windows(tag.len()).any(|s| s == tag);
                    let jumps = file.ends_with("_CutEvent.uasset")
                        && (has(b"/Game/Cut/Clips/Clip_Jump")
                            || has(b"/Game/Cut/Clips/Clip_StoryJump"));
                    if jumps || has(b"/Game/Cut/Clips/Clip_Fade") {
                        fs::write(out.join("music").join(file), data)?;
                    }
                    if jumps {
                        jumping.push(parent.to_owned());
                    }
                }
                continue;
            }
            if attachments_only {
                if p.contains("/Cut/Game/")
                    && parent.starts_with("EV_")
                    && (file.strip_suffix("_Constraint.uasset") == Some(parent)
                        || file.strip_suffix("_Character.uasset") == Some(parent)
                        || file.strip_suffix("_Camera.uasset") == Some(parent))
                {
                    assert!(!file.contains(['\\', ':']));
                    fs::write(out.join("constraints").join(file), chunk.read()?)?;
                    writeln!(index, "{p}")?;
                }
                continue;
            }
            if lighting_only {
                // Volume assignments are serialized in the field map, including
                // sets where the cutscene has no explicit prop binding.
                if p.contains("/Level/Game/Field/") && file.strip_suffix(".umap") == Some(parent) {
                    assert!(!file.contains(['\\', ':']));
                    let data = chunk.read()?;
                    let tag = b"StreamingVolume_";
                    if data.windows(tag.len()).any(|s| s == tag) {
                        fs::write(out.join("staging").join(file), data)?;
                    }
                    continue;
                }
                if p.contains("/DataObject/")
                    && matches!(
                        file,
                        "EnvironmentSet.uasset"
                            | "EnvironmentSetWrapper.uasset"
                            | "CutSceneListLevel.uasset"
                            | "Location.uasset"
                            | "LocationResident.uasset"
                            | "PlannerLevelSet.uasset"
                    )
                {
                    assert!(!parent.contains(['\\', ':']));
                    fs::write(out.join(format!("{parent}-{file}")), chunk.read()?)?;
                } else if p.contains("/Cut/Game/")
                    && file.starts_with("EV_")
                    && file.ends_with("_Light.uasset")
                    || p.contains("/0001-WORLD/Layout/Lighting/")
                        && file.ends_with(".umap")
                        && !file.contains("_Low")
                    || p.contains("/Layout/")
                        && file.ends_with(".umap")
                        && (file.contains("_TimeSet_") || file.ends_with("_Light.umap"))
                        && !file.contains("_Low")
                {
                    assert!(!file.contains(['\\', ':']));
                    let data = chunk.read()?;
                    let end = u32::from_le_bytes(data[32..36].try_into()?) as usize;
                    fs::write(out.join(file), &data[..end])?;
                } else {
                    continue;
                }
                writeln!(index, "{p}")?;
                continue;
            }
            if p.contains("/Level/Game/Field/")
                && p.contains("/Layout/")
                && file.ends_with("_Gimmick.umap")
                || file.starts_with("EV_")
                    && ((p.contains("/Level/Game/Field/")
                        && parent == "Cut"
                        && file.ends_with(".umap"))
                        || (p.contains("/Cut/Game/")
                            && file.strip_suffix(".uasset") == Some(parent)))
            {
                assert!(!file.contains(['\\', ':']));
                let data = chunk.read()?;
                let end = u32::from_le_bytes(data[32..36].try_into()?) as usize;
                fs::write(out.join(file), &data[..end])?;
            }
            if p.contains("/Cut/Game/") && file.ends_with("_IDTable.uasset")
                || p.contains("/DataObject/")
                    && (file == "CutSceneList.uasset" || p.ends_with("/Resident/CharaSpec.uasset"))
            {
                let name = format!("{parent}-{file}");
                assert!(!name.contains(['\\', ':']));
                fs::write(out.join(name), chunk.read()?)?;
            }
            writeln!(index, "{p}")?;
        }
    }
    // Jumps name a camera cut, so its first frame comes from the camera sequence.
    for path in &paths {
        if jumping.is_empty() || !path.extension().is_some_and(|ext| ext == "utoc") {
            continue;
        }
        let store = retoc::iostore::open(path, Default::default())?;
        for chunk in store.chunks() {
            let Some(p) = chunk.path() else { continue };
            let file = p.rsplit('/').next().unwrap();
            let scene = file.strip_suffix("_Camera.uasset");
            if p.contains("/Cut/Game/") && scene.is_some_and(|s| jumping.iter().any(|j| j == s)) {
                fs::write(out.join("music").join(file), chunk.read()?)?;
            }
        }
    }
    index.flush()?;
    Ok(())
}
