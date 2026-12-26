// Match the mitred stone strips on the pavement. Joints wrap from the
// top of a kerbstone onto its face, with staggered shorter setts below.
fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let p = in.world_pos.xz;
    let street = abs(p-75.0*round(p/75.0));
    let offset = 7.5-min(street.x,street.y);
    let along = select(p.y,p.x,street.x>street.y);
    let gutter = in.world_pos.y < 0.013;
    let course = floor((offset-0.045)/0.193);
    let pitch = select(0.94,0.315,gutter);
    let uv = vec2<f32>(along/pitch+select(0.0,0.5*course,gutter),(offset-0.045)/0.193);
    let cell = floor(uv);
    let jitter = fract(52.982*fract(dot(vec2<f32>(cell.x,select(0.0,cell.y,gutter)),vec2<f32>(0.06711,0.00584))));
    let d = (0.5-abs(fract(uv)-0.5))*vec2<f32>(pitch,0.193);
    let seam = min(d.x,select(1.0,d.y,gutter));
    let aa = clamp(fwidth(along),0.002,0.10);
    let joint = smoothstep(0.004-aa,0.012+aa,seam);
    let lip = 1.0-smoothstep(0.01,0.024+aa,seam);
    let light = (0.23+0.77*joint)*(1.0+0.35*lip)*(0.72+0.57*jitter);
    let fade = (1.0-smoothstep(16.0,54.0,length(view.camera_pos.xyz-in.world_pos)))*step(-0.191,offset);
    let stone = mix(vec3<f32>(1.0),vec3<f32>(1.14,0.96,0.84),select(0.0,jitter,gutter));
    return vec4<f32>(color.rgb*mix(vec3<f32>(1.0),stone*light,fade),color.a);
}
