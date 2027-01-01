//! Reads scene and clip lengths from the installed game for the Length columns.
use std::{
    collections::{BTreeMap, HashMap},
    env,
    error::Error,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

#[allow(dead_code)]
#[path = "../src/scene_timing.rs"]
mod scene_timing;

/// The time a character spends on screen, which is what the clip timeline covers.
fn screen_time(timing: &str) -> f64 {
    let (mut shots, mut visible) = (Vec::new(), Vec::new());
    let mut scene = (f64::MIN, f64::MAX);
    for line in timing.lines() {
        let cells: Vec<_> = line.split('\t').collect();
        let span = |a: &str, b: &str| Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?));
        match cells[..] {
            ["scene", _, first, last] => scene = span(first, last).unwrap_or(scene),
            ["visible", first, last] => visible.extend(span(first, last)),
            ["track", key, first, last, ..] if !key.ends_with("_FA") => {
                shots.extend(span(first, last))
            }
            _ => {}
        }
    }
    if visible.is_empty() {
        visible.clone_from(&shots);
    }
    let mut overlaps: Vec<_> = visible
        .iter()
        .flat_map(|&(a, b)| {
            shots
                .iter()
                .map(move |&(c, d)| (a.max(c).max(scene.0), b.min(d).min(scene.1)))
        })
        .filter(|(first, last)| last > first)
        .collect();
    overlaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut total, mut end) = (0., f64::MIN);
    for (first, last) in overlaps {
        total += (last - first.max(end)).max(0.);
        end = end.max(last);
    }
    total
}

fn payload(data: Vec<u8>, class: &str) -> Result<Vec<u8>, String> {
    let package = scene_timing::Package::parse(data)?;
    let found = package
        .payloads()
        .find(|(name, ..)| name.eq_ignore_ascii_case(class));
    found
        .map(|(.., bytes)| bytes.to_vec())
        .ok_or_else(|| format!("No {class}"))
}

/// NumFrames is the first property after the unversioned property header.
fn motion_frames(data: &[u8]) -> Result<i32, String> {
    let (mut at, mut masked, mut first) = (0, 0, true);
    loop {
        let bytes = data.get(at..at + 2).ok_or("Truncated clip")?;
        let fragment = u16::from_le_bytes(bytes.try_into().unwrap());
        at += 2;
        if first && fragment & 0xff != 0 {
            return Err("The clip has no frame count".into());
        }
        first = false;
        if fragment & 0x80 != 0 {
            masked += usize::from(fragment >> 9);
        }
        if fragment & 0x100 != 0 {
            break;
        }
    }
    at += match masked {
        0 => 0,
        1..=8 => 1,
        9..=16 => 2,
        _ => masked.div_ceil(32) * 4,
    };
    let bytes = data.get(at..at + 4).ok_or("Truncated clip")?;
    Ok(i32::from_le_bytes(bytes.try_into().unwrap()))
}

/// The cooked MovieScene ends with its playback range, tick rate, display rate, and signature.
fn scene_length(path: &Path) -> Result<f64, Box<dyn Error>> {
    let movie = payload(fs::read(path)?, "MovieScene")?;
    let tail = &movie[movie.len().checked_sub(42).ok_or("Truncated")?..];
    let number = |at: usize| i32::from_le_bytes(tail[at..at + 4].try_into().unwrap());
    if tail[0] != 1 || tail[5] != 0 || tail[10..12] != [0, 3] || number(12) <= 0 {
        return Err("Unsupported playback range".into());
    }
    Ok(f64::from(number(6) - number(1)) / f64::from(number(12)))
}

