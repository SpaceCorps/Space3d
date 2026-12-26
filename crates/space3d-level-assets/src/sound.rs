//! Damaged glTF files the engine's decoder would panic on: it trusts numbers that nothing has
//! checked. In a browser a panic ends the game, so those files stop here.

use gltf::json::accessor::{Accessor, ComponentType, Type};
use gltf::json::buffer::View;
use gltf::json::mesh::{Primitive, Semantic};
use gltf::json::validation::Checked;
use gltf::json::{Index, Root};

/// Values of an accessor without bytes in the file (they are all 0): so many at most.
const MAX_ZEROS: u64 = 1 << 22;

/// Whether the engine's decoder can take `bytes`. What it notices itself is left to it.
pub(crate) fn check(bytes: &[u8]) -> Result<(), String> {
    let text = if bytes.starts_with(b"glTF") {
        // (The length of the whole file, which counts these 12 bytes.)
        let length = bytes
            .get(8..12)
            .map(|length| u32::from_le_bytes(length.try_into().unwrap()));
        if length.is_none_or(|length| length < 12) {
            return Err("it is not a whole GLB file".to_owned());
        }
        gltf::Glb::from_slice(bytes).map_err(|err| err.to_string())?.json
    } else {
        bytes.into()
    };
    let root = Root::from_slice(&text).map_err(|err| err.to_string())?;
    let damaged = |what: &str, index: usize| format!("it is damaged ({what} {index})");
    for (index, view) in root.buffer_views.iter().enumerate() {
        let length = root.get(view.buffer).map(|buffer| buffer.byte_length.0);
        let end = view.byte_offset.unwrap_or_default().0.checked_add(view.byte_length.0);
        if end.is_none() || end > length {
            return Err(damaged("buffer view", index));
        }
    }
    for (index, accessor) in root.accessors.iter().enumerate() {
        if !is_inside(accessor, &root) {
            return Err(damaged("accessor", index));
        }
    }
    for (index, mesh) in root.meshes.iter().enumerate() {
        if !mesh.primitives.iter().all(|primitive| is_readable(primitive, &root)) {
            return Err(damaged("mesh", index));
        }
    }
    for (index, image) in root.images.iter().enumerate() {
        let is_somewhere = match image.buffer_view {
            Some(_) => image.mime_type.is_some(),
            None => image.uri.is_some(),
        };
        if !is_somewhere {
            return Err(damaged("image", index));
        }
    }
    Ok(())
}

/// Whether all values of `accessor` are in the file.
fn is_inside(accessor: &Accessor, root: &Root) -> bool {
    let (Checked::Valid(number), Checked::Valid(kind)) = (accessor.component_type, accessor.type_) else {
        return false;
    };
    let size = (number.0.size() * kind.multiplicity()) as u64;
    let count = accessor.count.0;
    let base = match accessor.buffer_view {
        Some(view) => fits(view, accessor.byte_offset.unwrap_or_default().0, count, size, root),
        None => (1..=MAX_ZEROS).contains(&count),
    };
    base && accessor.sparse.as_ref().is_none_or(|sparse| {
        let Checked::Valid(number) = sparse.indices.component_type else {
            return false;
        };
        let (indices, values, count) = (&sparse.indices, &sparse.values, sparse.count.0);
        let index = number.0.size() as u64;
        matches!(number.0, ComponentType::U8 | ComponentType::U16 | ComponentType::U32)
            && fits(indices.buffer_view, indices.byte_offset.0, count, index, root)
            && fits(values.buffer_view, values.byte_offset.0, count, size, root)
    })
}

/// Whether `count` values of `size` bytes, from `offset` on, are in `view`.
fn fits(view: Index<View>, offset: u64, count: u64, size: u64, root: &Root) -> bool {
    let Some(view) = root.get(view) else { return false };
    // (The decoder takes 0 for "one after the other", too.)
    let stride = view.byte_stride.map_or(size, |stride| match stride.0 as u64 {
        0 => size,
        stride => stride,
    });
    let end = || {
        stride
            .checked_mul(count.checked_sub(1)?)?
            .checked_add(size)?
            .checked_add(offset)
    };
    stride >= size && end().is_some_and(|end| end <= view.byte_length.0)
}

/// Whether the values of `primitive` are there and of a kind the decoder knows.
fn is_readable(primitive: &Primitive, root: &Root) -> bool {
    use ComponentType::{F32, U8, U16, U32};
    let kind = |accessor: Index<Accessor>| match root.get(accessor).map(|it| (it.component_type, it.type_)) {
        Some((Checked::Valid(number), Checked::Valid(kind))) => Some((number.0, kind)),
        _ => None,
    };
    let indices = primitive
        .indices
        .is_none_or(|indices| matches!(kind(indices), Some((U8 | U16 | U32, Type::Scalar))));
    indices
        && primitive
            .attributes
            .iter()
            .all(|(name, &accessor)| match (name, kind(accessor)) {
                (_, None) | (Checked::Invalid, _) => false,
                (Checked::Valid(name), Some(kind)) => match name {
                    Semantic::Positions | Semantic::Normals => kind == (F32, Type::Vec3),
                    Semantic::Tangents => kind == (F32, Type::Vec4),
                    Semantic::TexCoords(_) => matches!(kind, (F32 | U8 | U16, Type::Vec2)),
                    Semantic::Colors(_) => matches!(kind, (F32 | U8 | U16, Type::Vec3 | Type::Vec4)),
                    // (Not read.)
                    _ => true,
                },
            })
}
