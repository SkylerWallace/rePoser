use glam::{DQuat, DVec3};
use std::{collections::HashSet, fmt::Write, io};

pub const TSV_HEADER: &str = "bone\tx\ty\tz\tqx\tqy\tqz\tqw\tsx\tsy\tsz";
const HEADER: &str = "Bone name,x,y,z,qX,qY,qZ,qW,scaleX,scaleY,scaleZ";

pub fn is_uuu(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("uuupose") || ext.eq_ignore_ascii_case("uupose")
        })
}

pub fn has_header(line: &str) -> bool {
    line.trim_start_matches('\u{feff}')
        .eq_ignore_ascii_case(HEADER)
}

pub fn convert(text: &str) -> io::Result<String> {
    let invalid = |reason: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid UUU pose: {reason}"),
        )
    };
    let mut lines = text.lines();
    if !lines.next().is_some_and(has_header) {
        return Err(invalid("unrecognized header"));
    }
    let mut ancestors: Vec<(DVec3, DQuat, DVec3)> = Vec::new();
    let mut names = HashSet::new();
    let mut output = format!("{TSV_HEADER}\n");
    // Tree zero is the exported character skeleton. Additional trees describe
    // attached meshes and are not part of Studio's target skeletal component.
    for line in lines {
        let row = line.trim_start_matches('\t');
        let Some(row) = row.strip_prefix("0:") else {
            continue;
        };
        let depth = line.len() - line.trim_start_matches('\t').len();
        let mut fields = row.split(',');
        let name = fields.next().unwrap().trim();
        if depth > ancestors.len()
            || name.is_empty()
            || name.chars().any(char::is_control)
            || !names.insert(name.to_lowercase())
            || names.len() > 4096
        {
            return Err(invalid("invalid primary skeleton hierarchy"));
        }
        let values: Vec<_> = fields
            .map(|field| {
                field
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| invalid("invalid transform value"))
            })
            .collect::<io::Result<_>>()?;
        let [x, y, z, qx, qy, qz, qw, sx, sy, sz] = values[..] else {
            return Err(invalid("expected ten transform values"));
        };
        let mut translation = DVec3::new(x, y, z);
        let mut rotation = DQuat::from_xyzw(qx, qy, qz, qw);
        let mut scale = DVec3::new(sx, sy, sz);
        let length = rotation.length();
        if !length.is_finite() {
            return Err(invalid("invalid quaternion"));
        }
        rotation = if length == 0. {
            DQuat::IDENTITY
        } else {
            rotation.normalize()
        };

        // UUU exports parent-local transforms in Unreal coordinates. Compose
        // them into the component-space transforms expected by the Lua bridge.
        ancestors.truncate(depth);
        if let Some(&(parent_t, parent_r, parent_s)) = ancestors.last() {
            translation = parent_t + parent_r * (parent_s * translation);
            rotation = (parent_r * rotation).normalize();
            scale *= parent_s;
        }
        if !translation.is_finite() || !rotation.is_finite() || !scale.is_finite() {
            return Err(invalid("composed transform out of range"));
        }
        ancestors.push((translation, rotation, scale));
        write!(output, "{name}").unwrap();
        for value in translation
            .to_array()
            .into_iter()
            .chain(rotation.to_array())
            .chain(scale.to_array())
        {
            write!(output, "\t{value}").unwrap();
        }
        output.push('\n');
    }
    if names.is_empty() {
        return Err(invalid("no bones in the primary skeleton"));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_parent_rotation_and_scale_and_skips_attachments() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let pose = format!(
            "{HEADER}\n0:root,10,20,30,0,0,{half},{half},2,3,4\n\t0:child,1,0,0,0,0,0,1,1,1,1\n1:attachment,0,0,0,0,0,0,1,1,1,1\n"
        );
        let tsv = convert(&pose).unwrap();
        let child: Vec<_> = tsv
            .lines()
            .nth(2)
            .unwrap()
            .split('\t')
            .skip(1)
            .map(|x| x.parse::<f64>().unwrap())
            .collect();
        assert!((child[0] - 10.).abs() < 1e-12);
        assert!((child[1] - 22.).abs() < 1e-12);
        assert!((child[2] - 30.).abs() < 1e-12);
        assert_eq!(&child[7..], &[2., 3., 4.]);
        assert_eq!(tsv.lines().count(), 3);
        assert!(convert(&format!("{HEADER}\n\t0:orphan,0,0,0,0,0,0,1,1,1,1\n")).is_err());
    }
}
