//! Sequencer properties in Rebirth's extracted UE4 IoStore packages.
use std::{collections::HashMap, fmt::Write, fs, path::Path};

type Result<T> = std::result::Result<T, String>;
type Range = (i32, i32);
type Props<'a> = HashMap<&'a str, &'a [u8]>;

fn bytes(data: &[u8], at: usize, size: usize) -> Result<&[u8]> {
    at.checked_add(size)
        .and_then(|end| data.get(at..end))
        .ok_or_else(|| "Truncated Sequencer data".into())
}
fn word(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(bytes(data, at, 4)?.try_into().unwrap()))
}
fn int(data: &[u8], at: usize) -> Result<i32> {
    Ok(word(data, at)? as i32)
}

pub(crate) struct Package {
    data: Vec<u8>,
    names: Vec<String>,
    exports: Vec<(usize, usize, usize, usize)>,
}

impl Package {
    fn read(path: &Path) -> Result<Self> {
        let data = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(data)
    }

    pub(crate) fn parse(data: Vec<u8>) -> Result<Self> {
        let field = |index: usize| word(&data, index * 4).map(|v| v as usize);
        let (names_at, names_size) = (field(6)?, field(7)?);
        let (table, bundles, graph, graph_size) = (field(11)?, field(12)?, field(13)?, field(14)?);
        if names_at != 64
            || table > bundles
            || (bundles - table) % 72 != 0
            || bundles + 8 > graph
            || (graph - bundles - 8) % 8 != 0
        {
            return Err("Unsupported Rebirth package layout".into());
        }
        let mut names = Vec::new();
        let mut map = bytes(&data, names_at, names_size)?;
        while !map.is_empty() {
            let header = bytes(map, 0, 2)?;
            let wide = header[0] & 128 != 0;
            let size = (usize::from(header[0] & 127) * 256 + usize::from(header[1]))
                * if wide { 2 } else { 1 };
            let offset = 2 + usize::from(wide && (map.len() ^ names_size) & 1 == 1);
            let name = bytes(map, offset, size)?;
            names.push(if wide {
                String::from_utf16(
                    &name
                        .chunks_exact(2)
                        .map(|p| u16::from_le_bytes([p[0], p[1]]))
                        .collect::<Vec<_>>(),
                )
                .map_err(|e| e.to_string())?
            } else {
                std::str::from_utf8(name)
                    .map_err(|e| e.to_string())?
                    .to_owned()
            });
            map = &map[size + offset..];
        }
        let mut exports = Vec::new();
        let mut pos = graph
            .checked_add(graph_size)
            .ok_or("Invalid export offset")?;
        let commands = bytes(&data, bundles + 8, graph - bundles - 8)?;
        for command in commands.chunks_exact(8) {
            if word(command, 4)? != 1 {
                continue;
            }
            let index = word(command, 0)? as usize;
            if index >= (bundles - table) / 72 {
                return Err("Invalid export index".into());
            }
            let entry = table + index * 72;
            let size = usize::try_from(u64::from_le_bytes(
                bytes(&data, entry + 8, 8)?.try_into().unwrap(),
            ))
            .map_err(|_| "Invalid export size")?;
            let name = word(&data, entry + 16)? as usize;
            if name >= names.len() {
                return Err("Invalid export name".into());
            }
            bytes(&data, pos, size)?;
            exports.push((index, name, pos, size));
            pos += size;
        }
        if pos != data.len() {
            return Err("Unexpected export data size".into());
        }
        Ok(Self {
            data,
            names,
            exports,
        })
    }

    pub(crate) fn names(&self) -> &[String] {
        &self.names
    }

    pub(crate) fn payloads(&self) -> impl Iterator<Item = (&str, u64, &[u8])> {
        let table = word(&self.data, 44).expect("validated export table") as usize;
        self.exports.iter().map(move |&(index, name, at, size)| {
            let class = u64::from_le_bytes(
                self.data[table + index * 72 + 32..][..8]
                    .try_into()
                    .unwrap(),
            );
            (self.names[name].as_str(), class, &self.data[at..at + size])
        })
    }

    fn records(&self) -> Vec<(usize, &str, Props<'_>)> {
        self.exports
            .iter()
            .map(|&(index, name, at, size)| {
                (
                    index,
                    self.names[name].as_str(),
                    props(&self.data[at..at + size], &self.names),
                )
            })
            .collect()
    }
}

