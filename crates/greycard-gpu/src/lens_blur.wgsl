// The lens blur on the GPU: greycard-core's develop::lens_blur (§873)
// and the edge-aware depth it reads (develop::depth_edge), kernel for
// kernel. Every sum runs in the reference's order over the same
// texels, so the results differ from its only by a device's rounding
// of a fused multiply and add, its exp and log, and the start of the
// foreground estimate (whose means are summed in a tree here).
//
// The foreground estimate is the reference's port (develop::foreground)
// of Germer, Uelwer, Conrad, and Harmeling's fast multi-level foreground
// estimation from their PyMatting
// (pymatting/foreground/estimate_foreground_ml.py,
// https://github.com/pymatting/pymatting, MIT License, Copyright (c) 2020
// PyMatting), here on the device.
//
// Planes: the circle of confusion in full floats; the background's
// color with its depth in the alpha, and what the front hides, in half
// floats, rounded to nearest as the reference's are (half.wgsl).

struct Params {
    // The frame's size.
    frame: vec2<u32>,
    // The plane this dispatch writes: its size.
    plane: vec2<u32>,
    // The plane it reads: a level before, a coarser level, the low
    // grid's size.
    other: vec2<u32>,
    // Rows: the first row of the plane written, in its grid (an output
    // strip's first row, a low grid's first row), and of the plane read.
    origin: vec2<i32>,
    // kind (0 lights, 1 back, 2 front), bin, step, color or flag.
    ints: vec4<i32>,
    // ax0 (the row sums' first column), by0 (the blurred grid's first
    // row), the crowd's first row, whether there is a crowd.
    ints2: vec4<i32>,
    // The disc's rows, the window's first and last row (flags), none.
    ints3: vec4<i32>,
    // q_f, the range, hinge(1, range), whether q_f is a finite number.
    focus: vec4<f32>,
    // Boost, the clip, the disc's scale, the picture's peak.
    blur: vec4<f32>,
    // Regularization, gradient weight; the upsample's sx, sy.
    est: vec4<f32>,
    // The upsample's spatial and range factors, its reach.
    up: vec4<f32>,
    // The luma weights.
    luma: vec4<f32>,
    // Boost's knee, most, crowd, and the ceiling.
    consts: vec4<f32>,
    // The bins, far to near.
    bins: array<vec4<f32>, 3>,
    // The bilinear's unit, the reference's `up_unit` of the step.
    grid: vec4<f32>,
    // A band of the dispatch's rows (pace.rs): its first invocation
    // row and its first workgroup row.
    band: vec4<u32>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var image: texture_2d_array<f32>;
@group(0) @binding(2) var coc_in: texture_2d<f32>;
@group(0) @binding(3) var coc_rw: texture_storage_2d<r32float, read_write>;
@group(0) @binding(4) var est_rw: texture_storage_2d_array<r32float, read_write>;
@group(0) @binding(5) var est_in: texture_2d_array<f32>;
@group(0) @binding(6) var lvl_rw: texture_storage_2d_array<r32float, read_write>;
@group(0) @binding(7) var lvl_in: texture_2d_array<f32>;
@group(0) @binding(8) var bg_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var under_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var bg_in: texture_2d<f32>;
@group(0) @binding(11) var under_in: texture_2d<f32>;
@group(0) @binding(12) var low_out: texture_storage_2d<rgba32float, write>;
@group(0) @binding(13) var low_in: texture_2d<f32>;
@group(0) @binding(14) var sums_out: texture_storage_2d<rgba32float, write>;
@group(0) @binding(15) var sums_in: texture_2d<f32>;
@group(0) @binding(16) var blurred_out: texture_storage_2d<rgba32float, write>;
@group(0) @binding(17) var blurred_in: texture_2d<f32>;
@group(0) @binding(18) var crowd_rw: texture_storage_2d<r32float, read_write>;
@group(0) @binding(19) var crowd_in: texture_2d<f32>;
@group(0) @binding(20) var acc_rw: texture_storage_2d_array<r32float, read_write>;
@group(0) @binding(21) var out_picture: texture_storage_2d_array<r32float, write>;
// A disc's rows (dy, full or -1, first rim tap, rim taps) then its rim
// taps (dx, weight as bits).
@group(0) @binding(22) var<storage, read> taps: array<vec4<i32>>;
@group(0) @binding(23) var<storage, read_write> partial: array<vec4<f32>>;
@group(0) @binding(24) var<storage, read_write> flags: array<atomic<u32>>;
// The low-resolution disparity and its guide: (q, ln luma, u, v).
@group(0) @binding(25) var<storage, read> lowq: array<vec4<f32>>;

// An invocation of a band where it sits in the whole dispatch.
fn banded(gid: vec3<u32>) -> vec3<u32> {
    return vec3<u32>(gid.x, gid.y + p.band.x, gid.z);
}

const FOCUS_BIN: i32 = 6;
const NEAREST_BACK: i32 = 5;
const SPAN_BLOCK: i32 = 32;
const MATTE_EDGE: f32 = 0.1;

fn bin(k: i32) -> f32 {
    return p.bins[k / 4][k % 4];
}

fn is_nan(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7fffffffu) > 0x7f800000u;
}

