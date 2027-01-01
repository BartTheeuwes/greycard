// The film's spatial passes on the GPU, between the per-pixel model's
// stages (film.wgsl, which this source is appended to): greycard-film's
// `Film::render_rect` over a whole frame on `Path::Folded`, in its
// order. Halation and the scatter on the film's linear exposure; the
// couplers' spread on their correction; the grain, sublayer by
// sublayer; the glare added to the scan; and the scanner's unsharp
// mask.
//
// Every blur is greycard-film's `spatial::Blur`, the same kernels to
// the tap, read from `data`: a separable kernel at full resolution with
// the frame's edges mirrored (`fir`), or the coarse grid (`coarse`):
// the pixels gathered into cells by the bilinear tent, the kernel
// among the cells, and the cells laid back by the tent. The sums run in
// the reference's order. A mixture of blurs is a run of them, each
// adding its weight's share of its blur to the last's sum.
//
// The random numbers are greycard-film's: pcg3d of the pixel, the
// stream's key, and a counter, and its Poisson and lognormal draws on
// them, in f32 here where the reference works in f64 (see film_frame.rs
// on what that changes).
//
// Ported, by way of greycard-film, from spektrafilm
// (https://github.com/andreavolpato/spektrafilm),
// `src/spektrafilm/model/diffusion.py`, `couplers.py`, `grain.py`,
// `glare.py`, `utils/fast_gaussian_filter.py`, and
// `runtime/stages/scanning.py`, copyright 2026 Andrea Volpato,
// GPL-3.0-or-later. The hash is pcg3d (Jarzynski and Olano, "Hash
// Functions for GPU Rendering", JCGT 9(3), 2020); the Poisson draw past
// small means is Hörmann's PTRS (1993).

struct Q {
    // x, y: the dispatch's grid (its output's size); z, w: the frame's.
    size: vec4<u32>,
    // x: the band's first invocation row (pace.rs); y: the flags.
    band: vec4<u32>,
    // The coarse grid's first gathered cell and first blurred cell, x
    // and y.
    ints: vec4<i32>,
    // x: where a kernel's taps (or the grain's axis) start in `data`;
    // y: its radius (the axis's points); z: a cell's pixels (where the
    // sublayer's curve starts); w: a random stream's key.
    offs: vec4<u32>,
    // Per kernel: weights, shares, a layer's numbers.
    f: vec4<f32>,
    g: vec4<f32>,
}

// The blur's sum is the weight (`f.x`) times the blur.
const WEIGHT: u32 = 1u;
// The blur's sum is added to the last's (`b0`).
const ACC: u32 = 2u;
// The develop reads the couplers' spread correction from `b`; the scan
// adds the glare in `b0`; the grain's sum is times the micro-structure
// in `b0`.
const WITH_B: u32 = 4u;
// The halation's sum is divided by one plus its share.
const RENORM: u32 = 8u;

@group(0) @binding(9) var<uniform> q: Q;
@group(0) @binding(10) var a0: texture_2d<f32>;
@group(0) @binding(11) var a1: texture_2d<f32>;
@group(0) @binding(12) var a2: texture_2d<f32>;
@group(0) @binding(13) var b0: texture_2d<f32>;
@group(0) @binding(14) var b1: texture_2d<f32>;
@group(0) @binding(15) var b2: texture_2d<f32>;
@group(0) @binding(16) var o0: texture_storage_2d<r32float, write>;
@group(0) @binding(17) var o1: texture_storage_2d<r32float, write>;
@group(0) @binding(18) var o2: texture_storage_2d<r32float, write>;
// The viewport's texture.
@group(0) @binding(20) var view: texture_storage_2d<rgba16float, write>;
// The kernels' taps, the grain's axes and sublayer curves.
@group(0) @binding(19) var<storage, read> data: array<f32>;

// The invocation's place in the dispatch's grid, its band's first row
// added; x below zero when it lies outside.
fn place(gid: vec3<u32>) -> vec2<i32> {
    let x = gid.x;
    let y = gid.y + q.band.x;
    if x >= q.size.x || y >= q.size.y {
        return vec2<i32>(-1, 0);
    }
    return vec2<i32>(i32(x), i32(y));
}

fn ld(t: texture_2d<f32>, x: i32, y: i32) -> f32 {
    return textureLoad(t, vec2<i32>(x, y), 0).x;
}

// Storage textures are not a function's arguments: one writer each.
fn put0(at: vec2<i32>, v: f32) {
    textureStore(o0, at, vec4<f32>(v, 0.0, 0.0, 0.0));
}

