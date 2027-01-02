//! Material interning, map resolution and GPU resources shared by extracted batches.

use super::*;

/// The texture maps of a material, by slot: base color, normal, metallic-roughness, occlusion,
/// emissive (the bindings 1, 3, 5, 7, 9 of the material bind group).
type TextureSet = [Option<TextureHandle>; 5];

/// Slot of the base color map in a [`TextureSet`].
const SLOT_BASE: usize = 0;
/// Slot of the emissive map.
const SLOT_EMISSIVE: usize = 4;
/// Slots of the data maps (normal, metallic-roughness, occlusion): linear textures sharing one
/// texture kind.
const DATA_SLOTS: std::ops::RangeInclusive<usize> = 1..=3;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct MaterialKey {
    /// Base color, metallic, roughness, emissive, normal scale, occlusion strength, alpha cutoff,
    /// UV transform (offset, rotation, scale), as bits.
    words: [u32; 22],
    /// Unlit, double-sided, legacy alpha blend, vertex coat mask.
    flags: u8,
    blend: BlendMode,
    uv1_maps: u8,
    shadows: ShadowMode,
    render_order: i16,
    maps: TextureSet,
    shader: Option<ShaderHandle>,
}

impl MaterialKey {
    fn new(m: &Material) -> Self {
        let b = m.base_color;
        let e = m.emissive;
        let t = m.uv_transform;
        Self {
            words: [
                b.x,
                b.y,
                b.z,
                b.w,
                m.metallic,
                m.roughness,
                m.reflectance,
                m.lightmap_gain,
                m.parallax_depth,
                m.coat_roughness,
                m.clear_coat,
                e.x,
                e.y,
                e.z,
                m.normal_scale,
                m.occlusion_strength,
                m.alpha_cutoff,
                t.offset.x,
                t.offset.y,
                t.rotation,
                t.scale.x,
                t.scale.y,
            ]
            .map(f32::to_bits),
            flags: (m.unlit as u8)
                | (m.double_sided as u8) << 1
                | (m.alpha_blend as u8) << 2
                | (m.vertex_coat_mask as u8) << 3
                | (m.character_shading as u8) << 4,
            blend: m.blend,
            uv1_maps: m.uv1_maps.0,
            shadows: m.shadows,
            render_order: m.render_order,
            maps: [
                m.base_color_texture,
                m.normal_texture,
                m.metallic_roughness_texture,
                m.occlusion_texture,
                m.emissive_texture,
            ],
            shader: m.shader,
        }
    }
}

struct MatEntry {
    key: MaterialKey,
    class: u8,
    last_used: u64,
    live: bool,
    /// Texture set (index in [`MaterialTable::sets`]).
    set: u32,
    /// `FLAG_*` bits the material asks for; the uniform gets those its set can honour
    /// ([`TextureSetEntry::flags`]).
    wanted: u32,
    /// The uniform as written into its slot.
    gpu: GpuMaterial,
}

/// A texture set in use: its maps, what the GPU textures behind them are (resolved in
/// `extract`, once per frame of use) and its material bind group (built in
/// `prepare_material_bind_groups`, after the frame's uploads).
pub struct TextureSetEntry {
    pub maps: TextureSet,
    live: bool,
    /// Last frame the set was resolved against the uploaded textures.
    checked: u64,
    /// `TextureEntry::version` of every map it was resolved for (`u32::MAX`: no GPU texture).
    pub versions: [u32; 5],
    /// Resolved once at least.
    resolved: bool,
    /// `PipelineKey::kinds`: color maps (base, emissive) and data maps are arrays.
    pub kinds: u8,
    /// Slots bound to their texture (bit `slot`); the others get the default of their kind.
    pub available: u8,
    /// Data slots whose texture is sRGB-encoded (bit `slot`): the shader re-encodes them.
    srgb: u8,
    /// A map of the other texture kind than its group was reported.
    warned: bool,
    /// The bind group, with the materials buffer generation and texture versions it binds.
    pub bind_group: Option<(wgpu::BindGroup, u32, [u32; 5])>,
    /// Variant for views drawing into a render target the set samples: that render target is
    /// replaced by its copy (`feedback`) or the default.
    pub own_target: Option<OwnTargetBindGroup>,
}

