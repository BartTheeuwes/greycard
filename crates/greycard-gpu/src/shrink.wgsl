// The viewport's texture box-averaged by a whole factor each way, a
// thread an output pixel: `greycard_render::reduce::reduce_halves` over
// the whole texture. Each output pixel is the mean of a whole block of
// factor by factor texels, added row by row as the reference adds them,
// its alpha (the op's mask) dropped. The texels past the last whole
// block are left out, as the reference leaves them.

struct Params {
    // The output's size, and the factor.
    size: vec2<u32>,
    factor: u32,
    _pad: u32,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var developed: texture_2d<f32>;
@group(0) @binding(2) var shrunk: texture_storage_2d_array<r32float, write>;

@compute @workgroup_size(16, 16, 1)
fn shrink(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= p.size.x || id.y >= p.size.y {
        return;
    }
    let x0 = id.x * p.factor;
    let y0 = id.y * p.factor;
    var s = vec3<f32>(0.0);
    for (var dy = 0u; dy < p.factor; dy++) {
        for (var dx = 0u; dx < p.factor; dx++) {
            s += textureLoad(developed, vec2<i32>(i32(x0 + dx), i32(y0 + dy)), 0).rgb;
        }
    }
    let n = f32(p.factor * p.factor);
    let at = vec2<i32>(id.xy);
    textureStore(shrunk, at, 0, vec4<f32>(s.x / n, 0.0, 0.0, 0.0));
    textureStore(shrunk, at, 1, vec4<f32>(s.y / n, 0.0, 0.0, 0.0));
    textureStore(shrunk, at, 2, vec4<f32>(s.z / n, 0.0, 0.0, 0.0));
}
