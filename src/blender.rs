use std::{
    env, fs,
    io::{self, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
};

pub fn detect() -> Option<PathBuf> {
    const APP_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\blender.exe";
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Some(path) = RegKey::predef(hive)
            .open_subkey(APP_PATH)
            .and_then(|key| key.get_value::<String, _>(""))
            .ok()
            .map(|path| PathBuf::from(path.trim_matches('"')))
            .filter(|path| path.is_absolute() && path.is_file())
        {
            return Some(path);
        }
    }
    if let Some(path) = env::var_os("PATH")
        .iter()
        .flat_map(env::split_paths)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("blender.exe"))
        .find(|path| path.is_file())
    {
        return Some(path);
    }
    ["ProgramW6432", "ProgramFiles"]
        .into_iter()
        .filter_map(env::var_os)
        .filter_map(|dir| fs::read_dir(PathBuf::from(dir).join("Blender Foundation")).ok())
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let version: Vec<u32> = name
                .to_str()?
                .strip_prefix("Blender ")?
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let path = entry.path().join("blender.exe");
            path.is_file().then_some((version, path))
        })
        .max()
        .map(|(_, path)| path)
}

#[derive(Debug, Clone)]
pub struct PortraitResult {
    pub path: PathBuf,
    pub studio_warning: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub enum Output {
    Screenshot,
    Scene,
}

pub struct Portrait {
    pub exe: PathBuf,
    pub mapping: PathBuf,
    pub game: PathBuf,
    pub folder: PathBuf,
    pub character: &'static str,
    pub output: Output,
}

impl Portrait {
    pub fn needs_mapping(&self) -> bool {
        let mut magic = [0; 2];
        fs::File::open(&self.mapping)
            .and_then(|mut file| file.read_exact(&mut magic))
            .is_err()
            || magic != [0xc4, 0x30]
    }

    pub fn render(
        self,
        mesh: &str,
        attachments: &[String],
        snapshot: &str,
        view: &str,
    ) -> Result<PortraitResult, String> {
        self.render_portrait(mesh, attachments, snapshot, view)
            .map_err(|error| format!("Blender portrait failed. {error}"))
    }

    fn render_portrait(
        &self,
        mesh: &str,
        attachments: &[String],
        snapshot: &str,
        view: &str,
    ) -> io::Result<PortraitResult> {
        let folder = &self.folder;
        if !folder.is_absolute() {
            return Err(io::Error::other(
                "Enter a full path for the screenshot output folder.",
            ));
        }
        const SCRIPTS: [(&str, &[u8]); 6] = [
            (
                "cue4parse_prepare.py",
                include_bytes!("../data/blender/cue4parse_prepare.py"),
            ),
            (
                "portrait_render.py",
                include_bytes!("../data/blender/portrait_render.py"),
            ),
            (
                "portrait_studio.py",
                include_bytes!("../data/blender/portrait_studio.py"),
            ),
            (
                "portrait_beachwear.py",
                include_bytes!("../data/blender/portrait_beachwear.py"),
            ),
            (
                "portrait_uuu.py",
                include_bytes!("../data/blender/portrait_uuu.py"),
            ),
            (
                "tifa_face_studio.py",
                include_bytes!("../data/blender/tifa_face_studio.py"),
            ),
        ];

        fs::create_dir_all(folder)?;
        let work = tempfile::tempdir()?;
        for (name, script) in SCRIPTS {
            fs::write(work.path().join(name), script)?;
        }
        if self.needs_mapping() {
            return Err(io::Error::other(
                "The rePoser bridge did not generate a valid Rebirth mapping file.",
            ));
        }
        let resources = crate::setup::app_data_dir()?.join("resources");
        let exporter = crate::blender_assets::exporter(&resources)?;
        oodle_loader::set_cache_dir(resources.clone());
        let oodle = oodle_loader::library_path().map_err(|error| {
            io::Error::other(format!("Could not prepare the archive decoder. {error}"))
        })?;
        let exports = work.path().join("exports");
        let assets: Vec<_> = std::iter::once(mesh)
            .chain(
                attachments
                    .iter()
                    .map(String::as_str)
                    .filter(|path| !path.eq_ignore_ascii_case(mesh)),
            )
            .collect();
        if !assets.iter().all(|path| crate::valid_object(path)) {
            return Err(io::Error::other(
                "Rebirth reported an invalid preview mesh or attachment.",
            ));
        }
        run(
            Command::new(exporter)
                .arg(self.game.join("End"))
                .arg(&self.mapping)
                .arg(oodle)
                .arg(&exports)
                .args(&assets),
            "CUE4Parse export",
        )?;
        let blend = work.path().join("preview.blend");
        let pose_file = work.path().join("preview.tsv");
        let view_file = work.path().join("view.tsv");
        fs::write(&pose_file, snapshot)?;
        fs::write(&view_file, view)?;
        let body = exports.join("0");
        let mut prepare = self.blender(&work.path().join("cue4parse_prepare.py"));
        prepare
            .arg("--mesh")
            .arg(&body)
            .arg("--output")
            .arg(&blend)
            .arg("--pose")
            .arg(pose_file);
        for index in 1..assets.len() {
            prepare
                .arg("--attachment")
                .arg(exports.join(index.to_string()));
        }
        run(&mut prepare, "Blender mesh preparation")?;
        let mut render = self.blender(&work.path().join("portrait_render.py"));
        render
            .arg("--model")
            .arg(blend)
            .args(["--character", self.character])
            .arg("--preview-view")
            .arg(view_file)
            .arg("--texture-dir")
            .arg(body)
            .arg("--output")
            .arg(work.path())
            .args(["--name", "portrait", "--no-face-camera"]);
        let (extension, step) = match self.output {
            Output::Screenshot => ("png", "Blender render"),
            Output::Scene => {
                render.arg("--blend-only");
                ("blend", "Blender scene export")
            }
        };
        let mut studio_warning = None;
        if self.character == "tifa" {
            match crate::blender_assets::tifa_studio(&resources) {
                Ok(studio) => {
                    render.arg("--tifa-face-studio").arg(studio);
                }
                Err(error) => {
                    studio_warning = Some(format!("Used base face materials. {error}"));
                }
            }
        }
        run(&mut render, step)?;

        let mut output = fs::File::open(work.path().join("portrait").with_extension(extension))?;
        let mut staged = tempfile::NamedTempFile::new_in(folder)?;
        io::copy(&mut output, &mut staged)?;
        let filename = format!(
            "Blender-{}.{extension}",
            chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
        );
        let path = folder.join(filename);
        staged.persist_noclobber(&path)?;
        Ok(PortraitResult {
            path,
            studio_warning,
        })
    }

    fn blender(&self, script: &Path) -> Command {
        let mut command = Command::new(&self.exe);
        command
            .args([
                "--background",
                "--factory-startup",
                "--disable-autoexec",
                "--python-exit-code",
                "1",
                "--python",
            ])
            .arg(script)
            .arg("--");
        command
    }
}

fn run(command: &mut Command, step: &str) -> io::Result<()> {
    let output = command.creation_flags(CREATE_NO_WINDOW).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = stderr
            .lines()
            .rev()
            .chain(stdout.lines().rev())
            .find(|line| {
                !line.trim().is_empty()
                    && !line.starts_with("Blender ")
                    && !line.starts_with("Error: script failed, file:")
            })
            .unwrap_or("No error details were reported.");
        return Err(io::Error::other(format!(
            "{step} returned {}. {detail}",
            output.status
        )));
    }
    Ok(())
}
