//! Structural checks only. No texture, mesh or sound data is decoded here.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

#[derive(Default, Debug, Serialize)]
pub(super) struct Stats {
    pub triangles: u64,
    meshes: usize,
    primitives: usize,
    materials: usize,
    textures: usize,
    skins: usize,
    animations: usize,
    morph_targets: usize,
    uv_sets: usize,
    required_extensions: Vec<String>,
}

pub(super) fn check(format: &str, data: &[u8]) -> Result<Option<Stats>> {
    match format {
        "glb" => return glb(data).map(Some),
        "ogg" => ensure!(
            data.starts_with(b"OggS\0") && data.get(28..35) == Some(b"\x01vorbis"),
            "expected Ogg Vorbis"
        ),
        "flac" => ensure!(data.starts_with(b"fLaC") && data.len() >= 42, "expected FLAC"),
        "wav" => ensure!(
            data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") && data.len() >= 44,
            "expected RIFF WAVE"
        ),
        _ => bail!("expected a .glb, .wav, .ogg or .flac file"),
    }
    Ok(None)
}

fn glb(data: &[u8]) -> Result<Stats> {
    ensure!(
        data.starts_with(b"glTF")
            && data.get(4..8) == Some(&2u32.to_le_bytes())
            && data.get(8..12) == Some(&(data.len() as u32).to_le_bytes()),
        "expected a complete GLB 2.0 file"
    );
    let file = gltf::Gltf::from_slice(data).context("invalid GLB")?;
    let blob = file.blob.as_ref().context("missing GLB binary chunk")?;
    for buffer in file.buffers() {
        ensure!(
            matches!(buffer.source(), gltf::buffer::Source::Bin) && buffer.length() <= blob.len(),
            "external or truncated GLB buffer"
        );
    }
    for view in file.views() {
        ensure!(
            view.offset()
                .checked_add(view.length())
                .is_some_and(|end| end <= view.buffer().length()),
            "invalid buffer view"
        );
    }
    for image in file.images() {
        ensure!(
            matches!(image.source(), gltf::image::Source::View { .. }),
            "GLB has external images, use an embedded export"
        );
    }
    let mut stats = Stats {
        meshes: file.meshes().len(),
        materials: file.materials().len(),
        textures: file.textures().len(),
        skins: file.skins().len(),
        animations: file.animations().len(),
        required_extensions: file.extensions_required().map(str::to_owned).collect(),
        ..Stats::default()
    };
    for primitive in file.meshes().flat_map(|m| m.primitives()) {
        use gltf::mesh::{Mode, Semantic};
        let count = primitive
            .indices()
            .or_else(|| primitive.get(&Semantic::Positions))
            .context("missing vertex count")?
            .count() as u64;
        let triangles = match primitive.mode() {
            Mode::Triangles => {
                ensure!(count.is_multiple_of(3), "incomplete triangle");
                count / 3
            }
            Mode::TriangleStrip | Mode::TriangleFan => count.saturating_sub(2),
            _ => 0,
        };
        stats.triangles = stats
            .triangles
            .checked_add(triangles)
            .context("triangle count overflow")?;
        stats.primitives += 1;
        stats.morph_targets += primitive.morph_targets().count();
        stats.uv_sets += primitive
            .attributes()
            .filter(|(s, _)| matches!(s, Semantic::TexCoords(_)))
            .count();
    }
    ensure!(stats.primitives > 0, "GLB has no mesh primitives");
    Ok(stats)
}