fn put1(at: vec2<i32>, v: f32) {
    textureStore(o1, at, vec4<f32>(v, 0.0, 0.0, 0.0));
}

fn put2(at: vec2<i32>, v: f32) {
    textureStore(o2, at, vec4<f32>(v, 0.0, 0.0, 0.0));
}

// scipy.ndimage's `reflect` edge at any distance (`spatial::reflect`).
fn mirror(i: i32, n: i32) -> i32 {
    if n <= 0 {
        return 0;
    }
    if i >= 0 && i < n {
        return i;
    }
    let period = 2 * n;
    var m = i % period;
    if m < 0 {
        m += period;
    }
    if m >= n {
        m = period - 1 - m;
    }
    return m;
}

// A blur's sum as it is kept: times its weight, added to the last's.
fn kept(s: f32, at: vec2<i32>) -> f32 {
    var v = s;
    if (q.band.y & WEIGHT) != 0u {
        v = q.f.x * s;
    }
    if (q.band.y & ACC) != 0u {
        v = textureLoad(b0, at, 0).x + v;
    }
    return v;
}

// The separable blur at full resolution, down the columns
// (`spatial::fir`'s first half).
@compute @workgroup_size(16, 16)
fn fir_v(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let r = i32(q.offs.y);
    let fh = i32(q.size.w);
    var s = 0.0;
    for (var t = 0; t <= 2 * r; t++) {
        s += ld(a0, at.x, mirror(at.y + t - r, fh)) * data[q.offs.x + u32(t)];
    }
    put0(at, s);
}

// Along the rows, the column sums at mirrored columns.
@compute @workgroup_size(16, 16)
fn fir_h(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let r = i32(q.offs.y);
    let fw = i32(q.size.z);
    var s = 0.0;
    for (var t = 0; t <= 2 * r; t++) {
        s += ld(a0, mirror(at.x + t - r, fw), at.y) * data[q.offs.x + u32(t)];
    }
    put0(at, kept(s, at));
}

// The bilinear weight a pixel and a cell of `d` pixels share
// (`spatial::tent`): exact in f32, `d` a power of two.
fn tent(p: i32, c: i32, d: i32) -> f32 {
    let u = (f32(p) + 0.5) / f32(d) - 0.5;
    return max(1.0 - abs(u - f32(c)), 0.0);
}

// The cell whose center is at or before a pixel's.
fn cell_at(p: i32, d: i32) -> i32 {
    return i32(floor((f32(p) + 0.5) / f32(d) - 0.5));
}

// The coarse grid (`spatial::coarse`), its cells `offs.z` pixels:
// along the rows, every frame row at each gathered cell column.
@compute @workgroup_size(16, 16)
fn coarse_rows(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let d = i32(q.offs.z);
    let c = q.ints.x + at.x;
    let fw = i32(q.size.z);
    var acc = 0.0;
    let lo = (c - 1) * d;
    let hi = (c + 2) * d;
    for (var p = lo; p < hi; p++) {
        acc += tent(p, c, d) * ld(a0, mirror(p, fw), at.y);
    }
    put0(at, acc * (1.0 / f32(d)));
}

// Down the columns of that: the cells.
@compute @workgroup_size(16, 16)
fn coarse_cols(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let d = i32(q.offs.z);
    let c = q.ints.y + at.y;
    let fh = i32(q.size.w);
    var acc = 0.0;
    let lo = (c - 1) * d;
    let hi = (c + 2) * d;
    for (var p = lo; p < hi; p++) {
        acc += tent(p, c, d) * ld(a0, at.x, mirror(p, fh));
    }
    put0(at, acc * (1.0 / f32(d)));
}

// The kernel among the cells, down; every cell it reads was gathered.
@compute @workgroup_size(16, 16)
fn coarse_down(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let r = i32(q.offs.y);
    var v = 0.0;
    for (var t = 0; t <= 2 * r; t++) {
        v += ld(a0, at.x, at.y + t) * data[q.offs.x + u32(t)];
    }
    put0(at, v);
}

// And across.
@compute @workgroup_size(16, 16)
fn coarse_across(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let r = i32(q.offs.y);
    var acc = 0.0;
    for (var t = 0; t <= 2 * r; t++) {
        acc += ld(a0, at.x + t, at.y) * data[q.offs.x + u32(t)];
    }
    put0(at, acc);
}