/// A texture set's bind group for views drawing into one of its maps: (that render target, the
/// copy bound in its place (`None`: the default), materials buffer generation, texture versions,
/// bind group).
type OwnTargetBindGroup = (TextureHandle, Option<wgpu::TextureView>, u32, [u32; 5], wgpu::BindGroup);

impl TextureSetEntry {
    fn new(maps: TextureSet) -> Self {
        Self {
            maps,
            live: true,
            checked: u64::MAX,
            versions: [u32::MAX; 5],
            resolved: false,
            kinds: 0,
            available: 0,
            srgb: 0,
            warned: false,
            bind_group: None,
            own_target: None,
        }
    }

    /// The uniform flags (`MaterialParams::flags.x`) of a material asking for `wanted` with this
    /// set: maps the set cannot bind are dropped (the shader then keeps the factors), ORM
    /// packing needs both slots, and sRGB data maps get their fixup bits.
    fn flags(&self, wanted: u32) -> u32 {
        let available = self.available as u32;
        let mut f = wanted & !(FLAG_MAPS | FLAG_ORM_PACKED) | wanted & FLAG_MAPS & available;
        let orm = FLAG_METALLIC_ROUGHNESS | FLAG_OCCLUSION;
        if wanted & FLAG_ORM_PACKED != 0 && f & orm == orm {
            f |= FLAG_ORM_PACKED;
        }
        for slot in DATA_SLOTS {
            if f & (1 << slot) != 0 && self.srgb & (1 << slot) != 0 {
                f |= 1 << (FLAG_FIXUP_SHIFT + slot as u32);
            }
        }
        f
    }
}

/// Slots of the direct-mapped cache in front of the material map (a power of two).
const MATERIAL_CACHE: usize = 64;

#[derive(Clone)]
struct CachedMaterial {
    material: Material,
    id: u32,
    class: u8,
    /// Frame whose `last_used` this entry already refreshed.
    frame: u64,
}

/// Interns equal materials to one id / uniform slot so they batch together, and their texture
/// sets to one bind group each.
///
/// Every ECS entity carries its `Material` by value, so interning runs once per entity per
/// frame. The last material seen answers most of those with one branch-free comparison of the
/// material (neighbouring entities mostly share materials); a small direct-mapped cache of
/// materials, addressed by a cheap hash of their fields, answers almost all the others (a
/// scene rarely uses more materials at once than the cache has slots); only misses build a
/// [`MaterialKey`] and probe the map.
pub struct MaterialTable {
    map: FastMap<MaterialKey, u32>,
    entries: Vec<MatEntry>,
    free: Vec<u32>,
    cache: [Option<CachedMaterial>; MATERIAL_CACHE],
    /// The cache slot of the last material interned (the per-entity fast path compares it).
    last: Option<usize>,
    /// Interns that missed the cache (tests).
    pub misses: u64,
    /// Texture sets by maps, and the sets.
    set_map: FastMap<TextureSet, u32>,
    pub sets: Vec<TextureSetEntry>,
    free_sets: Vec<u32>,
    /// Scratch of the set garbage collection: sets referenced by live materials.
    set_refs: Vec<bool>,
    /// Frame-wide override bits of the lighting settings (`PipelineKey::globals`).
    pub globals: u8,
    /// Transparent sorting of the lighting settings.
    pub(super) transparent_sort: TransparentSort,
    /// Scratch of [`Self::sort_back_to_front`]: keys, then the sorted instances.
    sort_keys: Vec<u64>,
    sort_order: Vec<u32>,
    /// The default of array-kind maps: a 2-layer white `D2Array` (a 1-layer array would be a
    /// plain 2D texture on GL, which a `sampler2DArray` reads as black). Single-layer maps
    /// default to the renderer's 1×1 white texture.
    pub white_array: Option<wgpu::TextureView>,
    /// The extension stream bound to slot 2 this frame: the arena's, or a zero-filled stand-in
    /// (capacity in vertices) while no mesh has extension data.
    pub ext_buffer: Option<wgpu::Buffer>,
    zero_ext: Option<(wgpu::Buffer, u32)>,
    /// Instance layouts (ids) whose ext-less pipelines were reported.
    ext_warned: Vec<u16>,
}

