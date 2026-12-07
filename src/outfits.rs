use crate::valid_object;
use serde_json::Value;
use std::{collections::BTreeMap, fmt, fs, path::Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outfit {
    pub path: String,
    pub label: String,
    pub family: Option<Family>,
    pub preferred: bool,
    pub options: Vec<ModularOption>,
    registered_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Family {
    key: String,
    label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModularOption {
    pub id: String,
    pub label: String,
    pub slot: Slot,
    pub choices: Vec<Material>,
    pub default: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Slot {
    Name(String),
    Index(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Material {
    pub label: String,
    pub path: String,
}

impl fmt::Display for Material {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

pub type Choices = BTreeMap<(String, String), usize>;

impl Outfit {
    pub fn plain(path: &str, label: &str) -> Self {
        Self {
            path: path.into(),
            label: label.into(),
            family: None,
            preferred: false,
            options: Vec::new(),
            registered_name: label.into(),
        }
    }

    pub fn wardrobe_args(&self, selected: &Choices) -> String {
        use std::fmt::Write;
        let mut result = self.path.clone();
        result.push(' ');
        for option in &self.options {
            let choice = option.choice(&self.path, selected);
            match &option.slot {
                Slot::Name(slot) => {
                    result.push('n');
                    for byte in slot.bytes() {
                        write!(result, "{byte:02x}").unwrap();
                    }
                }
                Slot::Index(index) => write!(result, "i{index}").unwrap(),
            }
            result.push('=');
            if let Some(material) = option.choices.get(choice) {
                result.push_str(&material.path);
            } else {
                result.push_str(if choice == 0 { "shown" } else { "hidden" });
            }
            result.push(',');
        }
        if self.options.is_empty() {
            result.push('-');
        }
        result
    }
}

impl ModularOption {
    pub fn choice(&self, path: &str, selected: &Choices) -> usize {
        selected
            .get(&(path.to_owned(), self.id.clone()))
            .copied()
            .filter(|index| *index < self.choices.len().max(2))
            .unwrap_or(self.default)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutfitRow {
    pub label: String,
    pub paths: Vec<String>,
}

impl fmt::Display for OutfitRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

pub fn rows(outfits: &[Outfit]) -> Vec<OutfitRow> {
    let mut rows: Vec<(Option<&Family>, Vec<&Outfit>)> = Vec::new();
    for outfit in outfits {
        if let Some(family) = &outfit.family
            && let Some((_, entries)) = rows
                .iter_mut()
                .find(|(candidate, _)| *candidate == Some(family))
        {
            entries.push(outfit);
        } else {
            rows.push((outfit.family.as_ref(), vec![outfit]));
        }
    }
    rows.into_iter()
        .map(|(family, mut entries)| {
            let label = if entries.len() > 1 {
                if let Some(default) = entries.iter().position(|outfit| outfit.preferred) {
                    entries[..=default].rotate_right(1);
                }
                family.expect("grouped outfits have a family").label.clone()
            } else {
                entries[0].label.clone()
            };
            OutfitRow {
                label,
                paths: entries
                    .into_iter()
                    .map(|entry| entry.path.clone())
                    .collect(),
            }
        })
        .collect()
}

pub fn profile(outfits: &mut Vec<Outfit>, path: &Path, id: &str, name: &str) {
    let Ok(data) = fs::read_to_string(path) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<Value>(data.trim_start_matches('\u{feff}')) else {
        return;
    };
    apply_profile(outfits, &value, id, name);
}

fn apply_profile(outfits: &mut Vec<Outfit>, profile: &Value, id: &str, name: &str) {
    let Some(entries) = profile["outfits"].as_array() else {
        return;
    };
    for entry in entries {
        let registration = entry.get("registration");
        let target = registration.unwrap_or(&entry["match"]);
        let Some(owner) = target["character"].as_str() else {
            continue;
        };
        if !owner.eq_ignore_ascii_case(id) && !owner.eq_ignore_ascii_case(name) {
            continue;
        }
        let asset = registration
            .and_then(|row| row["actor"].as_str().or(row["mesh"].as_str()))
            .or_else(|| target["asset"].as_str())
            .filter(|asset| valid_object(asset));
        let label = target["name"].as_str().filter(|name| !name.is_empty());
        let index = match asset {
            Some(path) => outfits
                .iter()
                .position(|outfit| outfit.path.eq_ignore_ascii_case(path)),
            None if target.get("asset").is_none() => {
                let mut matches = outfits.iter().enumerate().filter(|(_, outfit)| {
                    label.is_some_and(|label| outfit.registered_name.eq_ignore_ascii_case(label))
                });
                let first = matches.next();
                first
                    .filter(|_| matches.next().is_none())
                    .map(|(index, _)| index)
            }
            None => continue,
        };
        let outfit = if let Some(index) = index {
            &mut outfits[index]
        } else if let Some(asset) = asset {
            outfits.push(Outfit::plain(
                asset,
                label.unwrap_or_else(|| asset.rsplit('.').next().unwrap_or(asset)),
            ));
            outfits.last_mut().unwrap()
        } else {
            continue;
        };
        if let Some(display) = entry.get("displayName") {
            outfit.label = display
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(&outfit.registered_name)
                .to_owned();
        }
        if let Some(family) = entry.get("family") {
            outfit.family = family
                .as_str()
                .filter(|label| !label.is_empty())
                .map(|label| Family {
                    key: String::new(),
                    label: label.into(),
                });
            outfit.preferred = false;
        }
        if let Some(default) = entry["familyDefault"].as_bool() {
            outfit.preferred = default;
        }
        if let Some(modular) = entry.get("modular") {
            if modular.is_null() {
                outfit.options.clear();
            } else if let Some(options) = modular_options(modular) {
                outfit.options = options;
            }
        }
    }
}

fn modular_options(profile: &Value) -> Option<Vec<ModularOption>> {
    let rows = profile["options"].as_array()?;
    if !(1..=32).contains(&rows.len()) {
        return None;
    }
    let mut options: Vec<ModularOption> = Vec::new();
    for row in rows {
        let id = row["id"].as_str()?.to_owned();
        let label = row["label"].as_str()?.to_owned();
        let slot = row["slot"].as_str()?;
        let choices = if let Some(materials) = row.get("materials") {
            let materials = materials.as_array()?;
            if !(2..=32).contains(&materials.len()) {
                return None;
            }
            materials
                .iter()
                .map(|material| {
                    Some(Material {
                        label: material["label"].as_str()?.to_owned(),
                        path: material["asset"]
                            .as_str()
                            .filter(|asset| valid_object(asset))?
                            .into(),
                    })
                })
                .collect::<Option<Vec<_>>>()?
        } else {
            Vec::new()
        };
        if id.is_empty()
            || label.is_empty()
            || slot.is_empty()
            || options.iter().any(|option| {
                option.id == id
                    || matches!(&option.slot, Slot::Name(name) if name.eq_ignore_ascii_case(slot))
            })
        {
            return None;
        }
        options.push(ModularOption {
            id,
            label,
            slot: Slot::Name(slot.into()),
            choices,
            default: 0,
        });
    }
    Some(options)
}

#[derive(Default)]
pub struct CookedWardrobe {
    settings: Vec<(String, String, i32, bool)>,
    slots: BTreeMap<String, u32>,
    meshes: Vec<String>,
    colors: Vec<String>,
    color_key: String,
    color_slot: String,
}

impl CookedWardrobe {
    pub fn options(&self, paths: &[&str], mount: &str) -> Vec<ModularOption> {
        if !paths.iter().any(|path| {
            path.rsplit_once('.').is_some_and(|(_, leaf)| {
                self.meshes
                    .iter()
                    .any(|mesh| mesh.eq_ignore_ascii_case(leaf))
            })
        }) {
            return Vec::new();
        }
        self.settings
            .iter()
            .filter_map(|(id, label, number, hidden)| {
                if label.is_empty() {
                    return None;
                }
                let (slot, choices, default) = if *id == self.color_key {
                    if self.color_slot.is_empty()
                        || self.colors.len() < 2
                        || self
                            .colors
                            .iter()
                            .any(|path| !valid_object(path) || !same_mount(path, mount))
                    {
                        return None;
                    }
                    (
                        Slot::Name(self.color_slot.clone()),
                        self.colors
                            .iter()
                            .enumerate()
                            .map(|(index, path)| Material {
                                label: format!("Color {}", index + 1),
                                path: path.clone(),
                            })
                            .collect(),
                        (*number).clamp(0, self.colors.len() as i32 - 1) as usize,
                    )
                } else {
                    (
                        Slot::Index(*self.slots.get(id)?),
                        Vec::new(),
                        usize::from(*hidden),
                    )
                };
                Some(ModularOption {
                    id: id.clone(),
                    label: label.clone(),
                    slot,
                    choices,
                    default,
                })
            })
            .collect()
    }
}

fn same_mount(path: &str, mount: &str) -> bool {
    path.split('/')
        .nth(1)
        .is_some_and(|name| name.eq_ignore_ascii_case(mount))
}

#[derive(Clone, Copy)]
struct Tagged<'a> {
    bytes: &'a [u8],
    names: &'a [String],
}

struct Property<'a> {
    name: &'a str,
    kind: &'a str,
    inner: &'a str,
    flag: bool,
    value: Tagged<'a>,
}

impl<'a> Tagged<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.bytes.split_at_checked(count)?;
        self.bytes = tail;
        Some(head)
    }

    fn word(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn name_id(&mut self) -> Option<(&'a str, u32)> {
        let index = self.word()? & 0x3fff_ffff;
        let suffix = self.word()?;
        Some((self.names.get(index as usize)?.as_str(), suffix))
    }

    fn name(&mut self) -> Option<&'a str> {
        Some(self.name_id()?.0)
    }

    fn string(&mut self) -> Option<String> {
        let length = self.word()? as i32;
        let count = length.unsigned_abs() as usize;
        if count == 0 {
            return Some(String::new());
        }
        if length < 0 {
            let units = self.take(count.checked_mul(2)?)?;
            String::from_utf16(
                &units[..units.len() - 2]
                    .chunks_exact(2)
                    .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
                    .collect::<Vec<_>>(),
            )
            .ok()
        } else {
            String::from_utf8(self.take(count)?[..count - 1].to_vec()).ok()
        }
    }

    fn soft_path(&mut self) -> Option<String> {
        let (path, suffix) = self.name_id()?;
        let subpath = self.string()?;
        if path == "None" || !subpath.is_empty() {
            return Some(String::new());
        }
        Some(if suffix == 0 {
            path.into()
        } else {
            format!("{path}_{}", suffix - 1)
        })
    }

    fn property_with_payload(&mut self, read_payload: bool) -> Option<Option<Property<'a>>> {
        let name = self.name()?;
        if name == "None" {
            return Some(None);
        }
        let kind = self.name()?;
        let size = self.word()? as usize;
        self.take(4)?;
        let mut inner = "";
        let mut flag = false;
        match kind {
            "StructProperty" => {
                inner = self.name()?;
                self.take(16)?;
            }
            "ArrayProperty" | "SetProperty" | "EnumProperty" | "ByteProperty" => {
                inner = self.name()?
            }
            "MapProperty" => {
                inner = self.name()?;
                self.name()?;
            }
            "BoolProperty" => flag = self.take(1)?[0] != 0,
            _ => {}
        }
        match self.take(1)?[0] {
            0 => {}
            1 => {
                self.take(16)?;
            }
            _ => return None,
        }
        // A struct array's declaration describes the elements that follow.
        let value = Tagged {
            bytes: if read_payload { self.take(size)? } else { &[] },
            names: self.names,
        };
        Some(Some(Property {
            name,
            kind,
            inner,
            flag,
            value,
        }))
    }

    fn property(&mut self) -> Option<Option<Property<'a>>> {
        self.property_with_payload(true)
    }

    fn map_count(&mut self) -> Option<usize> {
        (self.word()? == 0).then_some(())?;
        let count = self.word()? as usize;
        (count <= 64).then_some(count)
    }
}

fn field(tag: &str, name: &str) -> bool {
    tag == name
        || tag
            .strip_prefix(name)
            .and_then(|suffix| suffix.strip_prefix('_'))
            .is_some_and(|suffix| suffix.starts_with(|ch: char| ch.is_ascii_digit()))
}

pub fn read_wardrobe(package: &crate::scene_timing::Package, wardrobe: &mut CookedWardrobe) {
    for (name, _, bytes) in package.payloads() {
        let mut tagged = Tagged {
            bytes,
            names: package.names(),
        };
        match name {
            "DA_ModConfig" => {
                let _ = read_config(&mut tagged, wardrobe);
            }
            "Default__ModActor_C" => {
                let _ = read_controller(&mut tagged, wardrobe);
            }
            _ => {}
        }
    }
}

fn read_config(tagged: &mut Tagged<'_>, wardrobe: &mut CookedWardrobe) -> Option<()> {
    while let Some(property) = tagged.property()? {
        if property.name != "ModConfiguration"
            || property.kind != "MapProperty"
            || property.inner != "NameProperty"
        {
            continue;
        }
        let mut value = property.value;
        let mut settings = Vec::new();
        for _ in 0..value.map_count()? {
            let key = value.name()?.to_owned();
            let (mut label, mut number, mut hidden) = (String::new(), 0, false);
            while let Some(item) = value.property()? {
                if field(item.name, "Label") && item.kind == "StrProperty" {
                    label = item.value.clone().string()?;
                } else if field(item.name, "DefaultBool") && item.kind == "BoolProperty" {
                    hidden = item.flag;
                } else if field(item.name, "DefaultInt") && item.kind == "IntProperty" {
                    number = item.value.clone().word()? as i32;
                }
            }
            settings.push((key, label, number, hidden));
        }
        wardrobe.settings = settings;
    }
    Some(())
}

fn read_controller(tagged: &mut Tagged<'_>, wardrobe: &mut CookedWardrobe) -> Option<()> {
    while let Some(property) = tagged.property()? {
        let mut value = property.value;
        match (property.name, property.kind, property.inner) {
            ("WhitelistMeshNames", "ArrayProperty", "NameProperty")
            | ("ColorMaterials", "ArrayProperty", "SoftObjectProperty") => {
                let count = value.word()?;
                if count > 64 {
                    return None;
                }
                if property.name == "WhitelistMeshNames" {
                    wardrobe.meshes = (0..count)
                        .map(|_| value.name().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()?;
                } else {
                    wardrobe.colors = (0..count)
                        .map(|_| value.soft_path())
                        .collect::<Option<Vec<_>>>()?;
                }
            }
            ("SlotToggles", "MapProperty", "NameProperty") => {
                let count = value.map_count()?;
                wardrobe.slots = (0..count)
                    .map(|_| Some((value.name()?.to_owned(), value.word()?)))
                    .collect::<Option<BTreeMap<_, _>>>()?;
            }
            ("ColorConfigKey", "NameProperty", _) => wardrobe.color_key = value.name()?.into(),
            ("ColorSlotName", "NameProperty", _) => wardrobe.color_slot = value.name()?.into(),
            _ => {}
        }
    }
    Some(())
}

pub fn read_registrations(
    package: &crate::scene_timing::Package,
    character: &str,
    mount: &str,
    wardrobe: &CookedWardrobe,
) -> Vec<Outfit> {
    let mut result = Vec::new();
    for (_, class, bytes) in package.payloads() {
        if class != 0xbc84_a424_0bbd_e881 {
            continue;
        }
        if let Some(mut outfits) = registration(
            Tagged {
                bytes,
                names: package.names(),
            },
            character,
            mount,
            wardrobe,
        ) {
            infer_families(&mut outfits, mount);
            result.extend(outfits);
        }
    }
    result
}

fn registration(
    mut data: Tagged<'_>,
    character: &str,
    mount: &str,
    wardrobe: &CookedWardrobe,
) -> Option<Vec<Outfit>> {
    let mut result = Vec::new();
    while let Some(property) = data.property()? {
        if property.name == "Mod Type" {
            return None;
        }
        if (property.name, property.kind, property.inner)
            != ("Character Data", "ArrayProperty", "StructProperty")
        {
            continue;
        }
        let mut value = property.value;
        let count = value.word()?;
        if count > 4096 || value.property_with_payload(false)??.kind != "StructProperty" {
            return None;
        }
        for _ in 0..count {
            let mut label = String::new();
            let mut actor = String::new();
            let mut mesh = String::new();
            let mut owner = "";
            while let Some(root) = value.property()? {
                if root.kind != "StructProperty" {
                    continue;
                }
                let general = field(root.name, "GeneralData");
                let model = field(root.name, "SkeletalMeshData");
                if !general && !model {
                    continue;
                }
                let mut fields = root.value;
                while let Some(mut item) = fields.property()? {
                    if general && item.kind == "StrProperty" && field(item.name, "Name") {
                        label = item.value.string()?;
                    } else if model
                        && field(item.name, "PlayerType")
                        && matches!(item.kind, "NameProperty" | "EnumProperty" | "ByteProperty")
                    {
                        owner = item.value.name()?.rsplit("::").next()?;
                    } else if model
                        && (item.kind == "SoftObjectProperty" || item.inner == "SoftObjectPath")
                    {
                        if field(item.name, "SkeletalMesh") {
                            mesh = item.value.soft_path()?;
                        }
                        if field(item.name, "Actor") {
                            actor = item.value.soft_path()?;
                        }
                    }
                }
            }
            let appearance = if valid_object(&actor) { &actor } else { &mesh };
            if !owner.eq_ignore_ascii_case(character) || !valid_object(appearance) {
                continue;
            }
            let mut outfit = Outfit::plain(appearance, &label);
            outfit.options = wardrobe.options(&[&mesh, &actor], mount);
            result.push(outfit);
        }
    }
    Some(result)
}

fn infer_families(entries: &mut [Outfit], mount: &str) {
    let Some((base, rest)) = entries.split_first_mut() else {
        return;
    };
    if rest.is_empty() || base.label.is_empty() {
        return;
    }
    let base_label = base.label.clone();
    let stem = base_label
        .rsplit_once(" (")
        .filter(|(_, end)| end.ends_with(')'))
        .map(|(stem, _)| stem);
    let shared_stem = stem.filter(|stem| {
        rest.iter().all(|entry| {
            entry
                .label
                .rsplit_once(" (")
                .is_some_and(|(other, end)| other == *stem && end.ends_with(')'))
        })
    });
    // Some packs title each named style as "Outfit name - Variant name".
    let shared_stem = shared_stem.or_else(|| {
        let (stem, _) = base_label.split_once(" - ")?;
        (!stem.is_empty()
            && rest.iter().all(|entry| {
                entry
                    .label
                    .split_once(" - ")
                    .is_some_and(|(other, _)| other == stem)
            }))
        .then_some(stem)
    });
    let numbered = std::iter::once(&*base).chain(rest.iter()).all(|entry| {
        entry
            .label
            .strip_prefix("Variation ")
            .is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })
    });
    let distinct = rest
        .iter()
        .any(|entry| !entry.label.is_empty() && entry.label != base_label);
    let (directory, leaf) = base.path.rsplit_once('/').unwrap_or(("", &base.path));
    let nested = rest.iter().all(|entry| {
        entry.path.rsplit_once('/').is_some_and(|(folder, name)| {
            name == leaf
                && folder
                    .strip_prefix(directory)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
    });
    let unnamed = rest.iter().any(|entry| entry.label.is_empty());
    if !distinct || shared_stem.is_some() || numbered || nested || unnamed {
        let label = shared_stem.map(str::to_owned).unwrap_or_else(|| {
            if distinct && !nested {
                mount.replace('_', " ")
            } else {
                base_label
            }
        });
        base.preferred = true;
        let family = Family {
            key: base.path.clone(),
            label,
        };
        for (index, entry) in std::iter::once(base).chain(rest.iter_mut()).enumerate() {
            entry.family = Some(family.clone());
            if entry.label.is_empty() {
                entry.label = format!("Variation {}", index + 1);
            }
        }
        return;
    }

    // A named accessory variant can use an entirely different package name.
    for (suffix, label) in [
        (" NoGlove", "No glove"),
        (" No Glove", "No glove"),
        (" NoHelmet", "No helmet"),
        (" No Helmet", "No helmet"),
        (" No Mask", "No mask"),
    ] {
        for variant in 0..entries.len() {
            let Some(name) = entries[variant].label.strip_suffix(suffix) else {
                continue;
            };
            if let Some(base) = entries.iter().position(|entry| entry.label == name)
                && entries[variant].family.is_none()
            {
                attach_variant(entries, base, variant, label);
            }
        }
    }

    // Separately named meshes can share a package prefix with their default.
    for index in 0..entries.len() {
        if entries[index].family.is_some() {
            continue;
        }
        let base = &entries[index];
        let package = base.path.split('.').next().unwrap_or(&base.path);
        let variants: Vec<_> = entries
            .iter()
            .enumerate()
            .filter(|(other, entry)| {
                *other != index
                    && entry.family.is_none()
                    && entry
                        .path
                        .split('.')
                        .next()
                        .and_then(|path| path.strip_prefix(package))
                        .is_some_and(|tail| tail.starts_with(['_', '-']) && !tail.contains('/'))
            })
            .map(|(index, _)| index)
            .collect();
        if variants.is_empty() {
            continue;
        }
        let family = Family {
            key: base.path.clone(),
            label: base.label.clone(),
        };
        entries[index].preferred = true;
        entries[index].family = Some(family.clone());
        for index in variants {
            entries[index].family = Some(family.clone());
        }
    }
}

fn attach_variant(entries: &mut [Outfit], base: usize, variant: usize, label: &str) {
    let family = entries[base].family.clone().unwrap_or_else(|| Family {
        key: entries[base].path.clone(),
        label: entries[base].label.clone(),
    });
    entries[base].preferred = true;
    entries[base].family = Some(family.clone());
    entries[variant].family = Some(family);
    entries[variant].label = label.to_owned();
}

pub fn group_stock(outfits: &mut [Outfit]) {
    let costume = |path: &str| -> Option<String> {
        let (folder, _) = path.rsplit_once("/Model/")?;
        Some(folder.rsplit('/').next()?.splitn(4, '_').nth(3)?.into())
    };
    for (root, variant, label, family) in [
        ("Standard", "NoGlove", "No glove", None),
        ("Soldier", "SoldierNoHelmet", "No helmet", Some("Soldier")),
        ("Loveless", "LovelessNoMask", "No mask", None),
        ("ZackCostume", "ZackCostumeDirty", "Dirty", None),
        ("ZackCostume", "ZackCostumeAge21", "Age 21", None),
        (
            "ZackCostume",
            "ZackCostumeDirtyAge21",
            "Dirty, age 21",
            None,
        ),
    ] {
        let base = outfits
            .iter()
            .position(|entry| costume(&entry.path).as_deref() == Some(root));
        let other = outfits
            .iter()
            .position(|entry| costume(&entry.path).as_deref() == Some(variant));
        if let (Some(base), Some(other)) = (base, other) {
            if let Some(label) = family {
                outfits[base].label = label.into();
            }
            attach_variant(outfits, base, other, label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn author_and_player_layers_group_variants_and_keep_the_preferred_selection() {
        let mut outfits = Vec::new();
        apply_profile(
            &mut outfits,
            &json!({"outfits": [
                {"registration": {"character": "tifa", "name": "Cap on", "mesh": "/Lifeguard/Uniform.Uniform"}, "family": "Lifeguard"},
                {"registration": {"character": "tifa", "name": "Cap off", "mesh": "/Lifeguard/NoCap.NoCap"}, "family": "Lifeguard",
                 "modular": {"options": [{"id": "jacket", "label": "Jacket", "slot": "Coat Slot"}]}}
            ]}),
            "PC0002",
            "Tifa",
        );
        apply_profile(
            &mut outfits,
            &json!({"outfits": [
                {"match": {"character": "tifa", "name": "Cap off"}, "displayName": "No cap", "familyDefault": true}
            ]}),
            "PC0002",
            "Tifa",
        );
        let rows = rows(&outfits);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Lifeguard");
        assert_eq!(
            rows[0].paths,
            ["/Lifeguard/NoCap.NoCap", "/Lifeguard/Uniform.Uniform"]
        );
        let selected = Choices::from([(("/Lifeguard/NoCap.NoCap".into(), "jacket".into()), 1)]);
        assert_eq!(
            outfits[1].wardrobe_args(&selected),
            "/Lifeguard/NoCap.NoCap n436f617420536c6f74=hidden,"
        );
    }

    #[test]
    fn cooked_variants_can_share_the_outfit_name_before_a_dash() {
        let mut entries = [
            Outfit::plain("/Test/Standard.Standard", "Rescue Uniform - Standard Hair"),
            Outfit::plain("/Test/Short.Short", "Rescue Uniform - Short Hair"),
            Outfit::plain(
                "/Test/NoVest.NoVest",
                "Rescue Uniform - Short Hair (No Vest)",
            ),
        ];
        infer_families(&mut entries, "Test");
        let rows = rows(&entries);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Rescue Uniform");
        assert_eq!(rows[0].paths.len(), 3);
    }

    #[test]
    fn cooked_options_use_the_whitelist_and_authored_defaults() {
        let wardrobe = CookedWardrobe {
            settings: vec![
                ("cape".into(), "Cape".into(), 0, true),
                ("color".into(), "Color".into(), 1, false),
            ],
            slots: BTreeMap::from([("cape".into(), 3)]),
            meshes: vec!["Jacket".into()],
            colors: vec!["/Coat/Red.Red".into(), "/Coat/Blue.Blue".into()],
            color_key: "color".into(),
            color_slot: "Coat".into(),
        };
        assert!(wardrobe.options(&["/Coat/Other.Other"], "Coat").is_empty());
        let options = wardrobe.options(&["/Coat/Jacket.Jacket"], "Coat");
        assert_eq!(options[0].slot, Slot::Index(3));
        assert_eq!(options[0].default, 1);
        assert_eq!(
            options[1].choices[options[1].default].path,
            "/Coat/Blue.Blue"
        );
    }
}