// The cells laid back on the frame by the tent.
@compute @workgroup_size(16, 16)
fn coarse_back(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let d = i32(q.offs.z);
    let cy = cell_at(at.y, d);
    let fy = tent(at.y, cy + 1, d);
    let cx = cell_at(at.x, d);
    let fx = tent(at.x, cx + 1, d);
    let j = cx - q.ints.z;
    let r0 = cy - q.ints.w;
    let a = ld(a0, j, r0) * (1.0 - fx) + ld(a0, j + 1, r0) * fx;
    let b = ld(a0, j, r0 + 1) * (1.0 - fx) + ld(a0, j + 1, r0 + 1) * fx;
    put0(at, kept(a * (1.0 - fy) + b * fy, at));
}

// A picture's three planes split out, and put back.
@compute @workgroup_size(16, 16)
fn unpack_in(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    put0(at, textureLoad(pic, at, 0, 0).x);
    put1(at, textureLoad(pic, at, 1, 0).x);
    put2(at, textureLoad(pic, at, 2, 0).x);
}

@compute @workgroup_size(16, 16)
fn pack_out(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    textureStore(out, at, 0, vec4<f32>(ld(a0, at.x, at.y), 0.0, 0.0, 0.0));
    textureStore(out, at, 1, vec4<f32>(ld(a1, at.x, at.y), 0.0, 0.0, 0.0));
    textureStore(out, at, 2, vec4<f32>(ld(a2, at.x, at.y), 0.0, 0.0, 0.0));
}

// The picture as the viewport draws it: half floats rounded to nearest
// (half.wgsl), each let in as `greycard_core::image::admit` lets it, so
// no NaN or infinity reaches the texture filter. No mask in the alpha.
@compute @workgroup_size(16, 16)
fn view_out(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let v = vec3<f32>(
        admitted(ld(a0, at.x, at.y)),
        admitted(ld(a1, at.x, at.y)),
        admitted(ld(a2, at.x, at.y)),
    );
    textureStore(view, at, halves_nearest(vec4<f32>(v, 0.0)));
}

// `greycard_core::image::admit`: a NaN as zero, the rest held to the
// largest half float.
fn admitted(v: f32) -> f32 {
    if (bitcast<u32>(v) & 0x7fffffffu) > 0x7f800000u {
        return 0.0;
    }
    return clamp(v, -65504.0, 65504.0);
}

// A guide cell's mean log luminance and its variance about it, over the
// pixels of a picture `ints.xy` large, of which the planes are the
// reduced one by `offs.x` (greycard-render's `GuideCells::of_reduced`):
// `offs.y` pixels to a cell each way, the luminance's weights in `f`,
// mid grey in `f.w`, and the floor in `g.x`.
@compute @workgroup_size(16, 16)
fn guide_cells(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let k = i32(q.offs.x);
    let s = i32(q.offs.y);
    let first = at * s;
    let end = min(first + vec2<i32>(s, s), q.ints.xy);
    let last = vec2<i32>(q.size.zw) - vec2<i32>(1, 1);
    var sum = 0.0;
    var squares = 0.0;
    for (var y = first.y / k; y <= (end.y - 1) / k; y += 1) {
        let wy = min((y + 1) * k, end.y) - max(y * k, first.y);
        for (var x = first.x / k; x <= (end.x - 1) / k; x += 1) {
            let wx = min((x + 1) * k, end.x) - max(x * k, first.x);
            let p = min(vec2<i32>(x, y), last);
            let rgb = vec3<f32>(ld(a0, p.x, p.y), ld(a1, p.x, p.y), ld(a2, p.x, p.y));
            let v = max(log2(max(dot(q.f.xyz, rgb), 1e-6) / q.f.w), q.g.x);
            let w = f32(wx * wy);
            sum += w * v;
            squares += w * v * v;
        }
    }
    let n = f32((end.x - first.x) * (end.y - first.y));
    let mean = sum / n;
    textureStore(out, at, 0, vec4<f32>(mean, 0.0, 0.0, 0.0));
    textureStore(out, at, 1, vec4<f32>(max(squares / n - mean * mean, 0.0), 0.0, 0.0, 0.0));
    textureStore(out, at, 2, vec4<f32>(0.0, 0.0, 0.0, 0.0));
}

// Every pixel `f.x`: a mixture whose every weight is zero.
@compute @workgroup_size(16, 16)
fn fill(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    put0(at, q.f.x);
}