impl Default for MaterialTable {
    fn default() -> Self {
        Self {
            map: FastMap::default(),
            entries: Vec::new(),
            free: Vec::new(),
            cache: std::array::from_fn(|_| None),
            last: None,
            misses: 0,
            set_map: FastMap::default(),
            sets: Vec::new(),
            free_sets: Vec::new(),
            set_refs: Vec::new(),
            globals: 0,
            transparent_sort: TransparentSort::None,
            sort_keys: Vec::new(),
            sort_order: Vec::new(),
            white_array: None,
            ext_buffer: None,
            zero_ext: None,
            ext_warned: Vec::new(),
        }
    }
}

/// Slot of `m` in [`MaterialTable`]'s direct-mapped cache: a cheap hash of the fields that
/// usually tell materials apart (rotate-xor folds, which pipeline, and one multiply). Equal
/// materials land in the same slot; the rest only matters for how well the cache spreads.
#[inline]
fn cache_slot(m: &Material) -> usize {
    let handle = |t: Option<TextureHandle>| t.map_or(0, |t| (t.index() + 1) ^ t.generation().rotate_left(16));
    let b = m.base_color;
    let e = m.emissive;
    let mut h = (m.unlit as u32) | (m.double_sided as u32) << 1 | (m.alpha_blend as u32) << 2;
    h ^= m.blend.class_bits() as u32 ^ (m.render_order as u16 as u32) << 16;
    h ^= m
        .shader
        .map_or(0, |s| (s.index() + 1) ^ s.generation().rotate_left(16))
        .rotate_left(8);
    for (i, w) in [b.x, b.y, b.z, b.w, m.metallic, m.roughness, e.x, e.y, e.z]
        .into_iter()
        .enumerate()
    {
        h ^= w.to_bits().rotate_left(7 * i as u32 + 1);
    }
    for (i, t) in [
        m.base_color_texture,
        m.normal_texture,
        m.metallic_roughness_texture,
        m.occlusion_texture,
        m.emissive_texture,
    ]
    .into_iter()
    .enumerate()
    {
        h ^= handle(t).rotate_left(5 * i as u32 + 3);
    }
    let h = h.wrapping_mul(0x9E37_79B1) ^ (h >> 15);
    (h.wrapping_mul(0x85EB_CA6B) >> (32 - MATERIAL_CACHE.trailing_zeros())) as usize
}

