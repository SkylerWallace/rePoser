use glam::{DQuat, DVec3, EulerRot};
use std::{collections::HashMap, fmt::Write, io};

pub struct PoseEditor {
    pub mesh: String,
    pub bones: Vec<Bone>,
    pub selected: Option<usize>,
    pub expanded: Vec<bool>,
}

pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub depth: usize,
    pub children: usize,
    pub angles: [i32; 3],
    pub angle_text: [String; 3],
    position: DVec3,
    rotation: DQuat,
    scale: DVec3,
}

impl PoseEditor {
    pub fn parse(mesh: String, source: &str) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid preview skeleton");
        let mut lines = source.lines();
        if lines.next()
            != Some(concat!(
                "bone\tx\ty\tz\tqx\tqy\tqz\tqw\tsx\tsy\tsz",
                "\tparent"
            ))
        {
            return Err(invalid());
        }
        let mut bones: Vec<Bone> = Vec::new();
        let mut indices = HashMap::new();
        for line in lines {
            let mut fields = line.split('\t');
            let name = fields
                .next()
                .filter(|name| !name.is_empty())
                .ok_or_else(invalid)?;
            let mut values = [0.; 10];
            for value in &mut values {
                *value = fields
                    .next()
                    .and_then(|field| field.parse().ok())
                    .filter(|value: &f64| value.is_finite())
                    .ok_or_else(invalid)?;
            }
            let parent = match fields.next().ok_or_else(invalid)? {
                "" => None,
                name => Some(*indices.get(name).ok_or_else(invalid)?),
            };
            if fields.next().is_some()
                || bones.len() >= 4096
                || indices.insert(name, bones.len()).is_some()
            {
                return Err(invalid());
            }
            let [x, y, z, qx, qy, qz, qw, sx, sy, sz] = values;
            let rotation = DQuat::from_xyzw(qx, qy, qz, qw);
            if !rotation.length_squared().is_finite() || rotation.length_squared() == 0. {
                return Err(invalid());
            }
            let depth = parent.map_or(0, |index: usize| bones[index].depth + 1);
            if let Some(index) = parent {
                bones[index].children += 1;
            }
            bones.push(Bone {
                name: name.to_owned(),
                parent,
                depth,
                children: 0,
                angles: [0; 3],
                angle_text: std::array::from_fn(|_| "0".into()),
                position: DVec3::new(x, y, z),
                rotation: rotation.normalize(),
                scale: DVec3::new(sx, sy, sz),
            });
        }
        if bones.is_empty() {
            return Err(invalid());
        }
        let expanded = bones.iter().map(|bone| bone.depth == 0).collect();
        Ok(Self {
            mesh,
            bones,
            selected: Some(0),
            expanded,
        })
    }

    pub fn snapshot(&self) -> String {
        let mut output = format!("{}\n", crate::uuu_pose::TSV_HEADER);
        let mut edited: Vec<(DVec3, DQuat)> = Vec::with_capacity(self.bones.len());
        for bone in &self.bones {
            let (position, rotation) = match bone.parent {
                Some(index) => {
                    let parent = &self.bones[index];
                    let (position, rotation) = edited[index];
                    // Rebase this component-space bone against the edited parent.
                    // Its component-space offset already includes the parent's scale.
                    let delta = rotation * parent.rotation.conjugate();
                    (
                        position + delta * (bone.position - parent.position),
                        delta * bone.rotation,
                    )
                }
                None => (bone.position, bone.rotation),
            };
            let [x, y, z] = bone.angles.map(|angle| f64::from(angle).to_radians());
            let rotation = (rotation * DQuat::from_euler(EulerRot::XYZ, x, y, z)).normalize();
            edited.push((position, rotation));
            write!(output, "{}", bone.name).unwrap();
            for value in position
                .to_array()
                .into_iter()
                .chain(rotation.to_array())
                .chain(bone.scale.to_array())
            {
                write!(output, "\t{value}").unwrap();
            }
            output.push('\n');
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_rotation_moves_descendants_without_affecting_siblings() {
        let source = format!(
            "{}\tparent\n\
             root\t0\t0\t0\t0\t0\t0\t1\t1\t1\t1\t\n\
             shoulder\t1\t0\t0\t0\t0\t0\t1\t1\t1\t1\troot\n\
             wrist\t3\t0\t0\t0\t0\t0\t1\t2\t3\t4\tshoulder\n\
             sibling\t0\t1\t0\t0\t0\t0\t1\t1\t1\t1\troot\n",
            crate::uuu_pose::TSV_HEADER,
        );
        let mut editor = PoseEditor::parse("/Game/Test.Test".into(), &source).unwrap();
        let original = editor.snapshot();
        editor.bones[1].angles[2] = 90;
        let rotated = editor.snapshot();
        let wrist: Vec<f64> = rotated
            .lines()
            .nth(3)
            .unwrap()
            .split('\t')
            .skip(1)
            .map(|value| value.parse().unwrap())
            .collect();
        assert!((wrist[0] - 1.).abs() < 1e-12 && (wrist[1] - 2.).abs() < 1e-12);
        assert!((wrist[5] - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
        assert_eq!(&wrist[7..], &[2., 3., 4.]);
        assert_eq!(original.lines().nth(4), rotated.lines().nth(4));
        editor.bones[1].angles = [0; 3];
        assert_eq!(original, editor.snapshot());
    }
}