fn main() -> Result<(), Box<dyn Error>> {
    let paks = PathBuf::from(env::args_os().nth(1).expect("Pass End/Content/Paks"));
    oodle_loader::set_cache_dir(
        PathBuf::from(env::var_os("LOCALAPPDATA").unwrap())
            .join("RebirthCharacterPoseStudio/resources"),
    );
    let work = Path::new("target/cutscene-audit/lengths");
    fs::create_dir_all(work)?;
    let gameplay: HashMap<_, _> = include_str!("../data/gameplay-clips.txt")
        .lines()
        .map(|clip| (format!("/Motion/Player/{clip}.uasset"), clip))
        .collect();
    let mut frames = BTreeMap::new();
    let mut paths: Vec<_> = fs::read_dir(paks)?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "utoc"))
        .collect();
    paths.sort();
    for path in paths {
        let store = retoc::iostore::open(&path, Default::default())?;
        for chunk in store.chunks() {
            let Some(name) = chunk.path() else { continue };
            let mut parts = name.rsplit('/');
            let (file, parent) = (parts.next().unwrap(), parts.next().unwrap_or_default());
            if name.contains("/Cut/Game/") && parent.starts_with("EV_") {
                let stem = file.strip_suffix(".uasset").unwrap_or_default();
                if stem == parent || stem.strip_suffix("_Character") == Some(parent) {
                    fs::write(work.join(file), chunk.read()?)?;
                }
            } else if let Some(at) = name.find("/Motion/Player/")
                && let Some(&clip) = gameplay.get(&name[at..])
            {
                let head = payload(chunk.read()?, "AnimSequence").or_else(|_| {
                    let stem = file.trim_end_matches(".uasset");
                    let base = stem.rsplit_once('_').map_or(stem, |(base, _)| base);
                    let data = chunk.read().map_err(|error| error.to_string())?;
                    payload(data.clone(), stem).or_else(|_| payload(data, base))
                });
                match head.and_then(|data| motion_frames(&data)) {
                    Ok(count) => drop(frames.insert(clip, count)),
                    Err(error) => eprintln!("{clip}: {error}"),
                }
            }
        }
    }

    let mut casts = BTreeMap::<_, std::collections::BTreeSet<_>>::new();
    for path in include_str!("../data/character-clips.txt").lines() {
        if let Some((_, tail)) = path.split_once("/Motion/")
            && let Some((scene, rest)) = tail.split_once("_PC")
            && let Some(id) = rest.get(..4)
        {
            casts
                .entry(scene.rsplit('/').next().unwrap())
                .or_default()
                .insert(format!("PC{id}"));
        }
    }
    let mut output = BufWriter::new(File::create("data/scene-lengths.tsv")?);
    writeln!(output, "# Scene\tSeconds\tOn-screen seconds by character")?;
    let mut problems = BTreeMap::<String, usize>::new();
    for scene in include_str!("../data/scene-details.tsv").lines().skip(1) {
        let scene = scene.split('\t').next().unwrap();
        let root = work.join(format!("{scene}.uasset"));
        let child = work.join(format!("{scene}_Character.uasset"));
        let mut cells = Vec::new();
        for id in casts.get(scene).into_iter().flatten() {
            match scene_timing::read(&root, &child, id) {
                Ok(timing) => cells.push(format!("{id}={:.3}", screen_time(&timing))),
                Err(error) => *problems.entry(error.to_string()).or_default() += 1,
            }
        }
        match scene_length(&root) {
            Ok(seconds) => writeln!(output, "{scene}\t{seconds:.3}\t{}", cells.join(","))?,
            Err(error) => {
                eprintln!("{scene}: {error}");
                writeln!(output, "{scene}\t-\t{}", cells.join(","))?;
            }
        }
    }
    println!("character clips without a length: {problems:?}");
    println!("{} of {} gameplay clips read", frames.len(), gameplay.len());
    let mut output = BufWriter::new(File::create("data/gameplay-lengths.tsv")?);
    writeln!(output, "# Clip\tFrames (30 fps)")?;
    for clip in include_str!("../data/gameplay-clips.txt").lines() {
        if let Some(count) = frames.get(clip) {
            writeln!(output, "{clip}\t{count}")?;
        }
    }
    Ok(())
}