/// Whether two materials are the same for interning (their `MaterialKey`s are equal): every
/// field compared by bits, folded without branches — the per-entity fast path of
/// [`MaterialTable::intern`], so it must stay cheaper than building a key.
#[inline(always)]
fn same_material(a: &Material, b: &Material) -> bool {
    let f = |x: f32, y: f32| x.to_bits() ^ y.to_bits();
    let h = |x: Option<TextureHandle>, y: Option<TextureHandle>| (x != y) as u32;
    let (ab, bb, ae, be) = (a.base_color, b.base_color, a.emissive, b.emissive);
    let (at, bt) = (a.uv_transform, b.uv_transform);
    let floats = f(ab.x, bb.x)
        | f(ab.y, bb.y)
        | f(ab.z, bb.z)
        | f(ab.w, bb.w)
        | f(a.metallic, b.metallic)
        | f(a.roughness, b.roughness)
        | f(a.reflectance, b.reflectance)
        | f(a.lightmap_gain, b.lightmap_gain)
        | f(a.parallax_depth, b.parallax_depth)
        | f(a.coat_roughness, b.coat_roughness)
        | f(a.clear_coat, b.clear_coat)
        | f(ae.x, be.x)
        | f(ae.y, be.y)
        | f(ae.z, be.z)
        | f(a.normal_scale, b.normal_scale)
        | f(a.occlusion_strength, b.occlusion_strength)
        | f(a.alpha_cutoff, b.alpha_cutoff)
        | f(at.offset.x, bt.offset.x)
        | f(at.offset.y, bt.offset.y)
        | f(at.rotation, bt.rotation)
        | f(at.scale.x, bt.scale.x)
        | f(at.scale.y, bt.scale.y);
    let maps = h(a.base_color_texture, b.base_color_texture)
        | h(a.normal_texture, b.normal_texture)
        | h(a.metallic_roughness_texture, b.metallic_roughness_texture)
        | h(a.occlusion_texture, b.occlusion_texture)
        | h(a.emissive_texture, b.emissive_texture);
    let small = ((a.unlit ^ b.unlit)
        | (a.double_sided ^ b.double_sided)
        | (a.alpha_blend ^ b.alpha_blend)
        | (a.vertex_coat_mask ^ b.vertex_coat_mask)) as u32
        | (a.uv1_maps.0 ^ b.uv1_maps.0) as u32
        | (a.render_order ^ b.render_order) as u16 as u32;
    floats | small | maps == 0
        && a.character_shading == b.character_shading
        && a.shader == b.shader
        && a.blend == b.blend
        && a.shadows == b.shadows
}

/// The `FLAG_*` bits a material asks for (before its set's availability).
fn wanted_flags(m: &Material) -> u32 {
    let mut f = 0;
    if m.normal_texture.is_some() {
        f |= FLAG_NORMAL;
    }
    if m.metallic_roughness_texture.is_some() {
        f |= FLAG_METALLIC_ROUGHNESS;
    }
    if m.occlusion_texture.is_some() {
        f |= FLAG_OCCLUSION;
        if m.occlusion_texture == m.metallic_roughness_texture {
            f |= FLAG_ORM_PACKED;
        }
    }
    if m.emissive_texture.is_some() {
        f |= FLAG_EMISSIVE;
    }
    if !m.uv_transform.is_identity() {
        f |= FLAG_UV_TRANSFORM;
    }
    if matches!(m.shadows, ShadowMode::CastOnly | ShadowMode::None) {
        f |= FLAG_NO_SHADOW;
    }
    f
}

/// The uniform of a material (`flags.x` from `flags`).
fn gpu_material(m: &Material, flags: u32) -> GpuMaterial {
    let t = m.uv_transform.matrix();
    let bounded = |v: f32, max| if v.is_finite() { v.clamp(0.0, max) } else { 0.0 };
    GpuMaterial {
        base_color: m.base_color.to_array(),
        emissive: [
            m.emissive.x,
            m.emissive.y,
            m.emissive.z,
            if m.unlit { 1.0 } else { 0.0 },
        ],
        params: [
            m.metallic,
            m.roughness,
            if m.base_color_texture.is_some() { 1.0 } else { 0.0 },
            bounded(m.clear_coat, 1.0),
        ],
        maps: [
            m.normal_scale,
            m.occlusion_strength,
            m.alpha_cutoff,
            bounded(m.coat_roughness, 1.0),
        ],
        flags: [
            flags,
            m.uv1_maps.0 as u32,
            (m.vertex_coat_mask && m.effective_blend() == BlendMode::Opaque) as u32 | (m.character_shading as u32) << 1,
            // Store a signed offset so a zero-filled legacy uniform retains F0 = 0.04.
            if m.reflectance.is_finite() {
                (bounded(m.reflectance, 1.0) - 0.5).to_bits()
            } else {
                0
            },
        ],
        uv_row0: [t.x_axis.x, t.y_axis.x, t.z_axis.x, bounded(m.parallax_depth, 0.15)],
        uv_row1: [t.x_axis.y, t.y_axis.y, t.z_axis.y, bounded(m.lightmap_gain, 65504.0)],
    }
}

