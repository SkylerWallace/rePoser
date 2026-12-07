use std::{fs, path::Path, sync::Arc};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn configure_decoder() -> Result<()> {
    oodle_loader::set_cache_dir(crate::setup::app_data_dir()?.join("resources"));
    Ok(())
}

pub fn list_models(archive: &Path) -> Result<String> {
    configure_decoder()?;
    let toc = retoc::iostore::open(archive, Arc::default())?;
    let mut paths: Vec<_> = toc
        .chunks()
        .filter_map(|chunk| {
            let path = chunk.path()?;
            let (_, relative) = path.split_once("/Content/")?;
            (relative.contains("/Model/") && relative.ends_with(".uasset"))
                .then(|| format!("/{relative}"))
        })
        .collect();
    paths.sort_unstable();
    paths.dedup();
    Ok(paths.join("\n"))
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