const KEYS: &[&str] = &[
    "PlaybackRange",
    "TickResolution",
    "Numerator",
    "Denominator",
    "Params",
    "SectionRange",
    "Animation",
    "StartFrameOffset",
    "EndFrameOffset",
    "FirstLoopStartFrameOffset",
    "PlayRate",
    "Parameters",
    "TimeScale",
    "RefOnDisconnected",
    "Value",
    "ObjectBindings",
    "Tracks",
    "Sections",
    "BoolCurve",
    "Times",
    "Values",
    "DefaultValue",
    "bHasDefaultValue",
];

fn props<'a>(data: &'a [u8], names: &[String]) -> Props<'a> {
    let keys: HashMap<_, _> = KEYS
        .iter()
        .filter_map(|&key| Some((names.iter().position(|name| name == key)? as u32, key)))
        .collect();
    let mut result = HashMap::new();
    // Search byte-wise because nested tagged properties need not be aligned.
    for (index, header) in data.windows(25).enumerate() {
        if header[4..8] != [0; 4] || header[12..16] != [0; 4] || header[20..24] != [0; 4] {
            continue;
        }
        let Some(&key) = keys.get(&word(header, 0).unwrap()) else {
            continue;
        };
        if result.contains_key(key) {
            continue;
        }
        let Some(kind) = names.get(word(header, 8).unwrap() as usize) else {
            continue;
        };
        let start = match kind.as_str() {
            "StructProperty" => 49,
            "ArrayProperty" => 33,
            "BoolProperty" => 26,
            "SoftObjectProperty" | "IntProperty" | "FloatProperty" | "ObjectProperty"
            | "NameProperty" | "StrProperty" => 25,
            _ => continue,
        };
        let length = int(header, 16).unwrap();
        if kind == "BoolProperty" && length == 0 {
            result.insert(key, &data[index + 24..index + 25]);
        } else if length > 0
            && let Ok(raw) = bytes(data, index + start, length as usize)
        {
            result.insert(key, raw);
        }
    }
    result
}

fn get<'a>(p: &Props<'a>, key: &str) -> Result<&'a [u8]> {
    p.get(key)
        .copied()
        .ok_or_else(|| format!("Missing Sequencer property {key}"))
}
fn range(raw: &[u8]) -> Result<Range> {
    if raw.len() != 10 || raw[0] != 1 || raw[5] != 0 {
        return Err("Unsupported Sequencer range".into());
    }
    let pair = (int(raw, 1)?, int(raw, 6)?);
    if pair.1 <= pair.0 {
        return Err("Unsupported Sequencer range".into());
    }
    Ok(pair)
}
fn integer(mut raw: Option<&&[u8]>, default: i32, names: &[String]) -> i32 {
    let mut data = raw.take().copied();
    while let Some(value) = data {
        if value.len() == 4 {
            return int(value, 0).unwrap();
        }
        data = props(value, names).get("Value").copied();
    }
    default
}
fn float(raw: Option<&&[u8]>) -> Result<f32> {
    match raw {
        None => Ok(1.0),
        Some(raw) if raw.len() == 4 => Ok(f32::from_bits(word(raw, 0)?)),
        _ => Err("Invalid Sequencer float".into()),
    }
}
type Records<'a> = [(usize, &'a str, Props<'a>)];
fn movie<'a, 'b>(records: &'b Records<'a>) -> Result<&'b Props<'a>> {
    records
        .iter()
        .find(|r| r.1 == "MovieScene")
        .map(|r| &r.2)
        .ok_or_else(|| "Missing MovieScene".into())
}
fn rate_and_range(package: &Package, records: &Records<'_>) -> Result<(f64, Range, bool)> {
    let movie = movie(records)?;
    if !movie.contains_key("TickResolution") {
        let (_, _, payload) = package
            .payloads()
            .find(|(name, ..)| *name == "MovieScene")
            .ok_or("Missing MovieScene")?;
        // These headers serialize PlaybackRange, TickResolution, DisplayRate,
        // and Signature after the variable-length track and binding arrays.
        if payload.starts_with(&[4, 2, 2, 6, 4, 3])
            || payload.starts_with(&[1, 4, 1, 2, 2, 6, 4, 3])
        {
            let tail = &payload[payload
                .len()
                .checked_sub(42)
                .ok_or("Truncated MovieScene")?..];
            let ticks = packed_frame_rate(bytes(tail, 10, 6)?)?;
            packed_frame_rate(bytes(tail, 16, 6)?)?;
            return Ok((ticks, range(bytes(tail, 0, 10)?)?, true));
        }
    }
    let names = &package.names;
    let rate = props(get(movie, "TickResolution")?, names);
    let ticks = f64::from(integer(Some(&get(&rate, "Numerator")?), 0, names))
        / f64::from(integer(rate.get("Denominator"), 1, names));
    if !ticks.is_finite() || ticks <= 0.0 {
        return Err("Invalid Sequencer tick rate".into());
    }
    Ok((ticks, range(get(movie, "PlaybackRange")?)?, false))
}