impl MaterialTable {
    /// Material id and pipeline class of `m`, allocating a uniform slot for new materials.
    #[inline(always)]
    pub(super) fn intern(
        &mut self,
        m: &Material,
        frame: u64,
        buf: &mut TrackedBuffer,
        stride: usize,
        cpu_reallocs: &mut u32,
    ) -> (u32, u8) {
        if let Some(c) = self.last.and_then(|slot| self.cache[slot].as_ref())
            && c.frame == frame
            && same_material(&c.material, m)
        {
            return (c.id, c.class);
        }
        self.intern_cached(m, frame, buf, stride, cpu_reallocs)
    }

    /// [`Self::intern`] when the material differs from the previous one (kept out of line so
    /// the per-entity fast path stays small).
    #[inline(never)]
    fn intern_cached(
        &mut self,
        m: &Material,
        frame: u64,
        buf: &mut TrackedBuffer,
        stride: usize,
        cpu_reallocs: &mut u32,
    ) -> (u32, u8) {
        let slot = cache_slot(m);
        if let Some(c) = &mut self.cache[slot]
            && same_material(&c.material, m)
        {
            if c.frame != frame {
                c.frame = frame;
                self.entries[c.id as usize].last_used = frame;
            }
            self.last = Some(slot);
            return (c.id, c.class);
        }
        self.misses += 1;
        let key = MaterialKey::new(m);
        let (id, class) = self.intern_slow(m, key, frame, buf, stride, cpu_reallocs);
        self.cache[slot] = Some(CachedMaterial {
            material: m.clone(),
            id,
            class,
            frame,
        });
        self.last = Some(slot);
        (id, class)
    }

    #[cold]
    fn intern_slow(
        &mut self,
        m: &Material,
        key: MaterialKey,
        frame: u64,
        buf: &mut TrackedBuffer,
        stride: usize,
        cpu_reallocs: &mut u32,
    ) -> (u32, u8) {
        if let Some(&id) = self.map.get(&key) {
            let e = &mut self.entries[id as usize];
            e.last_used = frame;
            return (id, e.class);
        }
        let class = material_class(m);
        let set = self.intern_set(key.maps);
        let wanted = wanted_flags(m);
        let gpu = gpu_material(m, self.sets[set as usize].flags(wanted));
        let entry = MatEntry {
            key,
            class,
            last_used: frame,
            live: true,
            set,
            wanted,
            gpu,
        };
        let id = match self.free.pop() {
            Some(id) => {
                self.entries[id as usize] = entry;
                id
            }
            None => {
                self.entries.push(entry);
                self.entries.len() as u32 - 1
            }
        };
        self.map.insert(key, id);
        buf.write_at(id as usize * stride, bytemuck::bytes_of(&gpu), cpu_reallocs);
        (id, class)
    }

    /// Id of the texture set `maps` (created on first use).
    fn intern_set(&mut self, maps: TextureSet) -> u32 {
        if let Some(&id) = self.set_map.get(&maps) {
            return id;
        }
        let entry = TextureSetEntry::new(maps);
        let id = match self.free_sets.pop() {
            Some(id) => {
                self.sets[id as usize] = entry;
                id
            }
            None => {
                self.sets.push(entry);
                self.sets.len() as u32 - 1
            }
        };
        self.set_map.insert(maps, id);
        id
    }