// Whether a value is a number and not infinite, read from its bits,
// which a compiler may not assume away.
fn finite(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7fffffffu) < 0x7f800000u;
}

fn is_nan(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7fffffffu) > 0x7f800000u;
}

// `frame::hold` at greycard-film's `RAW_LIMIT`.
fn hold(v: f32) -> f32 {
    if is_nan(v) {
        return 0.0;
    }
    return clamp(v, -1e30, 1e30);
}

// Filming: the film's linear exposure to a scene color, held
// (`Model::expose_raw`); `f.x` the gain.
@compute @workgroup_size(16, 16)
fn expose_raw(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let scene = vec3<f32>(textureLoad(pic, at, 0, 0).x, textureLoad(pic, at, 1, 0).x, textureLoad(pic, at, 2, 0).x);
    let rgb = scene_entry(scene);
    let xyz = vec3<f32>(dot(p.input[0].xyz, rgb), dot(p.input[1].xyz, rgb), dot(p.input[2].xyz, rgb));
    let b = xyz.x + xyz.y + xyz.z;
    let d = max(b, 1e-10);
    let tx = clamp(xyz.x / d, -1e15, 1e15);
    let ty = clamp(xyz.y / d, -1e15, 1e15);
    let uv = clamp(vec2<f32>((1.0 - tx) * (1.0 - tx), ty / max(1.0 - tx, 1e-10)), vec2<f32>(0.0), vec2<f32>(1.0));
    let raw = tc_lookup(uv) * b * q.f.x;
    put0(at, hold(raw.x));
    put1(at, hold(raw.y));
    put2(at, hold(raw.z));
}

// The scatter: `(1 - s) e + s scattered`, `f.x` the share; and the
// grain's blend under its full amount, on the density.
@compute @workgroup_size(16, 16)
fn scatter_mix(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let s = q.f.x;
    put0(at, (1.0 - s) * ld(a0, at.x, at.y) + s * ld(b0, at.x, at.y));
}

// The bounces: `e + a glow`, over one plus `a` where renormalized.
@compute @workgroup_size(16, 16)
fn halo_mix(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let a = q.f.x;
    var v = ld(a0, at.x, at.y) + a * ld(b0, at.x, at.y);
    if (q.band.y & RENORM) != 0u {
        v = v / (1.0 + a);
    }
    put0(at, v);
}

// `log10_floor`: upstream's `log10(fmax(raw, 0) + 1e-10)`.
fn log10_floor(v: f32) -> f32 {
    if is_nan(v) {
        return v;
    }
    return log10(max(v, 0.0) + 1e-10);
}

@compute @workgroup_size(16, 16)
fn log_e(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    put0(at, log10_floor(ld(a0, at.x, at.y)));
    put1(at, log10_floor(ld(a1, at.x, at.y)));
    put2(at, log10_floor(ld(a2, at.x, at.y)));
}

fn a_at(at: vec2<i32>) -> vec3<f32> {
    return vec3<f32>(ld(a0, at.x, at.y), ld(a1, at.x, at.y), ld(a2, at.x, at.y));
}

fn b_at(at: vec2<i32>) -> vec3<f32> {
    return vec3<f32>(ld(b0, at.x, at.y), ld(b1, at.x, at.y), ld(b2, at.x, at.y));
}

fn put3(at: vec2<i32>, v: vec3<f32>) {
    put0(at, v.x);
    put1(at, v.y);
    put2(at, v.z);
}

// The couplers' inhibition of each layer (`Model::coupler_correction`).
@compute @workgroup_size(16, 16)
fn couplers(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    put3(at, coupler_correction(a_at(at)));
}

// The density: at the log exposure less the spread correction in `b`
// (`Model::develop_corrected`), or less its own (`Model::develop`).
@compute @workgroup_size(16, 16)
fn develop(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let l = a_at(at);
    var c: vec3<f32>;
    if (q.band.y & WITH_B) != 0u {
        c = b_at(at);
    } else {
        c = coupler_correction(l);
    }
    put3(at, develop_corrected(l, c));
}

// The random numbers of one pixel in one stream (`grain::Rng`).
var<private> rng_key: u32;
var<private> rng_at: vec2<u32>;
var<private> rng_counter: u32;

