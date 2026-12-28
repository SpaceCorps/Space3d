//! Tiny files, made here.

use serde_json::json;

/// The colours of the two materials of [`glb`].
pub const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
pub const WITH_PICTURE: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

/// A picture of `width` × 1 pixels.
pub fn picture(width: u32, format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let pixels = image::RgbImage::from_pixel(width, 1, image::Rgb([200, 100, 50]));
    image::DynamicImage::ImageRgb8(pixels)
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

pub fn png(width: u32) -> Vec<u8> {
    picture(width, image::ImageFormat::Png)
}

fn triangle() -> Vec<u8> {
    let points: [[f32; 3]; 3] = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    points.as_flattened().iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A binary glTF of a triangle in [`RED`] at the origin and `up` above it, and one with a picture
/// 10 to the right: three nodes, two materials, from (0, 0, 0) to (11, `up` + 1, 0).
pub fn glb(up: f32) -> Vec<u8> {
    let mut bin = triangle();
    let picture = png(2);
    let picture_at = bin.len();
    bin.extend(&picture);
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mesh = |material: u32| json!({"primitives": [{"attributes": {"POSITION": 0}, "material": material}]});
    let document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 2]}],
        "nodes": [
            {"mesh": 0, "children": [1]},
            {"mesh": 0, "translation": [0.0, up, 0.0]},
            {"mesh": 1, "translation": [10.0, 0.0, 0.0]},
        ],
        "meshes": [mesh(0), mesh(1)],
        "materials": [
            {"pbrMetallicRoughness": {"baseColorFactor": RED}},
            {"pbrMetallicRoughness": {"baseColorFactor": WITH_PICTURE, "baseColorTexture": {"index": 0}}},
        ],
        "textures": [{"source": 0}],
        "images": [{"bufferView": 1, "mimeType": "image/png"}],
        "accessors": [{
            "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
            "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0],
        }],
        "bufferViews": [
            {"buffer": 0, "byteLength": picture_at},
            {"buffer": 0, "byteOffset": picture_at, "byteLength": picture.len()},
        ],
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = document.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut out = b"glTF".to_vec();
    let length = 12 + 8 + text.len() + 8 + bin.len();
    out.extend(2u32.to_le_bytes());
    out.extend((length as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", &text), (b"BIN\0", &bin)] {
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend(kind);
        out.extend(chunk);
    }
    out
}

/// A glTF of one triangle whose points are in the file at `buffer`, and those bytes.
pub fn gltf(buffer: &str) -> (Vec<u8>, Vec<u8>) {
    let document = json!({
        "asset": {"version": "2.0"},
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
        "accessors": [{
            "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
            "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0],
        }],
        "bufferViews": [{"buffer": 0, "byteLength": 36}],
        "buffers": [{"byteLength": 36, "uri": buffer}],
    });
    (document.to_string().into_bytes(), triangle())
}

/// A 2 × 3 rectangle, in the material `green` of `library` when that is given.
pub fn obj(library: Option<&str>) -> Vec<u8> {
    let material = library.map_or(String::new(), |name| format!("mtllib {name}\nusemtl green\n"));
    format!("{material}v 0 0 0\nv 2 0 0\nv 2 3 0\nv 0 3 0\nf 1 2 3 4\n").into_bytes()
}

pub const GREEN: &[u8] = b"newmtl green\nKd 0 1 0\n";
