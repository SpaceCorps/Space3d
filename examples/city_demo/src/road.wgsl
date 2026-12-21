// The road grid has a 75 m pitch. Work in metres so both roads meeting at
// a junction have continuous drainage and worn wheel paths. The two samples
// of the scan also break up the reflection at grazing angles, where the normal
// map averages flat. The detail frequencies roll off with their mip levels.
fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
    let p = in.world_pos.xz;
    let dist = length(view.camera_pos.xyz-in.world_pos);
    let st = vec2<f32>(dot(p,vec2<f32>(0.8,0.6)), dot(p,vec2<f32>(-0.6,0.8)));
    let grit = sample_base(st*0.68, in.layer).g;
    let wear = sample_base(st*0.057, in.layer).g;
    let fine = s3d_sample_normal(st*0.44, in.layer).rg-vec2<f32>(0.5);
    let relief = clamp((grit-0.026)*9.0 + dot(fine,vec2<f32>(0.77,-0.87)), -0.5, 0.62);
    let patches = clamp((wear-0.027)*6.0,-0.18,0.26);
    let street = abs(p-75.0*round(p/75.0));
    let lane = min(street.x,street.y);
    let track = abs(abs(lane-vec2<f32>(1.6,4.1))-vec2<f32>(0.76));
    let weave = sin(dot(p,vec2<f32>(0.29,0.27)))*0.035;
    let tyre = (1.0-smoothstep(0.055,0.225,min(track.x,track.y)+weave+patches*0.2))
        * smoothstep(7.5,13.5,max(street.x,street.y));
    let runoff = smoothstep(5.2,7.45,lane);
    let detail = 1.0-smoothstep(14.0,65.0,dist);
    let gain = 0.82 + patches + relief*detail - 0.19*tyre - 0.28*runoff;
    // Distort a second, much larger wear layer in metres. Break up both
    // periodicity and intensity with the stone scan. Mips handle grazing views.
    let warp = vec2<f32>(sin(p.y*0.37+p.x*0.16),cos(p.x*0.32-p.y*0.13));
    let scars = s3d_sample_emissive((p+warp*0.23)/14.7,in.layer).rgb;
    let wear_gain = 1.0 + detail*(0.39*scars.g - 0.40*scars.b);
    let fissure = detail*scars.r*(0.90+patches*0.5);
    let depression = smoothstep(0.006,0.032,-in.world_pos.y);
    let road = color.rgb*clamp(gain,0.18,1.52)*wear_gain*(1.0-fissure);
    return vec4<f32>(road*(1.0-depression*0.48),color.a);
}