fn is_finite(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7fffffffu) < 0x7f800000u;
}

// A pixel of the picture, a number from 0 to the ceiling.
fn clean(v: f32) -> f32 {
    if is_finite(v) {
        return clamp(v, 0.0, p.consts.w);
    }
    return 0.0;
}

fn raw_pixel(x: i32, y: i32) -> vec3<f32> {
    let at = vec2<i32>(x, y);
    return vec3<f32>(
        textureLoad(image, at, 0, 0).r,
        textureLoad(image, at, 1, 0).r,
        textureLoad(image, at, 2, 0).r,
    );
}

fn pixel(x: i32, y: i32) -> vec3<f32> {
    let v = raw_pixel(x, y);
    return vec3<f32>(clean(v.x), clean(v.y), clean(v.z));
}

// `max(0, x - range)` with its corner rounded (the reference's hinge).
fn hinge(x: f32, range: f32) -> f32 {
    let h = 0.5 * range;
    if x <= range - h {
        return 0.0;
    } else if x >= range + h {
        return x - range;
    }
    let d = x - range + h;
    return (d * d) / (4.0 * h);
}

fn relative_coc(q: f32) -> f32 {
    if is_nan(q) || p.focus.w == 0.0 {
        return 0.0;
    }
    let bits = bitcast<u32>(q);
    if bits == 0x7f800000u {
        return bin(11);
    }
    if bits == 0xff800000u {
        return bin(0);
    }
    let qf = p.focus.x;
    let d = (q - qf) / qf;
    let m = hinge(abs(d), p.focus.y) / p.focus.z;
    let sv = bitcast<f32>((bitcast<u32>(m) & 0x7fffffffu) | (bitcast<u32>(d) & 0x80000000u));
    return clamp(sv, bin(0), bin(11));
}

// The bin below `c` and the share of the one above it.
fn split(c0: f32) -> vec2<f32> {
    let c = clamp(c0, bin(0), bin(11));
    var k = 0;
    loop {
        if !(k + 2 < 12 && c > bin(k + 1)) {
            break;
        }
        k += 1;
    }
    let t = clamp((c - bin(k)) / (bin(k + 1) - bin(k)), 0.0, 1.0);
    return vec2<f32>(f32(k), t);
}

fn share(c: f32, k: i32) -> f32 {
    let s = split(c);
    let lo = i32(s.x);
    if k == lo {
        return 1.0 - s.y;
    } else if k == lo + 1 {
        return s.y;
    }
    return 0.0;
}

fn cover(c: f32, k: i32) -> f32 {
    let s = split(c);
    let lo = i32(s.x);
    if k == lo {
        return 1.0;
    } else if k == lo + 1 {
        return s.y;
    }
    return 0.0;
}

fn depth_alpha(c: f32) -> f32 {
    if c < 0.0 {
        return share(c, FOCUS_BIN);
    } else if c < bin(FOCUS_BIN + 1) {
        return 1.0;
    }
    return 0.0;
}

// The in-focus alpha, the front's part, and the background's, with no
// matte.
fn parts(c: f32) -> vec3<f32> {
    let m = 0.0;
    let a = max(depth_alpha(c), m);
    var f = 0.0;
    if c > 0.0 {
        f = clamp(1.0 - m / MATTE_EDGE, 0.0, 1.0);
    }
    var b = 1.0 - a;
    if c > 0.0 {
        b = (1.0 - a) * (1.0 - f);
    }
    return vec3<f32>(a, f, b);
}

