use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    fs,
    io::{self, BufRead},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PIXELS: usize = 1024 * 1024 * 4;
const BLOCK_SIZE: usize = 65536;

struct Pack {
    name: &'static str,
    toc: &'static [u8],
    pak: &'static [u8],
    descriptor: &'static [u8],
    header: &'static [u8],
    slots: &'static [(&'static str, &'static [u8])],
}

macro_rules! pack {
    ($name:literal, $(($object:literal, $file:literal)),+) => {
        Pack {
            name: $name,
            toc: include_bytes!(concat!("../data/portrait-template/", $name, "/", $name, "End-WindowsNoEditor.utoc")),
            pak: include_bytes!(concat!("../data/portrait-template/", $name, "/", $name, "End-WindowsNoEditor.pak")),
            descriptor: include_bytes!(concat!("../data/portrait-template/", $name, "/", $name, ".uplugin")),
            header: include_bytes!(concat!("../data/portrait-template/", $name, "/0.bin")),
            slots: &[$(($object, include_bytes!(concat!("../data/portrait-template/", $name, "/", $file)))),+],
        }
    };
}

const PACKS: &[Pack] = &[
    pack!(
        "RetroFITSPortraits_35f4934f9ce6",
        ("T_FITS_ACTifa", "1.bin"),
        ("T_FITS_ACTifa_shop", "2.bin")
    ),
    pack!(
        "RetroFITSPortraits_d35eeb97b2e2",
        ("T_FITS_RetroFITS", "1.bin"),
        ("T_FITS_RetroFITS_747_shop", "2.bin")
    ),
    pack!("RetroFITSPortraits_351909bc98ef", ("Portrait_001", "1.bin")),
];

fn le32(bytes: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
}

fn write_pack(pack: &Pack, jobs: &[Value], target: &Path) -> Result<()> {
    let mut chunks = vec![pack.header.to_vec()];
    for (i, (_, metadata)) in pack.slots.iter().enumerate() {
        let split = metadata.len() - 24;
        let mut texture = Vec::with_capacity(metadata.len() + PIXELS);
        texture.extend_from_slice(&metadata[..split]);
        if let Some(job) = jobs.get(i) {
            let png = job["portrait"]
                .as_str()
                .ok_or("Missing exported portrait")?;
            let image = image::ImageReader::open(png)?.decode()?.into_rgba8();
            if image.dimensions() != (1024, 1024) {
                return Err("Template portraits must be 1024 × 1024".into());
            }
            let mut pixels = image.into_raw();
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            texture.extend_from_slice(&pixels);
        } else {
            texture.resize(split + PIXELS, 0);
        }
        texture.extend_from_slice(&metadata[split..]);
        chunks.push(texture);
    }

    let spans = 144 + 12 * chunks.len();
    let blocks_start = spans + 10 * chunks.len();
    let old_end = blocks_start + 12 * le32(pack.toc, 28) + le32(pack.toc, 36) * le32(pack.toc, 40);
    let mut toc = pack.toc[..blocks_start].to_vec();
    toc[80] &= !1;
    toc[36..40].fill(0);
    let mut data = Vec::new();
    let mut block_count = 0_u32;
    for (i, chunk) in chunks.iter().enumerate() {
        let span = spans + 10 * i;
        let virtual_offset = (u64::from(block_count) * BLOCK_SIZE as u64).to_be_bytes();
        toc[span..span + 5].copy_from_slice(&virtual_offset[3..]);
        let length = (chunk.len() as u64).to_be_bytes();
        toc[span + 5..span + 10].copy_from_slice(&length[3..]);
        for block in chunk.chunks(BLOCK_SIZE) {
            let offset = (data.len() as u64).to_le_bytes();
            let size = (block.len() as u32).to_le_bytes();
            toc.extend_from_slice(&offset[..5]);
            toc.extend_from_slice(&size[..3]);
            toc.extend_from_slice(&size[..3]);
            toc.push(0);
            data.extend_from_slice(block);
            data.resize(data.len().next_multiple_of(16), 0);
            block_count += 1;
        }
    }
    toc[28..32].copy_from_slice(&block_count.to_le_bytes());
    toc.extend_from_slice(&pack.toc[old_end..]);
    let meta = toc.len() - 33 * chunks.len();
    for (i, chunk) in chunks.iter().enumerate() {
        let at = meta + 33 * i;
        toc[at..at + 20].copy_from_slice(&Sha1::digest(chunk));
        toc[at + 32] &= !1;
    }

    fs::create_dir(target)?;
    let paks = target.join("Content/Paks/WindowsNoEditor");
    fs::create_dir_all(&paks)?;
    let stem = paks.join(format!("{}End-WindowsNoEditor", pack.name));
    fs::write(
        target.join(format!("{}.uplugin", pack.name)),
        pack.descriptor,
    )?;
    fs::write(stem.with_extension("pak"), pack.pak)?;
    fs::write(stem.with_extension("ucas"), data)?;
    fs::write(stem.with_extension("utoc"), toc)?;
    Ok(())
}