fn packed_frame_rate(data: &[u8]) -> Result<f64> {
    // FFrameRate stores Numerator and omits the default Denominator of 1.
    if !data.starts_with(&[0, 3]) {
        return Err("Unsupported unversioned Sequencer frame rate".into());
    }
    let numerator = int(data, 2)?;
    if numerator <= 0 {
        return Err("Invalid Sequencer tick rate".into());
    }
    Ok(f64::from(numerator))
}

fn check_packed_subsection(name: &str, payload: &[u8]) -> Result<()> {
    // These layouts omit the subsequence timing parameters. Cinematic shots
    // have an extra serialized display name before the sequence reference.
    let (payload, header_len) = if name == "MovieSceneCinematicShotSection" {
        let shot = payload
            .strip_prefix(&[0, 2, 5, 2, 4, 2])
            .ok_or("Unsupported unversioned Sequencer shot section")?;
        let header_len = if shot.starts_with(&[13, 3]) {
            2
        } else if shot.starts_with(&[5, 2, 7, 3]) {
            4
        } else {
            return Err("Unsupported unversioned Sequencer shot section".into());
        };
        let name_len = word(shot, header_len)? as usize;
        let body = bytes(shot, header_len + 4, name_len)?;
        if body.last() != Some(&0) {
            return Err("Invalid Sequencer shot name".into());
        }
        (&shot[header_len + 4 + name_len..], header_len)
    } else {
        let section = payload
            .strip_prefix(&[4, 2, 4, 2])
            .ok_or("Unsupported unversioned Sequencer subsequence section")?;
        let header_len = if section.starts_with(&[13, 3]) { 2 } else { 4 };
        if header_len == 4 && !section.starts_with(&[5, 2, 7, 3]) {
            return Err("Unsupported unversioned Sequencer subsequence section".into());
        }
        (&section[header_len..], header_len)
    };
    if payload.len() != if header_len == 2 { 34 } else { 35 } {
        return Err("Unsupported unversioned Sequencer subsequence section size".into());
    }
    Ok(())
}