    /// Drop materials unused for a while so the table does not grow without bound, and the
    /// texture sets no live material uses (with their bind groups).
    pub(super) fn gc(&mut self, frame: u64) {
        const MAX_IDLE: u64 = 600;
        if !frame.is_multiple_of(256) {
            return;
        }
        let first = self.free.len();
        for (i, e) in self.entries.iter_mut().enumerate() {
            if e.live && e.last_used + MAX_IDLE < frame {
                e.live = false;
                self.free.push(i as u32);
            }
        }
        let expired = &self.free[first..];
        if !expired.is_empty() {
            // Animated colours can retire hundreds of uniforms together. Walk the map once
            // instead of hashing and probing a full material key for every expired slot.
            // For a small fraction of expired keys, direct removal avoids
            // scanning a mostly unrelated table. Slot recycling follows entry order in both paths.
            if expired.len() > self.map.capacity() / 16 {
                self.map.retain(|_, id| self.entries[*id as usize].live);
            } else {
                for &id in expired {
                    self.map.remove(&self.entries[id as usize].key);
                }
            }
            // Freed ids get reused for other materials: forget every cached key → id.
            self.cache = std::array::from_fn(|_| None);
            self.last = None;
            self.set_refs.clear();
            self.set_refs.resize(self.sets.len(), false);
            for e in self.entries.iter().filter(|e| e.live) {
                self.set_refs[e.set as usize] = true;
            }
            for (i, s) in self.sets.iter_mut().enumerate() {
                if s.live && !self.set_refs[i] {
                    s.live = false;
                    s.bind_group = None;
                    s.own_target = None;
                    self.set_map.remove(&s.maps);
                    self.free_sets.push(i as u32);
                }
            }
        }
    }

    /// The base color texture of a material.
    pub fn texture(&self, id: u32) -> Option<TextureHandle> {
        self.entries.get(id as usize).and_then(|e| e.key.maps[SLOT_BASE])
    }

    pub fn shader(&self, id: u32) -> Option<ShaderHandle> {
        self.entries.get(id as usize).and_then(|e| e.key.shader)
    }

    /// Texture set of a material.
    pub fn set_of(&self, id: u32) -> u32 {
        self.entries.get(id as usize).map_or(0, |e| e.set)
    }

    /// Transparent draw order of a material (`Material::render_order`).
    pub(super) fn render_order(&self, id: u32) -> i16 {
        self.entries.get(id as usize).map_or(0, |e| e.key.render_order)
    }

    /// Resolve the texture set of `material` against the uploaded textures (once per frame):
    /// texture kinds, which maps can be bound, which data maps are sRGB. When that changes, the
    /// uniforms of the set's materials are rewritten (their map flags).
    pub(super) fn resolve_set(
        &mut self,
        material: u32,
        assets: &RenderAssets,
        frame: u64,
        buf: &mut TrackedBuffer,
        stride: usize,
        cpu_reallocs: &mut u32,
    ) {
        let id = self.set_of(material);
        let Some(set) = self.sets.get_mut(id as usize) else {
            return;
        };
        if set.checked == frame {
            return;
        }
        set.checked = frame;
        let gpu = set
            .maps
            .map(|h| h.and_then(|h| assets.textures.get(h.raw())).filter(|e| e.gpu.is_some()));
        let versions = gpu.map(|e| e.map_or(u32::MAX, |e| e.version));
        if set.resolved && versions == set.versions {
            return;
        }
        set.versions = versions;
        let layered = gpu.map(|e| e.and_then(|e| e.gpu.as_ref()).map(|g| g.layered));
        // The color kind follows the base color map (else the emissive map), the data kind
        // the first data map present.
        let color = layered[SLOT_BASE].or(layered[SLOT_EMISSIVE]).unwrap_or(false);
        let data = DATA_SLOTS.filter_map(|s| layered[s]).next().unwrap_or(false);
        let mut available = 0u8;
        let mut srgb = 0u8;
        let mut mismatch = false;
        for (slot, l) in layered.iter().enumerate() {
            let Some(l) = *l else { continue };
            let kind = if DATA_SLOTS.contains(&slot) { data } else { color };
            if l != kind {
                mismatch = true;
                continue;
            }
            available |= 1 << slot;
            let format = gpu[slot].and_then(|e| e.gpu.as_ref()).map(|g| g.format);
            if DATA_SLOTS.contains(&slot) && format.is_some_and(|f| f.has_srgb_suffix()) {
                srgb |= 1 << slot;
            }
        }
        if mismatch && !set.warned {
            set.warned = true;
            tracing::warn!(
                maps = ?set.maps,
                "a material mixes texture arrays and single-layer textures within its color maps \
                 (base color, emissive) or its data maps (normal, metallic-roughness, occlusion); \
                 the maps of the other kind are not sampled"
            );
        }
        if srgb != 0 && set.srgb != srgb {
            tracing::warn!(
                maps = ?set.maps,
                "a normal, metallic-roughness or occlusion map is an sRGB texture; these are \
                 linear data (upload them with `add_image_linear`): the sample is re-encoded, \
                 losing precision"
            );
        }
        let changed = !set.resolved || (available, srgb) != (set.available, set.srgb);
        set.resolved = true;
        set.kinds = if color { KIND_COLOR_LAYERED } else { 0 } | if data { KIND_DATA_LAYERED } else { 0 };
        set.available = available;
        set.srgb = srgb;
        if !changed {
            return;
        }
        let set = &self.sets[id as usize];
        for (i, e) in self.entries.iter_mut().enumerate() {
            if e.live && e.set == id {
                let flags = set.flags(e.wanted);
                if flags != e.gpu.flags[0] {
                    e.gpu.flags[0] = flags;
                    buf.write_at(i * stride, bytemuck::bytes_of(&e.gpu), cpu_reallocs);
                }
            }
        }
    }