fn publish_profile(profiles: &Path, job: &Value, portrait: &str) -> Result<()> {
    let profile = job["profile"].as_str().ok_or("Missing outfit profile")?;
    if profile.is_empty()
        || profile.ends_with([' ', '.'])
        || profile
            .chars()
            .any(|c| !(c.is_alphanumeric() || " _-.()".contains(c)))
    {
        return Err("Invalid outfit profile name".into());
    }
    let path = profiles.join(format!("{profile}.json"));
    let mut data = if path.is_file() {
        let bytes = fs::read(&path)?;
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))?
    } else {
        json!({"schemaVersion": 1, "outfits": []})
    };
    let outfits = data["outfits"]
        .as_array_mut()
        .ok_or("Invalid outfit profile")?;
    let mut matches = outfits.iter_mut().filter(|entry| {
        let identity = &entry["match"];
        identity["name"] == job["name"]
            && identity["character"] == job["character"]
            && (identity["asset"].is_null() || identity["asset"] == job["asset"])
    });
    if let Some(entry) = matches.next() {
        if matches.next().is_some() {
            return Err("Ambiguous outfit profile entry".into());
        }
        entry["portrait"] = json!(portrait);
    } else {
        outfits.push(json!({
            "match": {"character": job["character"], "name": job["name"], "asset": job["asset"]},
            "portrait": portrait,
        }));
    }
    let bytes = serde_json::to_vec_pretty(&data)?;
    if bytes.len() > 256 * 1024 {
        return Err("Outfit profile exceeds the runtime size limit".into());
    }
    let temp = tempfile::NamedTempFile::new_in(profiles)?;
    fs::write(temp.path(), bytes)?;
    let from = crate::desktop::wide(temp.path().as_os_str());
    let to = crate::desktop::wide(path.as_os_str());
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn run(args: &[PathBuf]) -> Result<()> {
    let [game] = args else {
        return Err("Expected the Rebirth game directory".into());
    };
    let mods = game.join("End/Mods");
    let cache = mods.join(".retrocache/portraits");
    let profiles = mods.join(".retroprofiles");
    fs::create_dir_all(&cache)?;
    fs::create_dir_all(&profiles)?;
    let mut input = io::stdin().lock().lines();
    for pack in PACKS {
        let destination = cache.join(pack.name);
        if destination.exists() {
            continue;
        }
        let jobs: Vec<Value> = input
            .by_ref()
            .take(pack.slots.len())
            .map(|line| -> Result<Value> { Ok(serde_json::from_str(&line?)?) })
            .collect::<Result<_>>()?;
        if jobs.is_empty() {
            return Ok(());
        }
        write_pack(pack, &jobs, &destination)?;
        for (job, (name, _)) in jobs.iter().zip(pack.slots) {
            let path = format!("/{}/Portraits/{name}.{name}", pack.name);
            publish_profile(&profiles, job, &path)?;
            println!("Installed {}: {path}", job["asset"]);
        }
        fs::write(destination.join("ready"), [])?;
    }
    if input.next().is_some() {
        return Err("The built-in portrait templates have no remaining slots".into());
    }
    Ok(())
}