fn packed_animation(payload: &[u8]) -> Result<(&[u8], Range)> {
    let fields = payload
        .strip_prefix(&[0, 2, 19, 2, 13, 3])
        .ok_or("Unsupported unversioned Sequencer animation section")?;
    let fields = if let Some(fields) = fields.strip_prefix(&[8, 3]) {
        fields
    } else if let Some(fields) = fields.strip_prefix(&[6, 2, 1, 3]) {
        // The facial slot name precedes the animation reference.
        fields
            .get(8..)
            .ok_or("Truncated facial animation parameters")?
    } else {
        return Err("Unsupported unversioned Sequencer animation parameters".into());
    };
    if fields.len() != 38 {
        return Err("Unsupported unversioned Sequencer animation section size".into());
    }
    Ok((bytes(fields, 0, 8)?, range(bytes(fields, 8, 10)?)?))
}
fn references(raw: &[u8]) -> Result<Vec<usize>> {
    let count = word(raw, 0)? as usize;
    if raw.len() != 4 + 4 * count {
        return Err("Unexpected object reference array".into());
    }
    Ok(raw[4..]
        .chunks_exact(4)
        .map(|p| i32::from_le_bytes(p.try_into().unwrap()))
        .filter(|&index| index > 0)
        .map(|index| index as usize - 1)
        .collect())
}
fn visibility(
    records: &Records<'_>,
    names: &[String],
    prefix: &str,
    scene: Range,
) -> Result<Option<Vec<Range>>> {
    let raw = get(movie(records)?, "ObjectBindings")?;
    let prefix = prefix.as_bytes();
    let mut matches = raw.windows(prefix.len() + 3).enumerate().filter(|(_, p)| {
        p.starts_with(prefix)
            && p[prefix.len()..prefix.len() + 2]
                .iter()
                .all(u8::is_ascii_digit)
            && p[p.len() - 1] == 0
    });
    let Some((at, hit)) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Ok(None);
    }
    let binding = &raw[at + hit.len()..];
    let Some(tracks_name) = names.iter().position(|n| n == "Tracks") else {
        return Ok(None);
    };
    if word(binding, 0)? as usize != tracks_name || word(binding, 4)? != 0 {
        return Ok(None);
    }
    let lookup: HashMap<_, _> = records.iter().map(|(i, n, p)| (*i, (*n, p))).collect();
    let tracks: Vec<_> = references(get(&props(binding, names), "Tracks")?)?
        .into_iter()
        .filter_map(|i| match lookup.get(&i) {
            Some(("EndCinemaVisibilityTrack", p)) => Some(*p),
            _ => None,
        })
        .collect();
    let [track] = tracks.as_slice() else {
        return Ok(None);
    };
    let sections = references(get(track, "Sections")?)?;
    let [index] = sections.as_slice() else {
        return Ok(None);
    };
    let Some(("MovieSceneBoolSection", section)) = lookup.get(index) else {
        return Ok(None);
    };
    if range(get(section, "SectionRange")?)? != scene {
        return Ok(None);
    }
    let curve = props(get(section, "BoolCurve")?, names);
    let times = get(&curve, "Times")?;
    let values = get(&curve, "Values")?;
    let count = word(times, 0)? as usize;
    if times.len() != 53 + count * 4
        || values.len() != 4 + count
        || word(values, 0)? as usize != count
        || values[4..].iter().any(|&v| v > 1)
    {
        return Ok(None);
    }
    let keys: Vec<_> = times[53..]
        .chunks_exact(4)
        .map(|p| i32::from_le_bytes(p.try_into().unwrap()))
        .collect();
    if keys.windows(2).any(|p| p[0] >= p[1]) {
        return Ok(None);
    }
    let mut visible = if count > 0 {
        values[4] != 0
    } else {
        if curve.get("bHasDefaultValue").copied() != Some(&[1]) {
            return Ok(None);
        }
        curve.get("DefaultValue").copied() == Some(&[1])
    };
    let (mut first, last) = scene;
    let mut ranges = Vec::new();
    for (tick, &value) in keys.into_iter().zip(&values[4..]) {
        let tick = tick.clamp(scene.0, last);
        let next = value != 0;
        if next == visible {
            continue;
        }
        if visible && tick > first {
            ranges.push((first, tick));
        }
        (first, visible) = (tick, next);
    }
    if visible && last > first {
        ranges.push((first, last));
    }
    Ok(Some(ranges))
}

fn significant(value: f32) -> String {
    // Python's .9g uses nine significant digits and switches to exponent form
    // below 1e-4 or at 1e9, after rounding.
    let scientific = format!("{value:.8e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific.to_lowercase();
    };
    let exp: i32 = exponent.parse().unwrap();
    let trim = |s: &str| {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s.to_owned()
        }
    };
    if !(-4..9).contains(&exp) {
        format!("{}e{exp:+03}", trim(mantissa))
    } else {
        trim(&format!(
            "{value:.precision$}",
            precision = (8 - exp) as usize
        ))
    }
}

