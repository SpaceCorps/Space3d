//! The box around a model file (GLB, glTF, OBJ).
//!
//! The physics needs it at the moment a thing is made, in the browser and without a window alike, and
//! the engine decodes models later and only when there is a renderer. A glTF file says the smallest and
//! the largest point of each mesh, so nothing has to be decoded.

use serde_json::Value;
use space3d::glam::{Mat4, Quat, Vec3};

/// Smallest and largest point of the model at `path`. The error is a part of a sentence.
pub fn of_model(path: &str, bytes: &[u8]) -> Result<(Vec3, Vec3), String> {
    let mut points = Points::default();
    if path.to_ascii_lowercase().ends_with(".obj") {
        obj(bytes, &mut points);
    } else {
        gltf(bytes, &mut points).ok_or("it is not a glTF file that says how large its meshes are")?;
    }
    points.0.ok_or("there is nothing in it".into())
}

#[derive(Default)]
struct Points(Option<(Vec3, Vec3)>);

impl Points {
    fn add(&mut self, point: Vec3) {
        if point.is_finite() {
            let (min, max) = self.0.unwrap_or((point, point));
            self.0 = Some((min.min(point), max.max(point)));
        }
    }
}

fn obj(bytes: &[u8], points: &mut Points) {
    for line in String::from_utf8_lossy(bytes).lines() {
        let mut words = line.split_ascii_whitespace();
        if words.next() == Some("v") {
            let mut number = || words.next().and_then(|word| word.parse().ok()).unwrap_or(f32::NAN);
            points.add(Vec3::new(number(), number(), number()));
        }
    }
}

/// `None` for what is no glTF. Every number of the file is only used to look something up.
fn gltf(bytes: &[u8], points: &mut Points) -> Option<()> {
    let text = if bytes.starts_with(b"glTF") {
        let length = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?) as usize;
        bytes.get(20..)?.get(..length)?
    } else {
        bytes
    };
    let file: Value = serde_json::from_slice(text).ok()?;
    let nodes = file["nodes"].as_array()?;
    // As the engine's loader does: the scene that the file names, or its first one, or all roots.
    let scene = &file["scenes"][index(&file["scene"]).unwrap_or(0)];
    let roots: Vec<usize> = match scene["nodes"].as_array() {
        Some(list) => list.iter().filter_map(index).collect(),
        None => {
            let children: Vec<usize> = nodes.iter().flat_map(children).collect();
            (0..nodes.len()).filter(|node| !children.contains(node)).collect()
        }
    };
    let mut open: Vec<(usize, Mat4)> = roots.into_iter().map(|root| (root, Mat4::IDENTITY)).collect();
    // A damaged file can go in circles: no more nodes are looked at than there are.
    let mut left = nodes.len();
    while let Some((node, parent)) = open.pop() {
        left = left.checked_sub(1)?;
        let node = nodes.get(node)?;
        let place = parent * place(node);
        for part in file["meshes"][index(&node["mesh"]).unwrap_or(usize::MAX)]["primitives"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let positions = &file["accessors"][index(&part["attributes"]["POSITION"])?];
            let (min, max) = (vec3(&positions["min"])?, vec3(&positions["max"])?);
            for corner in 0..8 {
                let side = |axis: usize| if corner >> axis & 1 == 0 { min[axis] } else { max[axis] };
                points.add(place.transform_point3(Vec3::new(side(0), side(1), side(2))));
            }
        }
        open.extend(children(node).map(|child| (child, place)));
    }
    Some(())
}

fn index(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|number| usize::try_from(number).ok())
}

fn children(node: &Value) -> impl Iterator<Item = usize> {
    node["children"].as_array().into_iter().flatten().filter_map(index)
}

fn floats<const N: usize>(value: &Value) -> Option<[f32; N]> {
    let list: Vec<f32> = value
        .as_array()?
        .iter()
        .filter_map(|v| Some(v.as_f64()? as f32))
        .collect();
    list.try_into().ok()
}

fn vec3(value: &Value) -> Option<Vec3> {
    floats(value).map(Vec3::from_array)
}

fn place(node: &Value) -> Mat4 {
    if let Some(matrix) = floats::<16>(&node["matrix"]) {
        return Mat4::from_cols_array(&matrix);
    }
    Mat4::from_scale_rotation_translation(
        vec3(&node["scale"]).unwrap_or(Vec3::ONE),
        floats(&node["rotation"]).map_or(Quat::IDENTITY, Quat::from_array),
        vec3(&node["translation"]).unwrap_or(Vec3::ZERO),
    )
}