    /// Whether views draw the instances of `s` back to front (`TransparentSort::PerInstance`:
    /// ECS batches of alpha-blended or premultiplied materials up to the size limit).
    pub fn sorts(&self, s: &Source) -> bool {
        match self.transparent_sort {
            TransparentSort::PerInstance { max_instances } => {
                s.blend
                    && s.buffer == SourceBuffer::Ecs
                    && s.count <= max_instances
                    && matches!(
                        BlendMode::from_class(s.class),
                        BlendMode::AlphaBlend | BlendMode::Premultiplied
                    )
            }
            _ => false,
        }
    }

    /// The instances of an ECS batch (`order`, those with their `mask` bit when given) sorted
    /// far to near by the view-space depth of their translation (`view`: world → view);
    /// equal depths keep batch order. Indices into the ECS matrices.
    pub fn sort_back_to_front(
        &mut self,
        order: &[u32],
        mask: Option<&[u64]>,
        matrices: &[[f32; 16]],
        view: glam::Mat4,
        cpu_reallocs: &mut u32,
    ) -> &[u32] {
        let caps = (self.sort_keys.capacity(), self.sort_order.capacity());
        let row = view.row(2);
        self.sort_keys.clear();
        let add = |k: usize| {
            let i = order[k];
            let m = &matrices[i as usize];
            let z = row.dot(glam::Vec4::new(m[12], m[13], m[14], 1.0));
            // Order-preserving f32 → u32: ascending view z = far (most negative) first.
            let bits = z.to_bits();
            let key = if bits >> 31 == 1 { !bits } else { bits | 0x8000_0000 };
            self.sort_keys.push((key as u64) << 32 | k as u64);
        };
        match mask {
            Some(bits) => visible_indices(bits).for_each(add),
            None => (0..order.len()).for_each(add),
        }
        self.sort_keys.sort_unstable();
        self.sort_order.clear();
        self.sort_order
            .extend(self.sort_keys.iter().map(|&k| order[(k & 0xFFFF_FFFF) as usize]));
        if caps != (self.sort_keys.capacity(), self.sort_order.capacity()) {
            *cpu_reallocs += 1;
        }
        &self.sort_order
    }