pub fn read(root_path: &Path, child_path: &Path, character: &str) -> Result<String> {
    let root = Package::read(root_path)?;
    let child = Package::read(child_path)?;
    let root_records = root.records();
    let child_records = child.records();
    let (root_rate, root_range, root_packed) = rate_and_range(&root, &root_records)?;
    let (child_rate, child_range, child_packed) = rate_and_range(&child, &child_records)?;
    let seconds = |frame: i32, rate: f64| f64::from(frame) / rate;
    let spans = |(a, b), rate| (seconds(a, rate), seconds(b, rate));
    if spans(root_range, root_rate) != spans(child_range, child_rate) {
        return Err("This cutscene uses a different character subsequence range".into());
    }
    for ((_, name, properties), (_, _, payload)) in root_records.iter().zip(root.payloads()) {
        if !matches!(
            *name,
            "MovieSceneSubSection" | "MovieSceneCinematicShotSection"
        ) {
            continue;
        }
        if root_packed {
            check_packed_subsection(name, payload)?;
            continue;
        }
        let Some(raw) = properties.get("Parameters") else {
            continue;
        };
        let params = props(raw, &root.names);
        if float(params.get("TimeScale"))? != 1.0
            || [
                "StartFrameOffset",
                "EndFrameOffset",
                "FirstLoopStartFrameOffset",
            ]
            .iter()
            .any(|k| integer(params.get(k), 0, &root.names) != 0)
        {
            return Err("This cutscene uses a transformed subsequence timeline".into());
        }
    }
    let expected = root_path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("Invalid scene filename")?;
    let prefix = format!("{expected}_{character}_");
    let mut tracks = Vec::new();
    for ((_, name, properties), (_, _, payload)) in child_records.iter().zip(child.payloads()) {
        if *name != "MovieSceneSkeletalAnimationSection" {
            continue;
        }
        let params;
        let packed_range;
        let reference = if child_packed {
            let (reference, section) = packed_animation(payload)?;
            packed_range = Some(section);
            params = HashMap::new();
            reference
        } else {
            packed_range = None;
            let Some(raw) = properties.get("Params") else {
                continue;
            };
            params = props(raw, &child.names);
            let Some(reference) = params
                .get("RefOnDisconnected")
                .or_else(|| params.get("Animation"))
            else {
                continue;
            };
            reference
        };
        if reference.len() < 8 || word(reference, 4)? != 0 {
            continue;
        }
        let Some(clip) = child.names.get(word(reference, 0)? as usize) else {
            continue;
        };
        if !clip.strip_prefix(&prefix).is_some_and(|tail| {
            !tail.is_empty() && tail.chars().all(|c| c.is_alphanumeric() || c == '_')
        }) {
            continue;
        }
        let (begin, end) = match packed_range {
            Some(section) => section,
            None => range(get(properties, "SectionRange")?)?,
        };
        let rate = float(params.get("PlayRate"))?;
        let offset = i64::from(integer(params.get("StartFrameOffset"), 0, &child.names))
            + i64::from(integer(
                params.get("FirstLoopStartFrameOffset"),
                0,
                &child.names,
            ));
        let trim = integer(params.get("EndFrameOffset"), 0, &child.names);
        tracks.push((begin, end, clip, offset, rate, trim));
    }
    tracks.sort_by(|a, b| {
        (a.0, a.1, a.2, a.3)
            .cmp(&(b.0, b.1, b.2, b.3))
            .then_with(|| a.4.total_cmp(&b.4))
            .then_with(|| a.5.cmp(&b.5))
    });
    if tracks.is_empty() {
        return Err("No character tracks found".into());
    }
    let mut previous_end = None;
    for &(begin, end, clip, ..) in &tracks {
        if clip.ends_with("_FA") {
            continue;
        }
        if previous_end.is_some_and(|stop| stop > begin) {
            return Err("This character has overlapping shot sections".into());
        }
        previous_end = Some(end);
    }
    let (begin, end) = spans(root_range, root_rate);
    let mut output = format!("scene\t{expected}\t{begin:.9}\t{end:.9}\n");
    for (begin, end, clip, offset, rate, trim) in tracks {
        let (begin, end) = spans((begin, end), child_rate);
        writeln!(
            output,
            "track\t{clip}\t{begin:.9}\t{end:.9}\t{:.9}\t{}\t{:.9}",
            offset as f64 / child_rate,
            significant(rate),
            seconds(trim, child_rate)
        )
        .unwrap();
    }
    if let Ok(Some(visible)) = visibility(&child_records, &child.names, &prefix, child_range) {
        if visible.is_empty() {
            return Err("The character is hidden throughout this cutscene".into());
        }
        for ticks in visible {
            let (begin, end) = spans(ticks, child_rate);
            writeln!(output, "visible\t{begin:.9}\t{end:.9}").unwrap();
        }
    }
    Ok(output)
}
