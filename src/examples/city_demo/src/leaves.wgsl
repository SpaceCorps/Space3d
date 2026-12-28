// Replace the blue sky glint on flat groups of leaves with a soft,
// chlorophyll-tinted transmission lobe facing the late sun.
fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let leaf=sample_base(in.uv,in.layer).rgb * in.color.rgb;
    let eye=normalize(view.camera_pos.xyz-in.world_pos);
    let n=normalize(in.normal);
    let l=-view.dir_lights[0].direction.xyz;
    let through=pow(max(0.0,dot(-eye,l)),3.0)*abs(dot(n,l));
    let diffuse=leaf*(0.65+0.55*max(n.y,0.0));
    let highlight=max(color.rgb-diffuse,vec3<f32>(0.0));
    let wax=highlight/(1.0+12.0*max(highlight.r,max(highlight.g,highlight.b)));
    let transmitted=leaf*vec3<f32>(1.4,1.0,0.38)*through;
    return vec4<f32>(min(color.rgb,diffuse)+wax+transmitted,color.a);
}