    /// The pipeline class of a source of `material` drawn with an instance layout: the
    /// extension stream is dropped for layouts without room for it (warned once per layout).
    pub(super) fn class_for_layout(
        &mut self,
        class: u8,
        layout_id: u16,
        layout: &crate::instance::InstanceLayout,
    ) -> u8 {
        if class & CLASS_EXT == 0 || crate::pipeline::ext_fits(layout) {
            return class;
        }
        if !self.ext_warned.contains(&layout_id) {
            self.ext_warned.push(layout_id);
            tracing::warn!(
                layout = layout.name,
                "instance layout uses more than 10 vertex locations: normal maps on it use \
                 per-pixel tangents and second-UV-set maps sample UV0"
            );
        }
        class & !CLASS_EXT
    }

    /// Create the default map textures once (the 2-layer white array), and the extension
    /// stream bound this frame: the arena's, or a zero-filled buffer of its capacity while no
    /// mesh has extension data but an ext pipeline draws.
    pub(super) fn prepare_gpu(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        assets: &RenderAssets,
        ext_used: bool,
        up: &mut Uploader,
    ) {
        if self.white_array.is_none() {
            self.white_array = Some(white_array(device, encoder));
        }
        self.ext_buffer = match &assets.arena.ext {
            Some((b, _)) => {
                self.zero_ext = None;
                Some(b.clone())
            }
            None if ext_used => {
                let capacity = assets.arena.vertices.capacity().max(1);
                if self.zero_ext.as_ref().is_none_or(|(_, c)| *c != capacity) {
                    let b = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("space3d empty extension vertices"),
                        size: capacity as u64 * crate::arena::EXT_VERTEX_SIZE,
                        usage: wgpu::BufferUsages::VERTEX,
                        mapped_at_creation: false,
                    });
                    up.reallocations += 1;
                    self.zero_ext = Some((b, capacity));
                }
                self.zero_ext.as_ref().map(|(b, _)| b.clone())
            }
            None => None,
        };
    }
}

/// The 2-layer white `Rgba8Unorm` array default of array-kind maps (copied from a small
/// staging buffer: rows of 256 bytes).
fn white_array(device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some("space3d white array"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 2,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("space3d white array staging"),
        size: 512,
        usage: wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: true,
    });
    // (Only a lost device leaves a new buffer unmapped: the copy is then invalid anyway.)
    if let Ok(mut bytes) = staging.get_mapped_range_mut(..) {
        for layer in 0..2 {
            crate::gpu::copy_to_staging(bytes.slice(layer * 256..layer * 256 + 4), &[255; 4]);
        }
    }
    staging.unmap();
    encoder.copy_buffer_to_texture(
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 2,
        },
    );
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

impl MaterialTable {
    /// The texture kinds (`PipelineKey::kinds`) of `m`'s maps, as its texture set was last
    /// resolved (0, single-layer maps, for a set no frame has drawn yet).
    pub fn known_kinds(&self, m: &Material) -> u8 {
        let maps: TextureSet = [
            m.base_color_texture,
            m.normal_texture,
            m.metallic_roughness_texture,
            m.occlusion_texture,
            m.emissive_texture,
        ];
        self.set_map
            .get(&maps)
            .and_then(|&i| self.sets.get(i as usize))
            .filter(|s| s.resolved)
            .map_or(0, |s| s.kinds)
    }
}

/// Whether the batches of `material` cast shadows (the depth views' draw filter; blended
/// batches never reach it).
pub fn source_casts(materials: &MaterialTable, material: u32) -> bool {
    let Some(e) = materials.entries.get(material as usize) else {
        return false;
    };
    match e.key.shadows {
        ShadowMode::CastAndReceive | ShadowMode::CastOnly => true,
        ShadowMode::ReceiveOnly | ShadowMode::None => false,
        // Auto: lit opaque and alpha-masked materials (unlit ones, like sky quads, never cast).
        _ => e.key.flags & 1 == 0 && !BlendMode::from_class(e.class).is_transparent(),
    }
}

#[cfg(test)]
mod tests;
