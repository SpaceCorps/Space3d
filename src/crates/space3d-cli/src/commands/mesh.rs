use crate::{Ctx, args::MeshCommand};
use anyhow::{Context, Result, bail, ensure};
use space3d_assets::{
    AssetLoader, GltfLoader, LoadContext, ModelData, ObjLoader,
    edit::{mesh::*, texture::encode_png},
};
use space3d_core::{MeshData, glam::Vec3};
use std::{fs, io::Write, path::Path};

fn model(path: &Path, textures: bool) -> Result<ModelData> {
    let name = path.file_name().context("missing model filename")?.to_string_lossy();
    let mut ctx = LoadContext::new(name.as_ref());
    let loader: &dyn AssetLoader<Asset = ModelData> = match ctx.path().extension().as_deref() {
        Some("obj") => &ObjLoader {
            load_materials: textures,
        },
        Some("gltf" | "glb") => &GltfLoader { load_images: textures },
        _ => bail!("expected OBJ, glTF or GLB"),
    };
    let root = path.parent().context("missing model directory")?.canonicalize()?;
    let bytes = fs::read(path).with_context(|| path.display().to_string())?;
    for _ in 0..space3d_assets::MAX_DEPENDENCY_ROUNDS {
        let mut added = false;
        for uri in loader.dependencies(&bytes, &ctx)? {
            if ctx.was_requested(&uri) {
                continue;
            }
            let key = ctx.resolve(&uri);
            ensure!(key.source().is_none(), "external URI in model");
            let file = root
                .join(key.path())
                .canonicalize()
                .with_context(|| format!("missing dependency {uri}"))?;
            ensure!(file.starts_with(&root), "model dependency outside its directory");
            ctx = ctx.with_dependency(&uri, fs::read(file)?);
            added = true;
        }
        if !added {
            break;
        }
    }
    Ok(loader.load(&bytes, &ctx)?)
}

fn prepare(path: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("missing destination")?)?;
    file.write_all(bytes)?;
    Ok(file)
}

fn publish(path: &Path, file: tempfile::NamedTempFile) -> Result<()> {
    file.persist_noclobber(path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    Ok(())
}
fn export(path: &Path, mesh: &MeshData) -> Result<()> {
    let text = match path.extension().and_then(|s| s.to_str()) {
        Some("obj") => to_obj(mesh),
        Some("gltf") => to_gltf(mesh),
        _ => bail!("expected .obj or .gltf output"),
    };
    publish(path, prepare(path, text.as_bytes())?)
}

#[derive(serde::Deserialize)]
struct Capsule {
    start: [[f32; 3]; 2],
    end: [[f32; 3]; 2],
    radius: f32,
}
pub fn run(ctx: &Ctx, cmd: &MeshCommand) -> Result<()> {
    if ctx.exec.dry_run {
        println!("space3d mesh {cmd:?}");
        return Ok(());
    }
    let path = |p: &std::path::PathBuf| ctx.cwd.join(p);
    let load = |p: &std::path::PathBuf| model(&path(p), false).map(|m| m.merged_mesh());
    match cmd {
        MeshCommand::Card {
            input,
            output,
            size,
            eye,
        } => {
            let img = render_model_card(&model(&path(input), true)?, *size, Vec3::from_slice(eye))
                .map_err(anyhow::Error::msg)?;
            publish(&path(output), prepare(&path(output), &encode_png(&img)?)?)
        }
        MeshCommand::Remesh {
            input,
            output,
            resolution,
        } => {
            let mesh = voxel_remesh(&load(input)?, *resolution).map_err(anyhow::Error::msg)?;
            export(&path(output), &mesh)
        }
        MeshCommand::Bake {
            high,
            low,
            normal,
            occlusion,
            size,
            distance,
            radius,
            samples,
        } => {
            let destination = |name: &std::path::PathBuf| -> Result<_> {
                let p = path(name);
                Ok(p.parent()
                    .context("missing output directory")?
                    .canonicalize()?
                    .join(p.file_name().context("missing output name")?))
            };
            let normal = destination(normal)?;
            let occlusion = destination(occlusion)?;
            ensure!(
                normal != occlusion && !normal.try_exists()? && !occlusion.try_exists()?,
                "choose two unused output paths"
            );
            let maps = bake_detail(
                &load(high)?,
                &load(low)?,
                BakeSettings {
                    size: *size,
                    distance: *distance,
                    ao_radius: *radius,
                    ao_samples: *samples,
                },
            )
            .map_err(anyhow::Error::msg)?;
            // Stage both files before publishing either, including across output volumes.
            let n = prepare(&normal, &encode_png(&maps.normal)?)?;
            let ao = prepare(&occlusion, &encode_png(&maps.occlusion)?)?;
            publish(&normal, n)?;
            publish(&occlusion, ao)
        }
        MeshCommand::ClothBake {
            input,
            output,
            pin,
            body,
            surface,
            move_by,
            ticks,
        } => {
            let mesh = load(input)?;
            let mut cloth = Cloth::new(&mesh, ClothConfig::default()).map_err(anyhow::Error::msg)?;
            for &i in pin {
                cloth
                    .pin(i, Vec3::from(*mesh.positions.get(i as usize).context("invalid pin")?))
                    .map_err(anyhow::Error::msg)?;
            }
            let body: Vec<Capsule> = match body {
                Some(p) => serde_json::from_slice(&fs::read(path(p))?)?,
                None => vec![],
            };
            let surface = surface.as_ref().map(load).transpose()?;
            let collider = surface
                .as_ref()
                .map(ClothSurface::new)
                .transpose()
                .map_err(anyhow::Error::msg)?;
            let motion = move_by.as_deref().map_or(Vec3::ZERO, Vec3::from_slice);
            let mut colliders = Vec::with_capacity(body.len());
            for tick in 0..*ticks {
                colliders.clear();
                for c in &body {
                    let at = |t: u32| {
                        [0, 1].map(|i| Vec3::from(c.start[i]).lerp(Vec3::from(c.end[i]), t as f32 / *ticks as f32))
                    };
                    colliders.push(ClothCollider {
                        start: at(tick),
                        end: at(tick + 1),
                        radius: c.radius,
                    });
                }
                if let Some(surface) = &collider {
                    let offsets = [tick, tick + 1].map(|i| motion * (i as f32 / *ticks as f32));
                    cloth.step_with_surface(1. / 60., &colliders, surface, offsets)
                } else {
                    cloth.step(1. / 60., &colliders)
                }
                .map_err(anyhow::Error::msg)?;
            }
            export(&path(output), &cloth.bake())
        }
    }
}