fn knee(rgb: vec3<f32>, clip: f32) -> f32 {
    if clip <= 0.0 {
        return 0.0;
    }
    let top = max(max(rgb.x, rgb.y), rgb.z);
    let t = clamp((top - p.consts.x * clip) / ((1.0 - p.consts.x) * clip), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn boosted(rgb: vec3<f32>, c: f32, crowd: f32) -> vec3<f32> {
    let boost = p.blur.x;
    if boost <= 0.0 {
        return rgb;
    }
    let far = min(2.0 * abs(c), 1.0);
    let alone = clamp(1.0 - crowd / p.consts.z, 0.0, 1.0);
    let g = 1.0 + (p.consts.y - 1.0) * min(boost, 1.0) * knee(rgb, p.blur.y) * far * alone;
    return rgb * g;
}

fn coc_at(x: i32, y: i32) -> f32 {
    return textureLoad(coc_in, vec2<i32>(x, y), 0).r;
}

// t mirrored into 0..n, the edge pixel repeated.
fn mirror(t: i32, n: i32) -> i32 {
    let period = 2 * n;
    var m = t % period;
    if m < 0 {
        m += period;
    }
    if m >= n {
        m = period - 1 - m;
    }
    return m;
}

fn div_floor(a: i32, b: i32) -> i32 {
    let q = a / b;
    if (a % b != 0) && ((a < 0) != (b < 0)) {
        return q - 1;
    }
    return q;
}

// Rust's `round`, half away from zero.
fn round_away(v: f32) -> f32 {
    let t = trunc(v);
    if abs(v - t) >= 0.5 {
        return t + sign(v);
    }
    return t;
}

// ---- The edge-aware upsample of the disparity (depth_edge) ----

fn guide_pixel(rgb0: vec3<f32>) -> vec3<f32> {
    var rgb = vec3<f32>(0.0);
    for (var c = 0; c < 3; c += 1) {
        let v = rgb0[c];
        if is_finite(v) {
            rgb[c] = max(v, 0.0);
        }
    }
    let y = p.luma.x * rgb.x + p.luma.y * rgb.y + p.luma.z * rgb.z;
    let s = rgb.x + rgb.y + rgb.z + p.luma.w;
    return vec3<f32>(log(max(y, p.up.w)), 2.0 * (rgb.x - rgb.y) / s, 2.0 * (rgb.z - rgb.y) / s);
}

@compute @workgroup_size(16, 16)
fn upsample(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.frame.x || id.y >= p.frame.y {
        return;
    }
    let lw = i32(p.other.x);
    let lh = i32(p.other.y);
    let reach = p.ints.x;
    let taps = 2 * reach + 1;
    let ks = p.up.x;
    let kr = p.up.y;
    let v = (f32(id.y) + 0.5) * p.est.w - 0.5;
    let cv = i32(round_away(v));
    let u = (f32(id.x) + 0.5) * p.est.z - 0.5;
    let cu = i32(round_away(u));
    let me = guide_pixel(raw_pixel(i32(id.x), i32(id.y)));
    var sum = 0.0;
    var weight = 0.0;
    var plain = 0.0;
    var plain_weight = 0.0;
    for (var j = 0; j < taps; j += 1) {
        let ty = cv - reach + j;
        let dy = f32(ty) - v;
        let wy = exp(-(dy * dy) * ks);
        let ry = clamp(ty, 0, lh - 1);
        for (var i = 0; i < taps; i += 1) {
            let tx = cu - reach + i;
            let dx = f32(tx) - u;
            let wx = exp(-(dx * dx) * ks);
            let rx = clamp(tx, 0, lw - 1);
            let texel = lowq[ry * lw + rx];
            let g = texel.yzw;
            let d0 = me.x - g.x;
            let d1 = me.y - g.y;
            let d2 = me.z - g.z;
            let r2 = d0 * d0 + d1 * d1 + d2 * d2;
            let spatial = wy * wx;
            let wt = spatial * exp(-r2 * kr);
            var q = texel.x;
            if !is_finite(q) {
                q = 0.0;
            }
            sum += wt * q;
            plain += spatial * q;
            weight += wt;
            plain_weight += spatial;
        }
    }
    var out = plain / plain_weight;
    if weight > 1e-30 {
        out = sum / weight;
    }
    textureStore(coc_rw, vec2<i32>(id.xy), vec4<f32>(out, 0.0, 0.0, 0.0));
}

// The disparity made the relative circle of confusion, in place.
@compute @workgroup_size(16, 16)
fn coc(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.frame.x || id.y >= p.frame.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    let q = textureLoad(coc_rw, at).r;
    textureStore(coc_rw, at, vec4<f32>(relative_coc(q), 0.0, 0.0, 0.0));
}

// ---- What the foreground estimate starts from ----

var<workgroup> tally_sums: array<array<vec4<f32>, 4>, 256>;

// Each workgroup's 16 by 16 pixels summed: the color where the alpha is
// over 0.9, its count; under 0.1, its count; of all; and the peak and
// how many pixels have any background.
@compute @workgroup_size(16, 16)
fn tally(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nw: vec3<u32>,
) {
    let id = banded(gid);
    var s: array<vec4<f32>, 4>;
    s[0] = vec4<f32>(0.0);
    s[1] = vec4<f32>(0.0);
    s[2] = vec4<f32>(0.0);
    s[3] = vec4<f32>(0.0);
    if id.x < p.frame.x && id.y < p.frame.y {
        let x = i32(id.x);
        let y = i32(id.y);
        let px = pixel(x, y);
        let pr = parts(coc_at(x, y));
        let a = clamp(pr.x, 0.0, 1.0);
        if a > 0.9 {
            s[0] = vec4<f32>(px, 1.0);
        }
        if a < 0.1 {
            s[1] = vec4<f32>(px, 1.0);
        }
        var b = 0.0;
        if pr.z > 0.0 {
            b = 1.0;
        }
        s[2] = vec4<f32>(px, 1.0);
        s[3] = vec4<f32>(max(max(px.x, px.y), px.z), b, 0.0, 0.0);
    }
    tally_sums[li] = s;
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride >>= 1u) {
        if li < stride {
            let o = tally_sums[li + stride];
            var m = tally_sums[li];
            m[0] += o[0];
            m[1] += o[1];
            m[2] += o[2];
            m[3] = vec4<f32>(max(m[3].x, o[3].x), m[3].y + o[3].y, 0.0, 0.0);
            tally_sums[li] = m;
        }
        workgroupBarrier();
    }
    if li == 0u {
        let at = ((wg.y + p.band.y) * nw.x + wg.x) * 4u;
        let m = tally_sums[0];
        partial[at] = m[0];
        partial[at + 1u] = m[1];
        partial[at + 2u] = m[2];
        partial[at + 3u] = m[3];
    }
}

// ---- The foreground estimate (Germer et al., develop::foreground) ----

// The level's alpha at (x, y): the frame's at its nearest pixel.
fn level_alpha(x: i32, y: i32) -> f32 {
    let w0 = p.frame.x;
    let h0 = p.frame.y;
    let fx = min(u32(x) * w0 / p.plane.x, w0 - 1u);
    let fy = min(u32(y) * h0 / p.plane.y, h0 - 1u);
    let a = parts(coc_at(i32(fx), i32(fy))).x;
    if is_finite(a) {
        return clamp(a, 0.0, 1.0);
    }
    return 0.0;
}

fn level_pixel(x: i32, y: i32) -> vec3<f32> {
    let w0 = p.frame.x;
    let h0 = p.frame.y;
    let fx = min(u32(x) * w0 / p.plane.x, w0 - 1u);
    let fy = min(u32(y) * h0 / p.plane.y, h0 - 1u);
    return pixel(i32(fx), i32(fy));
}

// A level's F and B from the level before, by nearest neighbor.
@compute @workgroup_size(16, 16)
fn est_init(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let sx = min(id.x * p.other.x / p.plane.x, p.other.x - 1u);
    let sy = min(id.y * p.other.y / p.plane.y, p.other.y - 1u);
    for (var l = 0; l < 6; l += 1) {
        let v = textureLoad(est_in, vec2<i32>(i32(sx), i32(sy)), l, 0).r;
        textureStore(est_rw, vec2<i32>(id.xy), l, vec4<f32>(v, 0.0, 0.0, 0.0));
    }
}

fn est_f(x: i32, y: i32) -> vec3<f32> {
    let at = vec2<i32>(x, y);
    return vec3<f32>(
        textureLoad(est_rw, at, 0).r,
        textureLoad(est_rw, at, 1).r,
        textureLoad(est_rw, at, 2).r,
    );
}

fn est_b(x: i32, y: i32) -> vec3<f32> {
    let at = vec2<i32>(x, y);
    return vec3<f32>(
        textureLoad(est_rw, at, 3).r,
        textureLoad(est_rw, at, 4).r,
        textureLoad(est_rw, at, 5).r,
    );
}

// One color of the checkerboard solved, reading only the other's.
@compute @workgroup_size(16, 16)
fn est_solve(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    let w = i32(p.plane.x);
    let h = i32(p.plane.y);
    let y = i32(id.y);
    let x = 2 * i32(id.x) + (p.ints.w + y) % 2;
    if x >= w || y >= h {
        return;
    }
    let a0 = level_alpha(x, y);
    let a1 = 1.0 - a0;
    var a00 = a0 * a0;
    let a01 = a0 * a1;
    var a11 = a1 * a1;
    let im = level_pixel(x, y);
    var r0 = im * a0;
    var r1 = im * a1;
    let own_f = est_f(x, y);
    let own_b = est_b(x, y);
    var nx = array<i32, 4>(max(x - 1, 0), min(x + 1, w - 1), x, x);
    var ny = array<i32, 4>(y, y, max(y - 1, 0), min(y + 1, h - 1));
    for (var n = 0; n < 4; n += 1) {
        let da = p.est.x + p.est.y * abs(a0 - level_alpha(nx[n], ny[n]));
        var fv = own_f;
        var bv = own_b;
        if nx[n] != x || ny[n] != y {
            fv = est_f(nx[n], ny[n]);
            bv = est_b(nx[n], ny[n]);
        }
        a00 += da;
        a11 += da;
        r0 += da * fv;
        r1 += da * bv;
    }
    let inv = 1.0 / (a00 * a11 - a01 * a01);
    let m00 = inv * a11;
    let m01 = -inv * a01;
    let m11 = inv * a00;
    let peak = p.blur.w;
    let at = vec2<i32>(x, y);
    for (var c = 0; c < 3; c += 1) {
        let f = clamp(m00 * r0[c] + m01 * r1[c], 0.0, peak);
        let b = clamp(m01 * r0[c] + m11 * r1[c], 0.0, peak);
        textureStore(est_rw, at, c, vec4<f32>(f, 0.0, 0.0, 0.0));
        textureStore(est_rw, at, 3 + c, vec4<f32>(b, 0.0, 0.0, 0.0));
    }
}

// ---- The push-pulls: the background with its depth, what the front
// hides. Layers 0 to 3 the background's premultiplied color and depth,
// 4 its weight; 5 to 8 what the front hides, 9 its weight. ----

fn weight_clean(v: f32) -> f32 {
    if is_finite(v) {
        return clamp(v, 0.0, 1.0);
    }
    return 0.0;
}

// Built whole with `select`, no component written by index: FXC writes
// one only by unrolling every loop around it, and `pp_frame`'s are
// around this (issue 600).
fn premultiply(v: vec4<f32>, a: f32) -> vec4<f32> {
    let finite = (bitcast<vec4<u32>>(v) & vec4<u32>(0x7fffffffu)) < vec4<u32>(0x7f800000u);
    return select(vec4<f32>(0.0), v * a, finite);
}

// The background's value and weight at a pixel of the frame, then what
// the front hides.
struct Fill {
    bg: vec4<f32>,
    bg_weight: f32,
    under: vec4<f32>,
    under_weight: f32,
}

fn fill_at(x: i32, y: i32) -> Fill {
    let c = coc_at(x, y);
    let pr = parts(c);
    let px = pixel(x, y);
    let none = p.ints3.w != 0;
    var color = px;
    if !none && pr.x > 0.0 {
        color = vec3<f32>(
            textureLoad(est_in, vec2<i32>(x, y), 3, 0).r,
            textureLoad(est_in, vec2<i32>(x, y), 4, 0).r,
            textureLoad(est_in, vec2<i32>(x, y), 5, 0).r,
        );
    }
    var wa = pr.z;
    if none {
        wa = pr.x;
    }
    var f: Fill;
    f.bg_weight = weight_clean(wa);
    f.bg = premultiply(vec4<f32>(color, c), f.bg_weight);
    f.under_weight = weight_clean(1.0 - pr.y);
    f.under = premultiply(vec4<f32>(pr.x * px, pr.x), f.under_weight);
    return f;
}

fn store_level(at: vec2<i32>, bg: vec4<f32>, ba: f32, under: vec4<f32>, ua: f32) {
    for (var c = 0; c < 4; c += 1) {
        textureStore(lvl_rw, at, c, vec4<f32>(bg[c], 0.0, 0.0, 0.0));
        textureStore(lvl_rw, at, 5 + c, vec4<f32>(under[c], 0.0, 0.0, 0.0));
    }
    textureStore(lvl_rw, at, 4, vec4<f32>(ba, 0.0, 0.0, 0.0));
    textureStore(lvl_rw, at, 9, vec4<f32>(ua, 0.0, 0.0, 0.0));
}

fn level_in(at: vec2<i32>, base: i32) -> vec4<f32> {
    return vec4<f32>(
        textureLoad(lvl_in, at, base, 0).r,
        textureLoad(lvl_in, at, base + 1, 0).r,
        textureLoad(lvl_in, at, base + 2, 0).r,
        textureLoad(lvl_in, at, base + 3, 0).r,
    );
}

fn held(sp: vec4<f32>, sa: f32) -> vec4<f32> {
    let h = min(sa, 1.0);
    var k = 0.0;
    if sa > 0.0 {
        k = h / sa;
    }
    return sp * k;
}

// Level 1 of both pyramids from the frame.
@compute @workgroup_size(16, 16)
fn pp_frame(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let w = i32(p.frame.x);
    let h = i32(p.frame.y);
    var sb = vec4<f32>(0.0);
    var sba = 0.0;
    var su = vec4<f32>(0.0);
    var sua = 0.0;
    let y0 = 2 * i32(id.y);
    let x0 = 2 * i32(id.x);
    // Counted from a constant to a constant, the frame's edge a test
    // inside, so FXC can unroll these should a component write be
    // reached from them again (X3511, issue 600).
    for (var dy = 0; dy < 2; dy += 1) {
        let yy = y0 + dy;
        for (var dx = 0; dx < 2; dx += 1) {
            let xx = x0 + dx;
            if yy < h && xx < w {
                let f = fill_at(xx, yy);
                sb += f.bg;
                sba += f.bg_weight;
                su += f.under;
                sua += f.under_weight;
            }
        }
    }
    store_level(vec2<i32>(id.xy), held(sb, sba), min(sba, 1.0), held(su, sua), min(sua, 1.0));
}

// A level of both pyramids from the one below.
@compute @workgroup_size(16, 16)
fn pp_down(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let w = i32(p.other.x);
    let h = i32(p.other.y);
    var sb = vec4<f32>(0.0);
    var sba = 0.0;
    var su = vec4<f32>(0.0);
    var sua = 0.0;
    let y0 = 2 * i32(id.y);
    let x0 = 2 * i32(id.x);
    // Counted from a constant to a constant, as `pp_frame` is.
    for (var dy = 0; dy < 2; dy += 1) {
        let yy = y0 + dy;
        for (var dx = 0; dx < 2; dx += 1) {
            let xx = x0 + dx;
            if yy < h && xx < w {
                let at = vec2<i32>(xx, yy);
                sb += level_in(at, 0);
                sba += textureLoad(lvl_in, at, 4, 0).r;
                su += level_in(at, 5);
                sua += textureLoad(lvl_in, at, 9, 0).r;
            }
        }
    }
    store_level(vec2<i32>(id.xy), held(sb, sba), min(sba, 1.0), held(su, sua), min(sua, 1.0));
}

// The top level filled: its value over its weight.
@compute @workgroup_size(1)
fn pp_top() {
    let at = vec2<i32>(0, 0);
    for (var base = 0; base < 10; base += 5) {
        let a = textureLoad(lvl_rw, at, base + 4).r;
        for (var c = 0; c < 4; c += 1) {
            var v = 0.0;
            if a > 0.0 {
                v = textureLoad(lvl_rw, at, base + c).r / a;
            }
            textureStore(lvl_rw, at, base + c, vec4<f32>(v, 0.0, 0.0, 0.0));
        }
    }
}

// The coarser level's filled value at (x, y) of the finer, bilinearly:
// both pyramids' four channels, the background's then what the front
// hides. Halved by a product, exact as the reference's division by 2
// is, where WGSL lets a division be off by 2.5 ULP.
fn pull(x: i32, y: i32) -> array<vec4<f32>, 2> {
    let fw = i32(p.other.x);
    let fh = i32(p.other.y);
    let v = clamp((f32(y) + 0.5) * 0.5 - 0.5, 0.0, f32(fh - 1));
    let y0 = i32(v);
    let ty = v - f32(y0);
    let y1 = min(y0 + 1, fh - 1);
    let u = clamp((f32(x) + 0.5) * 0.5 - 0.5, 0.0, f32(fw - 1));
    let x0 = i32(u);
    let tx = u - f32(x0);
    let x1 = min(x0 + 1, fw - 1);
    var out: array<vec4<f32>, 2>;
    for (var k = 0; k < 2; k += 1) {
        let base = 5 * k;
        let a = level_in(vec2<i32>(x0, y0), base);
        let b = level_in(vec2<i32>(x1, y0), base);
        let c = level_in(vec2<i32>(x0, y1), base);
        let d = level_in(vec2<i32>(x1, y1), base);
        let top = a * (1.0 - tx) + b * tx;
        let bot = c * (1.0 - tx) + d * tx;
        out[k] = top * (1.0 - ty) + bot * ty;
    }
    return out;
}

// A level filled in place from the coarser one.
@compute @workgroup_size(16, 16)
fn pp_up(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    let coarse = pull(at.x, at.y);
    for (var k = 0; k < 2; k += 1) {
        let base = 5 * k;
        let a = textureLoad(lvl_rw, at, base + 4).r;
        for (var c = 0; c < 4; c += 1) {
            let v = textureLoad(lvl_rw, at, base + c).r + (1.0 - a) * coarse[k][c];
            textureStore(lvl_rw, at, base + c, vec4<f32>(v, 0.0, 0.0, 0.0));
        }
    }
}

// A value as a kept half float: held to the ceiling, not a number as 0,
// rounded to nearest.
fn half_of(v: f32) -> f32 {
    if is_finite(v) {
        return half_nearest(clamp(v, -p.consts.w, p.consts.w));
    }
    return 0.0;
}

// The frame's level: the background, its depth, and what the front
// hides, kept.
@compute @workgroup_size(16, 16)
fn pp_out(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.frame.x || id.y >= p.frame.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    let f = fill_at(at.x, at.y);
    let coarse = pull(at.x, at.y);
    let bg = f.bg + (1.0 - f.bg_weight) * coarse[0];
    let under = f.under + (1.0 - f.under_weight) * coarse[1];
    let depth = half_of(clamp(bg.w, bin(0), 0.0));
    textureStore(bg_out, at, vec4<f32>(half_of(bg.x), half_of(bg.y), half_of(bg.z), depth));
    textureStore(
        under_out,
        at,
        vec4<f32>(half_of(under.x), half_of(under.y), half_of(under.z), half_of(under.w)),
    );
}

// ---- The blur ----

fn bg_at(x: i32, y: i32) -> vec4<f32> {
    return textureLoad(bg_in, vec2<i32>(x, y), 0);
}

fn back_coc(x: i32, y: i32) -> f32 {
    return min(bg_at(x, y).w, bin(NEAREST_BACK));
}

var<workgroup> flag_bits: atomic<u32>;

// Which bins have anything in the window's rows: bit k for bin k.
@compute @workgroup_size(16, 16)
fn bin_flags(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let id = banded(gid);
    if li == 0u {
        atomicStore(&flag_bits, 0u);
    }
    workgroupBarrier();
    let y = p.ints3.y + i32(id.y);
    let x = i32(id.x);
    if x < i32(p.frame.x) && y < p.ints3.z {
        var bits = 0u;
        let back = back_coc(x, y);
        for (var k = 0; k <= NEAREST_BACK; k += 1) {
            if share(back, k) > 0.0 {
                bits |= 1u << u32(k);
            }
        }
        let c = coc_at(x, y);
        let front = parts(c).y;
        for (var k = FOCUS_BIN + 1; k < 12; k += 1) {
            if cover(c, k) * front > 0.0 {
                bits |= 1u << u32(k);
            }
        }
        if bits != 0u {
            atomicOr(&flag_bits, bits);
        }
    }
    workgroupBarrier();
    if li == 0u {
        let bits = atomicLoad(&flag_bits);
        if bits != 0u {
            atomicOr(&flags[0], bits);
        }
    }
}

fn crowd_at(x: i32, y: i32) -> f32 {
    if p.ints2.w == 0 {
        return 0.0;
    }
    return textureLoad(crowd_in, vec2<i32>(x, y - p.ints2.z), 0).r;
}

// A layer's premultiplied color and alpha at a pixel of the frame:
// Boost's lights, a bin of the background, or a bin of the front.
fn layer(x: i32, y: i32) -> vec4<f32> {
    let kind = p.ints.x;
    let k = p.ints.y;
    if kind == 0 {
        var color = bg_at(x, y).xyz;
        if coc_at(x, y) > 0.0 {
            color = pixel(x, y);
        }
        return vec4<f32>(knee(color, p.blur.y), 0.0, 0.0, 1.0);
    }
    if kind == 1 {
        let b = bg_at(x, y);
        let c = min(b.w, bin(NEAREST_BACK));
        let wt = share(c, k);
        let v = boosted(b.xyz, c, crowd_at(x, y));
        return vec4<f32>(wt * v.x, wt * v.y, wt * v.z, wt);
    }
    let c = coc_at(x, y);
    let wt = cover(c, k) * parts(c).y;
    let v = boosted(pixel(x, y), c, crowd_at(x, y));
    return vec4<f32>(wt * v.x, wt * v.y, wt * v.z, wt);
}

// A layer averaged down by the step in blocks aligned to the frame:
// the low grid's rows from `origin.x` on, all its columns.
@compute @workgroup_size(16, 16)
fn layer_low(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let s = p.ints.z;
    let fw = i32(p.frame.x);
    let fh = i32(p.frame.y);
    let tx = i32(id.x);
    let ty = p.origin.x + i32(id.y);
    var sum = vec4<f32>(0.0);
    var count = 0u;
    let y0 = ty * s;
    let y1 = min(y0 + s, fh);
    let x0 = tx * s;
    let x1 = min(x0 + s, fw);
    for (var y = y0; y < y1; y += 1) {
        for (var x = x0; x < x1; x += 1) {
            sum += layer(x, y);
            count += 1u;
        }
    }
    let k = 1.0 / f32(max(count, 1u));
    textureStore(low_out, vec2<i32>(id.xy), sum * k);
}

// Each low row's running sums from the start of each block of the
// extended columns (from ax0, mirrored past the edge): one invocation a
// block.
@compute @workgroup_size(64)
fn row_sums(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    let blocks = p.plane.x / u32(SPAN_BLOCK);
    if id.x >= blocks || id.y >= p.plane.y {
        return;
    }
    let j = i32(id.y);
    let first = i32(id.x) * SPAN_BLOCK;
    let lw = i32(p.other.x);
    let ax0 = p.ints2.x;
    var run = vec4<f32>(0.0);
    for (var i = first; i < first + SPAN_BLOCK; i += 1) {
        run += textureLoad(low_in, vec2<i32>(mirror(ax0 + i, lw), j), 0);
        textureStore(sums_out, vec2<i32>(i, j), run);
    }
}

fn sums_at(col: i32, row: i32) -> vec4<f32> {
    return textureLoad(sums_in, vec2<i32>(col - p.ints2.x, row), 0);
}

// The sum of a low row's texels from `from` to `to` (extended columns),
// from its running sums.
fn span(row: i32, first: i32, last: i32) -> vec4<f32> {
    var total = vec4<f32>(0.0);
    var a = first;
    loop {
        if a > last {
            break;
        }
        let end = min((div_floor(a, SPAN_BLOCK) + 1) * SPAN_BLOCK - 1, last);
        let hi = sums_at(end, row);
        var lo = vec4<f32>(0.0);
        if a - div_floor(a, SPAN_BLOCK) * SPAN_BLOCK != 0 {
            lo = sums_at(a - 1, row);
        }
        total += hi - lo;
        a = end + 1;
    }
    return total;
}

// The disc gathered at each blurred texel, rows `by0` on.
@compute @workgroup_size(16, 16)
fn gather(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let lw = i32(p.other.x);
    let lh = i32(p.other.y);
    let gy0 = p.origin.y;
    let tx = i32(id.x);
    let ty = p.ints2.y + i32(id.y);
    var sum = vec4<f32>(0.0);
    let rows = p.ints3.x;
    for (var r = 0; r < rows; r += 1) {
        let row = taps[r];
        let gy = mirror(ty + row.x, lh) - gy0;
        if row.y >= 0 {
            sum += span(gy, tx - row.y, tx + row.y);
        }
        for (var t = row.z; t < row.z + row.w; t += 1) {
            let tap = taps[t];
            let wt = bitcast<f32>(tap.y);
            let v = textureLoad(low_in, vec2<i32>(mirror(tx + tap.x, lw), gy), 0);
            sum += wt * v;
        }
    }
    textureStore(blurred_out, vec2<i32>(id.xy), sum * p.blur.z);
}

struct Tap {
    at: i32,
    weight: f32,
}

// The reference's `up_tap`: the texel the bilinear reads for pixel t on
// a grid of n, found in integers, and the next one's weight in units of
// `p.grid.x`. Never the device's division, which may land just under a
// whole number and read the texel before, outside a strip's window.
fn up_tap(t: i32, n: i32) -> Tap {
    let s = p.ints.z;
    let k = 2 * t + 1 - s;
    if k < 0 {
        return Tap(0, 0.0);
    }
    let i = k / (2 * s);
    if i + 1 >= n {
        return Tap(max(n - 1, 0), 0.0);
    }
    return Tap(i, f32(k - i * 2 * s) * p.grid.x);
}

// The blurred grid brought up bilinearly at (x, y) of the frame.
fn up(x: i32, y: i32) -> vec4<f32> {
    let lw = i32(p.other.x);
    let lh = i32(p.other.y);
    let by0 = p.ints2.y;
    let ry = up_tap(y, lh);
    let y0 = ry.at;
    let ty = ry.weight;
    let y1 = min(y0 + 1, lh - 1);
    let rx = up_tap(x, lw);
    let x0 = rx.at;
    let tx = rx.weight;
    let x1 = min(x0 + 1, lw - 1);
    let a = textureLoad(blurred_in, vec2<i32>(x0, y0 - by0), 0);
    let b = textureLoad(blurred_in, vec2<i32>(x1, y0 - by0), 0);
    let c = textureLoad(blurred_in, vec2<i32>(x0, y1 - by0), 0);
    let d = textureLoad(blurred_in, vec2<i32>(x1, y1 - by0), 0);
    let top = a * (1.0 - tx) + b * tx;
    let bot = c * (1.0 - tx) + d * tx;
    return top * (1.0 - ty) + bot * ty;
}

fn acc_at(at: vec2<i32>) -> vec4<f32> {
    return vec4<f32>(
        textureLoad(acc_rw, at, 0).r,
        textureLoad(acc_rw, at, 1).r,
        textureLoad(acc_rw, at, 2).r,
        textureLoad(acc_rw, at, 3).r,
    );
}

fn acc_store(at: vec2<i32>, v: vec4<f32>) {
    for (var c = 0; c < 4; c += 1) {
        textureStore(acc_rw, at, c, vec4<f32>(v[c], 0.0, 0.0, 0.0));
    }
}

fn lay_over(at: vec2<i32>, o: vec4<f32>) {
    let u = acc_at(at);
    let k = 1.0 - o.w;
    acc_store(at, o + k * u);
}

// A blurred layer, brought up, laid over the strip's accumulation.
@compute @workgroup_size(16, 16)
fn up_over(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    lay_over(at, up(at.x, p.origin.x + at.y));
}

// A layer too small to blur, laid over as it is.
@compute @workgroup_size(16, 16)
fn direct_over(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    lay_over(at, layer(at.x, p.origin.x + at.y));
}

// Boost's crowd: the blurred lights brought up.
@compute @workgroup_size(16, 16)
fn up_crowd(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    textureStore(crowd_rw, at, vec4<f32>(up(at.x, p.origin.x + at.y).x, 0.0, 0.0, 0.0));
}

// Boost's crowd where its disc is too small to blur: the lights.
@compute @workgroup_size(16, 16)
fn direct_crowd(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    textureStore(crowd_rw, at, vec4<f32>(layer(at.x, p.origin.x + at.y).x, 0.0, 0.0, 0.0));
}

// Rust's `f32::max(v, 0.0)`: a value that is not a number gives 0.
fn max0(v: f32) -> f32 {
    if is_nan(v) {
        return 0.0;
    }
    return max(v, 0.0);
}

// The subject over the blurred background: the picture with its
// background part traded for the blur; under the front, what the front
// hides over it.
@compute @workgroup_size(16, 16)
fn composite(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    let x = at.x;
    let y = p.origin.x + at.y;
    let o = acc_at(at);
    let pr = parts(coc_at(x, y));
    let a = pr.x;
    let bg = bg_at(x, y).xyz;
    var blurred = bg;
    if o.w > 1e-6 {
        blurred = vec3<f32>(o.x / o.w, o.y / o.w, o.z / o.w);
    }
    let me = raw_pixel(x, y);
    var v: vec3<f32>;
    if a >= 1.0 {
        v = me;
    } else if pr.z > 0.0 {
        let k = 1.0 - a;
        for (var c = 0; c < 3; c += 1) {
            v[c] = max0(me[c] + k * (blurred[c] - bg[c]));
        }
    } else {
        let u = textureLoad(under_in, vec2<i32>(x, y), 0);
        for (var c = 0; c < 3; c += 1) {
            v[c] = u[c] + (1.0 - u.w) * blurred[c];
        }
    }
    acc_store(at, vec4<f32>(v, 1.0));
}

// The strip's picture.
@compute @workgroup_size(16, 16)
fn write_out(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = banded(gid);
    if id.x >= p.plane.x || id.y >= p.plane.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    for (var c = 0; c < 3; c += 1) {
        textureStore(out_picture, at, c, vec4<f32>(textureLoad(acc_rw, at, c).r, 0.0, 0.0, 0.0));
    }
}
