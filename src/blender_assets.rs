use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    time::Duration,
};

const RELEASE: &str =
    "https://github.com/SkylerWallace/rePoser/releases/download/blender-assets-v1";
const VERSION: &str = "v1";
const EXPORTER: Asset = Asset {
    name: "reposer-cue4parse-win-x64.zip",
    length: 42_095_293,
    sha256: "10dc48501de8dc07193c7af274ffc680768767281d8e70473bafa769108387a2",
};
const TIFA_STUDIO: Asset = Asset {
    name: "tifa-studio-eyes-lips-lashes.blend",
    length: 12_235_059,
    sha256: "512f4af7c640459367e47c644c5f2300c0d1a4eea9117fab327ce14a7140e4ec",
};

struct Asset {
    name: &'static str,
    length: u64,
    sha256: &'static str,
}

impl Asset {
    fn verified(&self, file: &mut fs::File) -> io::Result<bool> {
        if file.metadata()?.len() != self.length {
            return Ok(false);
        }
        file.rewind()?;
        let mut digest = Sha256::new();
        io::copy(file, &mut digest)?;
        Ok(format!("{:x}", digest.finalize()) == self.sha256)
    }

    fn cached(&self, cache: &Path, release: &str) -> io::Result<PathBuf> {
        fs::create_dir_all(cache)?;
        let path = cache.join(self.name);
        if let Ok(mut file) = fs::File::open(&path)
            && self.verified(&mut file)?
        {
            return Ok(path);
        }

        let url = format!("{release}/{}", self.name);
        let response = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(90))
            .build()
            .get(&url)
            .call()
            .map_err(|error| {
                io::Error::other(format!(
                    "Could not download {} from GitHub. {error}",
                    self.name
                ))
            })?;
        let mut stage = tempfile::NamedTempFile::new_in(cache)?;
        io::copy(
            &mut response.into_reader().take(self.length + 1),
            &mut stage,
        )?;
        if !self.verified(stage.as_file_mut())? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "The downloaded {} did not match its expected SHA-256.",
                    self.name
                ),
            ));
        }
        stage.persist(&path)?;
        Ok(path)
    }
}

pub(super) fn exporter(resources: &Path) -> io::Result<PathBuf> {
    let cache = resources.join("cue4parse").join(VERSION);
    let install = cache.join("exporter");
    let executable = install.join("reposer-export.exe");
    if executable.is_file() {
        return Ok(executable);
    }

    let archive = fs::File::open(EXPORTER.cached(&cache, RELEASE)?)?;
    let stage = tempfile::tempdir_in(&cache)?;
    let unpacked = stage.path().join("exporter");
    zip::ZipArchive::new(archive)?.extract(&unpacked)?;
    if !unpacked.join("reposer-export.exe").is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The CUE4Parse download does not contain the exporter.",
        ));
    }

    // The final directory appears only after extraction succeeds. Another
    // render may have finished installing the same verified version first.
    if let Err(error) = fs::rename(unpacked, install)
        && !executable.is_file()
    {
        return Err(error);
    }
    Ok(executable)
}

pub(super) fn tifa_studio(resources: &Path) -> io::Result<PathBuf> {
    TIFA_STUDIO.cached(&resources.join("blender").join(VERSION), RELEASE)
}
