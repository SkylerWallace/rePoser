use std::{fs, path::Path, sync::Arc};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn configure_decoder() -> Result<()> {
    oodle_loader::set_cache_dir(crate::setup::app_data_dir()?.join("resources"));
    Ok(())
}

pub fn list_models(archive: &Path) -> Result<String> {
    Ok(inspect_outfits(archive, false)?.0.join("\n"))
}

pub fn outfit_packages(archive: &Path) -> Result<(Vec<String>, Vec<crate::scene_timing::Package>)> {
    inspect_outfits(archive, true)
}

fn inspect_outfits(
    archive: &Path,
    read_metadata: bool,
) -> Result<(Vec<String>, Vec<crate::scene_timing::Package>)> {
    configure_decoder()?;
    let toc = retoc::iostore::open(archive, Arc::default())?;
    let mut paths = Vec::new();
    let mut metadata = Vec::new();
    for chunk in toc.chunks() {
        if let Some(path) = chunk.path()
            && let Some((_, relative)) = path.split_once("/Content/")
            && relative.contains("/Model/")
            && relative.ends_with(".uasset")
        {
            paths.push(format!("/{relative}"));
        }
        // Some cooked packs omit metadata from the directory index.
        if read_metadata
            && chunk.id().get_chunk_type() == retoc::EIoChunkType::ExportBundleData
            && chunk.size() <= 2 * 1024 * 1024
            && let Ok(bytes) = chunk.read()
            && [
                b"Character Data".as_slice(),
                b"ModConfiguration",
                b"SlotToggles",
                b"ColorMaterials",
            ]
            .into_iter()
            .any(|name| bytes.windows(name.len()).any(|window| window == name))
            && let Ok(package) = crate::scene_timing::Package::parse(bytes)
        {
            metadata.push(package);
        }
    }
    paths.sort_unstable();
    paths.dedup();
    Ok((paths, metadata))
}

pub fn extract_scene(archive: &Path, scene: &str, output: &Path) -> Result<String> {
    if !scene.starts_with("EV_")
        || !scene
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("Invalid cutscene identifier".into());
    }
    configure_decoder()?;
    let toc = retoc::iostore::open(archive, Arc::default())?;
    let names = [
        format!("{scene}.uasset"),
        format!("{scene}_Character.uasset"),
    ];
    let suffixes = names.each_ref().map(|name| format!("/{scene}/{name}"));
    let mut packages = [None, None];
    for chunk in toc.chunks() {
        let Some(path) = chunk.path() else { continue };
        if let Some(index) = suffixes.iter().position(|suffix| path.ends_with(suffix)) {
            if packages[index].replace(chunk).is_some() {
                return Err(format!("Multiple packages found for {}", names[index]).into());
            }
        }
    }
    let [Some(root), Some(character)] = packages else {
        return Err(format!("Could not find both sequence packages for {scene}").into());
    };
    let data = [root.read()?, character.read()?];
    fs::create_dir_all(output)?;
    for (name, bytes) in names.iter().zip(data) {
        // Publish only complete package data into the cache.
        let target = output.join(name);
        let staged = target.with_extension(format!("{}.tmp", std::process::id()));
        let result = fs::write(&staged, bytes).and_then(|()| fs::rename(&staged, target));
        if let Err(error) = result {
            let _ = fs::remove_file(staged);
            return Err(error.into());
        }
    }
    Ok(String::new())
}
