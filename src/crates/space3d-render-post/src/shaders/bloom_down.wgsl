// Appended only on devices supporting compact HDR storage. Each dispatch sees
// one level as its source and the next as its destination, including odd mips.
@group(1) @binding(2) var bloom_dst: texture_storage_2d<rg11b10ufloat, write>;

@compute @workgroup_size(8, 8)
fn cs_down(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(bloom_dst);
    if (any(id.xy >= size)) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    textureStore(bloom_dst, id.xy, bloom_down(uv));
}
