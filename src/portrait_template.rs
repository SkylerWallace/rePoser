use sha1::{Digest, Sha1};
use std::{fs, path::PathBuf, time::Instant};

const SLOT: u32 = 1024;
const PIXEL_OFFSET: usize = 993;
const PIXEL_BYTES: usize = SLOT as usize * SLOT as usize * 4;
const HEADER_SIZE: usize = 144;
const CHUNKS: usize = 2;
const SPANS: usize = HEADER_SIZE + CHUNKS * 12;
const BLOCKS: usize = SPANS + CHUNKS * 10;
const BLOCK_SIZE: usize = 65536;
const COMPRESSED_FLAG: u8 = 1;
const PACK: &str = "RetroFITSCapture_dec237524fba";
const BASENAME: &str = "RetroFITSCapture_dec237524fbaEnd-WindowsNoEditor";
const TOC: &[u8] = include_bytes!(
    "../data/portrait-template/RetroFITSCapture_dec237524fbaEnd-WindowsNoEditor.utoc"
);
const PAK: &[u8] = include_bytes!(
    "../data/portrait-template/RetroFITSCapture_dec237524fbaEnd-WindowsNoEditor.pak"
);
const DESCRIPTOR: &[u8] =
    include_bytes!("../data/portrait-template/RetroFITSCapture_dec237524fba.uplugin");
const CONTAINER_HEADER: &[u8] = include_bytes!("../data/portrait-template/header.bin");
const TEXTURE_METADATA: &[u8] = include_bytes!("../data/portrait-template/texture-metadata.bin");

fn u32_at(bytes: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
}

pub fn run(args: &[PathBuf]) -> Result<(), Box<dyn std::error::Error>> {
    let [png, output] = args else {
        return Err("Usage: rePoser --portrait-template-test PNG OUTPUT".into());
    };
    let started = Instant::now();
    let (toc, header, metadata) = (TOC, CONTAINER_HEADER, TEXTURE_METADATA);
    if toc.len() != 1213
        || &toc[..16] != b"-==--==--==--==-"
        || toc[16] != 2
        || toc[80] != 9
        || u32_at(&toc, 20) != HEADER_SIZE
        || u32_at(&toc, 24) != CHUNKS
        || u32_at(&toc, 32) != 12
        || u32_at(&toc, 44) != BLOCK_SIZE
        || toc[155] != 10
        || toc[167] != 2
        || header.len() != BLOCK_SIZE
        || metadata.len() != 1017
        || &metadata[306..317] != b"PF_B8G8R8A8"
    {
        return Err("Unrecognized one-slot Rebirth portrait template.".into());
    }
    let image = image::ImageReader::open(png)?
        .with_guessed_format()?
        .decode()?;
    if image.width() != SLOT || image.height() != SLOT {
        return Err("The portrait slot requires a 1024 × 1024 image.".into());
    }
    let mut pixels = image.into_rgba8().into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let mut texture = Vec::with_capacity(metadata.len() + PIXEL_BYTES);
    texture.extend_from_slice(&metadata[..PIXEL_OFFSET]);
    texture.extend_from_slice(&pixels);
    texture.extend_from_slice(&metadata[PIXEL_OFFSET..]);

    let old_blocks = u32_at(toc, 28);
    let old_methods = u32_at(toc, 36) * u32_at(toc, 40);
    let mut index = toc[..BLOCKS].to_vec();
    index[36..40].fill(0);
    index[80] &= !COMPRESSED_FLAG;
    let mut data = Vec::with_capacity(header.len() + texture.len());
    for chunk in [header, texture.as_slice()] {
        for block in chunk.chunks(BLOCK_SIZE) {
            let offset = (data.len() as u64).to_le_bytes();
            let length = (block.len() as u32).to_le_bytes();
            index.extend_from_slice(&offset[..5]);
            index.extend_from_slice(&length[..3]);
            index.extend_from_slice(&length[..3]);
            index.push(0);
            data.extend_from_slice(block);
        }
    }
    // IoStore reads the last physical block with the same alignment as the
    // interior blocks, even when the logical texture ends partway through it.
    data.resize(data.len().next_multiple_of(16), 0);
    let block_count = ((index.len() - BLOCKS) / 12) as u32;
    index[28..32].copy_from_slice(&block_count.to_le_bytes());
    let old_end = BLOCKS + old_blocks * 12 + old_methods;
    if old_end > toc.len() - CHUNKS * 33 {
        return Err("Invalid portrait template block table.".into());
    }
    index.extend_from_slice(&toc[old_end..]);
    let hash_start = index.len() - 33;
    index[hash_start..hash_start + 20].copy_from_slice(&Sha1::digest(&texture));
    let meta_end = index.len();
    for meta in index[meta_end - CHUNKS * 33..].chunks_exact_mut(33) {
        meta[32] &= !COMPRESSED_FLAG;
    }

    fs::create_dir(output)?;
    let paks = output.join("Content/Paks/WindowsNoEditor");
    fs::create_dir_all(&paks)?;
    fs::write(output.join(format!("{PACK}.uplugin")), DESCRIPTOR)?;
    fs::write(paks.join(format!("{BASENAME}.pak")), PAK)?;
    fs::write(paks.join(format!("{BASENAME}.ucas")), data)?;
    fs::write(paks.join(format!("{BASENAME}.utoc")), index)?;
    let report = serde_json::json!({
        "asset": format!("/{PACK}/Portraits/Portrait_001.Portrait_001"),
        "seconds": started.elapsed().as_secs_f64(),
        "format": "PF_B8G8R8A8",
        "pixelBytes": PIXEL_BYTES,
    });
    fs::write(
        output.join("template-bake.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    fs::write(output.join("template-test"), [])?;
    Ok(())
}
