use std::{
    fs, io,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

pub const MAX_LIGHTS: usize = 16;
pub const FIELDS: [(&str, RangeInclusive<i32>, i32); 8] = [
    ("Y offset", -1000..=1000, 175),
    ("X offset", -1000..=1000, -70),
    ("Z offset", -1000..=1000, 100),
    ("Pitch (Y-axis)", -180..=180, -20),
    ("Yaw (Z-axis)", -180..=180, 20),
    ("Roll (X-axis)", -180..=180, 0),
    ("Intensity", 0..=100_000, 20_000),
    ("Temperature (K)", 1000..=15000, 6500),
];

type Values = [i32; FIELDS.len()];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightPreset {
    name: &'static str,
    pub values: Values,
}

impl std::fmt::Display for LightPreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

// Camera-relative offsets in bridge field order. Height is relative to the
// framing anchor, which is approximately 35 cm below the head bone.
pub const LIGHT_PRESETS: [LightPreset; 10] = [
    LightPreset {
        name: "Loop key",
        values: [175, -100, 125, -25, -30, 0, 20_000, 5600],
    },
    LightPreset {
        name: "Rembrandt key",
        values: [140, -165, 205, -39, -50, 0, 24_000, 5600],
    },
    LightPreset {
        name: "Butterfly key",
        values: [160, 0, 185, -44, 0, 0, 22_000, 5600],
    },
    LightPreset {
        name: "Split key",
        values: [0, -190, 55, -8, -90, 0, 18_000, 5600],
    },
    LightPreset {
        name: "On-axis fill",
        values: [200, 0, 35, 0, 0, 0, 5_000, 5600],
    },
    LightPreset {
        name: "Off-axis fill",
        values: [175, 115, 65, -8, 33, 0, 5_000, 5600],
    },
    LightPreset {
        name: "Clamshell fill",
        values: [160, 0, -35, 24, 0, 0, 3_500, 5600],
    },
    LightPreset {
        name: "Hair light",
        values: [-115, 0, 205, -55, 180, 0, 11_000, 5600],
    },
    LightPreset {
        name: "Camera-left rim",
        values: [-115, 125, 110, -20, 133, 0, 12_000, 5600],
    },
    LightPreset {
        name: "Camera-right rim",
        values: [-115, -125, 110, -20, -133, 0, 12_000, 5600],
    },
];

pub struct Light {
    pub values: Values,
    pub text: [String; FIELDS.len()],
}

impl From<Values> for Light {
    fn from(values: Values) -> Self {
        Self {
            values,
            text: values.map(|value| value.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preset {
    BuiltIn(usize),
    Manual,
    File(String),
}

impl std::fmt::Display for Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BuiltIn(index) => f.write_str(crate::workflow::LIGHTING[*index]),
            Self::Manual => f.write_str("Manual lights"),
            Self::File(filename) => write!(
                f,
                "{} (custom)",
                filename.trim_end_matches(".lighting.json")
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Edit {
    Select(Preset),
    Add,
    ApplyLightPreset(usize, LightPreset),
    Remove(usize),
    Tab(usize),
    Value(usize, usize, i32),
    Text(usize, usize, String),
    Directory(String),
    Navigate(crate::workflow::SavedNavigation),
    Name(String),
    Save,
}

#[derive(Default)]
pub struct Editor {
    pub lights: Vec<Light>,
    pub tab: usize,
    pub preset: Option<Preset>,
    pub directory: PathBuf,
    pub directory_text: PathBuf,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
    pub subfolders: Vec<String>,
    pub files: Vec<String>,
    pub name: String,
}

impl Editor {
    pub fn options(&self) -> Vec<Preset> {
        (0..crate::workflow::LIGHTING.len())
            .map(Preset::BuiltIn)
            .chain([Preset::Manual])
            .chain(self.files.iter().cloned().map(Preset::File))
            .collect()
    }

    pub fn reload(&mut self) -> io::Result<()> {
        self.subfolders.clear();
        let entries = match fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.files.clear();
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        self.files.clear();
        for entry in entries.filter_map(Result::ok) {
            if let Ok(name) = entry.file_name().into_string() {
                let path = entry.path();
                if path.is_dir() {
                    self.subfolders.push(name);
                } else if name.ends_with(".lighting.json") && load(&path).is_ok() {
                    self.files.push(name);
                }
            }
        }
        self.subfolders
            .sort_by_cached_key(|name| name.to_lowercase());
        self.files.sort_by_cached_key(|name| name.to_lowercase());
        Ok(())
    }

    pub fn load(&mut self, filename: &str) -> io::Result<()> {
        let lights = load(&self.directory.join(filename))?;
        self.lights = lights.into_iter().map(Light::from).collect();
        self.tab = 0;
        Ok(())
    }

    pub fn save(&self) -> io::Result<String> {
        use std::io::Write;

        let name = self.name.trim();
        if name.is_empty()
            || name.starts_with('.')
            || name.ends_with('.')
            || name
                .chars()
                .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        {
            return Err(io::Error::other("Enter a valid preset name."));
        }
        let filename = format!("{name}.lighting.json");
        let values: Vec<_> = self.lights.iter().map(|light| light.values).collect();
        let data =
            serde_json::to_vec_pretty(&serde_json::json!({ "version": 1, "lights": values }))?;
        fs::create_dir_all(&self.directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
        file.write_all(&data)?;
        file.persist_noclobber(self.directory.join(&filename))?;
        Ok(filename)
    }

    pub fn wire(&self) -> String {
        let lights = self
            .lights
            .iter()
            .map(|light| light.values.map(|value| value.to_string()).join(","))
            .collect::<Vec<_>>()
            .join(";");
        format!("manual {lights}")
    }
}

fn load(path: &Path) -> io::Result<Vec<Values>> {
    let preset: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    let invalid = || io::Error::other("Invalid lighting preset.");
    if preset["version"].as_u64() != Some(1) {
        return Err(invalid());
    }
    let lights: Vec<Values> = serde_json::from_value(preset["lights"].clone())?;
    if lights.len() > MAX_LIGHTS
        || lights.iter().any(|light| {
            FIELDS
                .iter()
                .zip(light)
                .any(|((_, range, _), value)| !range.contains(value))
        })
    {
        return Err(invalid());
    }
    Ok(lights)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_presets_round_trip_without_overwriting_or_loading_invalid_lights() {
        let folder = tempfile::tempdir().unwrap();
        let mut editor = Editor {
            directory: folder.path().join("Lighting"),
            name: "Portrait key".into(),
            lights: vec![FIELDS.map(|(_, _, value)| value).into()],
            ..Editor::default()
        };
        let wire = editor.wire();
        let filename = editor.save().unwrap();
        editor.lights[0].values[0] = 500;
        assert_eq!(
            editor.save().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        fs::write(
            editor.directory.join("invalid.lighting.json"),
            r#"{"version":1,"lights":[[0,0,0,0,0,0,0,0]]}"#,
        )
        .unwrap();
        editor.reload().unwrap();
        assert_eq!(editor.files, [filename.clone()]);
        editor.load(&filename).unwrap();
        assert_eq!(editor.wire(), wire);
    }
}