fn pcg3d(v0: vec3<u32>) -> vec3<u32> {
    var v = v0 * 1664525u + vec3<u32>(1013904223u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

fn rng_start(key: u32, at: vec2<i32>) {
    rng_key = key;
    rng_at = vec2<u32>(at);
    rng_counter = 0u;
}

fn rng_hash() -> vec3<u32> {
    let h = pcg3d(vec3<u32>(rng_at.x, rng_at.y, rng_key ^ (rng_counter * 0x9E3779B9u)));
    rng_counter += 1u;
    return h;
}

// A uniform in (0, 1) from the reference's 53 bits of one hash, to
// f32's rounding: never 0, and held under 1 where it rounds there.
fn uniform01() -> f32 {
    let h = rng_hash();
    let u = (f32(h.x) + (f32(h.y >> 11u) + 0.5) * 4.76837158203125e-7) * 2.3283064365386963e-10;
    return min(u, 0.99999994);
}

const TAU: f32 = 6.283185307179586;

// A standard normal by Box and Muller. The cosine of 2π u is taken as
// minus that of 2π (u - 1/2), within [-π, π], where WGSL holds a
// cosine's error to its bound.
fn normal() -> f32 {
    let u1 = uniform01();
    let u2 = uniform01();
    return sqrt(-2.0 * log(u1)) * -cos(TAU * (u2 - 0.5));
}

// ln(1 + x), close for small x.
fn log1p_(x: f32) -> f32 {
    if abs(x) < 0.25 {
        let s = x / (2.0 + x);
        let s2 = s * s;
        return 2.0 * s * (1.0 + s2 * (1.0 / 3.0 + s2 * (1.0 / 5.0 + s2 * (1.0 / 7.0 + s2 * (1.0 / 9.0 + s2 * (1.0 / 11.0))))));
    }
    return log(1.0 + x);
}

const HALF_LOG_TAU: f32 = 0.9189385332046727;

// `-lambda + k ln(lambda) - lgamma(k + 1)`, the log of the Poisson's
// mass at k, written so f32 keeps it near k = lambda: past k = 7 as
// Stirling's series for lgamma(k + 1) with the large terms cancelled
// by hand, below it with ln k! summed.
fn log_mass(k: f32, lambda: f32) -> f32 {
    if k < 8.0 {
        var fact = 0.0;
        for (var i = 2; i <= 7; i++) {
            if f32(i) <= k {
                fact += log(f32(i));
            }
        }
        return -lambda + k * log(lambda) - fact;
    }
    let z = k + 1.0;
    let iz = 1.0 / z;
    let iz2 = iz * iz;
    let series = iz * (1.0 / 12.0 - iz2 * (1.0 / 360.0 - iz2 * (1.0 / 1260.0)));
    return k * log1p_((lambda - z) / z) - 0.5 * log(z) + (z - lambda) - HALF_LOG_TAU - series;
}

// A Poisson count of mean `lambda` (`Rng::poisson`).
fn poisson(lambda: f32) -> f32 {
    if !(lambda > 0.0) || is_nan(lambda) {
        return 0.0;
    }
    if !finite(lambda) {
        return lambda;
    }
    if lambda < 12.0 {
        let l = exp(-lambda);
        var pr = 1.0;
        var k = 0.0;
        for (var i = 0; i <= 1000; i++) {
            pr *= uniform01();
            if pr <= l || k >= 1000.0 {
                return k;
            }
            k += 1.0;
        }
        return k;
    }
    if lambda < 1e8 {
        let slam = sqrt(lambda);
        let loglam = log(lambda);
        let b = 0.931 + 2.53 * slam;
        let a = -0.059 + 0.02483 * b;
        let invalpha = 1.1239 + 1.1328 / (b - 3.4);
        let vr = 0.9277 - 3.6224 / (b - 2.0);
        for (var i = 0; i < 64; i++) {
            let u = uniform01() - 0.5;
            let v = uniform01();
            let us = 0.5 - abs(u);
            let k = floor((2.0 * a / us + b) * u + lambda + 0.43);
            if us >= 0.07 && v <= vr {
                return k;
            }
            if k < 0.0 || (us < 0.013 && v > us) {
                continue;
            }
            if log(v) + log(invalpha) - log(a / (us * us) + b) <= log_mass(k, lambda) {
                return k;
            }
        }
    }
    let n = lambda + sqrt(lambda) * normal();
    return max(sign(n) * floor(abs(n) + 0.5), 0.0);
}

// A lognormal of log mean `mu` and log spread `sigma`, the host having
// turned the linear mean and spread into them as the reference does.
fn lognormal(mu: f32, sigma: f32) -> f32 {
    return exp(mu + sigma * normal());
}

// One sublayer's grain of one dye (`Layer::sample` at the share read
// at the density's place on the axis): `f` the layer's most density,
// fog, grains a pixel, and uniformity; `g.x` the axis's sign and `g.y`
// the draw's swing from its mean, one the film's own; `offs` where the
// axis and the sublayer's curve start, their points, and the stream's
// key.
@compute @workgroup_size(16, 16)
fn particles(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let x = q.g.x * ld(a0, at.x, at.y);
    let axis = q.offs.x;
    let k = q.offs.y;
    let sub = q.offs.z;
    // `frame::Place::on` and `read`.
    var share: f32;
    if is_nan(x) || k == 0u {
        share = x;
    } else if x <= data[axis] {
        share = data[sub];
    } else if x >= data[axis + k - 1u] {
        share = data[sub + k - 1u];
    } else {
        // `frame::partition_point`: the search the standard library
        // makes, step for step, as a real axis is not quite in order.
        var size = k;
        var base = 0u;
        for (var s = 0u; s < 17u; s++) {
            if size > 1u {
                let half = size / 2u;
                if data[axis + base + half] <= x {
                    base = base + half;
                }
                size -= half;
            }
        }
        let idx = base + select(0u, 1u, data[axis + base] <= x);
        if idx == 0u || idx >= k {
            // A NaN, made at run time: WGSL refuses one made constant.
            share = bitcast<f32>(0x7fc00000u | (q.band.w & 0u));
        }
        let lo = min(max(idx, 1u) - 1u, k - 2u);
        let dx = data[axis + lo + 1u] - data[axis + lo];
        let inv = select(0.0, 1.0 / dx, dx != 0.0);
        let t = (x - data[axis + lo]) * inv;
        let y0 = data[sub + lo];
        if idx != 0u && idx < k {
            share = y0 + t * (data[sub + lo + 1u] - y0);
        }
    }
    let dmax = q.f.x;
    let dmin = q.f.y;
    let n = q.f.z;
    let d = share + dmin;
    if !finite(d) || !(n > 0.0) || !(dmax > 0.0) {
        put0(at, d);
        return;
    }
    let pr = clamp(d / dmax, 1e-6, 1.0 - 1e-6);
    let sat = 1.0 - pr * q.f.w * (1.0 - 1e-6);
    let od = dmax / n;
    rng_start(q.offs.w, at);
    let drawn = poisson(n * pr / sat) * od * sat;
    if q.g.y == 1.0 {
        put0(at, drawn);
        return;
    }
    let mean = pr * dmax;
    put0(at, mean + q.g.y * (drawn - mean));
}

// A field of lognormals, `f.x` and `f.y` their log mean and spread,
// `f.z` a divisor: the micro-structure's (`Rng::lognormal(1, sigma)`)
// and the glare's (`GlareParams::sample`, percent over 100).
@compute @workgroup_size(16, 16)
fn lognormals(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    rng_start(q.offs.w, at);
    put0(at, lognormal(q.f.x, q.f.y) / q.f.z);
}

// The grain's layers summed, times the micro-structure in `b0` where
// it acts, less the fog: `f.x`.
@compute @workgroup_size(16, 16)
fn grain_sum(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    var s = ld(a0, at.x, at.y);
    if (q.band.y & WITH_B) != 0u {
        s *= ld(b0, at.x, at.y);
    }
    put0(at, s - q.f.x);
}

// Printing and the folded scan, the glare in `b0` added where it acts
// as the viewing white's output times its share (`g.xyz`).
@compute @workgroup_size(16, 16)
fn print_scan(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let d = a_at(at);
    var rgb: vec3<f32>;
    if (p.shape.y & PRINTED) == 0u {
        rgb = scan(d);
    } else {
        rgb = scan(print_density(d));
    }
    if (q.band.y & WITH_B) != 0u {
        let f = ld(b0, at.x, at.y);
        rgb = vec3<f32>(rgb.x + f * q.g.x, rgb.y + f * q.g.y, rgb.z + f * q.g.z);
    }
    put3(at, rgb);
}

// The unsharp mask: `v + amount (v - blurred)`, `f.x` the amount.
@compute @workgroup_size(16, 16)
fn unsharp(@builtin(global_invocation_id) gid: vec3<u32>) {
    let at = place(gid);
    if at.x < 0 {
        return;
    }
    let v = ld(a0, at.x, at.y);
    put0(at, v + q.f.x * (v - ld(b0, at.x, at.y)));
}
