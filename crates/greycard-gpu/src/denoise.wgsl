// The profiled denoise on the GPU: greycard_core::develop::denoise and
// greycard_core::develop::nlm, ported from darktable's
// src/iop/denoiseprofile.c, src/common/eaw.c and
// src/common/nlmeans_core.c (copyright 2011-2024 darktable developers:
// the wavelet path by Johannes Hanika, the profiled transform and the
// patch scattering by Rawfiner, the sliding patch comparison by Ralph
// Giles; GPL-3.0-or-later). The transform, the means' weights, the
// guarded à trous blur, the variance pyramid and the BayesShrink are
// the reference's arithmetic; the reference's tiling, its running sums
// and its threading are its own and not here.
//
// A picture is three planes of an R32Float array texture, a layer a
// channel. Every kernel takes a pixel a thread but the means' and the
// pyramid's, which take a tile a workgroup. A kernel works the frame's
// rows `rows`; the pictures it reads and writes may be bands of the
// frame, whose first rows are the frame's `src_y0` and `dst_y0`, and
// the sums a band whose rows are `acc_rows`. Rows are the frame's
// throughout, so a band's every value is the whole frame's.

struct Params {
    size: vec2<u32>,
    mode: u32,
    mult: u32,
    vst_a: vec4<f32>,
    vst_s0: vec4<f32>,
    gain: vec4<f32>,
    noise: f32,
    floor: f32,
    inv_sigma2: f32,
    norm: f32,
    center: f32,
    search: u32,
    radius: u32,
    tile: u32,
    tiles: vec2<u32>,
    grid_base: u32,
    first: u32,
    rows: vec2<u32>,
    src_y0: u32,
    dst_y0: u32,
    acc_rows: vec2<u32>,
    vst_k: vec4<f32>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var src: texture_2d_array<f32>;
@group(0) @binding(2) var dst: texture_storage_2d_array<r32float, write>;
@group(0) @binding(3) var acc: texture_storage_2d_array<r32float, read_write>;
@group(0) @binding(4) var<storage, read> grids: array<f32>;
@group(0) @binding(5) var<storage, read_write> grids_out: array<f32>;

const FILTER = array<f32, 5>(1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0);
const SQRT3: f32 = 1.7320508075688772;
const SQRT2: f32 = 1.4142135623730951;
const SQRT6: f32 = 2.449489742783178;
const SQRT_3_2: f32 = 1.2247448713915890;
const LN_2: f32 = 0.6931471805599453;
// The guard's floor: denoise.rs's FLOOR.
const GUARD_FLOOR: f32 = 60.0;
// How near the unbiased inverse's pole, as a share of `a`, it gives way
// to the algebraic one, a stop against an infinity or a NaN: the
// reference's `POLE_REACH`.
const POLE_REACH: f32 = 1.0 / 1024.0;

// The reference's weight, exp2(-max(0, e)), by its polynomial: the
// nearest integer of the exponent rounds half to even, as the
// reference's magic sum does.
fn weight(e: f32) -> f32 {
    let x = clamp(-e, -126.0, 0.0);
    let n = round(x);
    let f = x - n;
    let scale = bitcast<f32>(u32(i32(n) + 127) << 23u);
    let f2 = f * f;
    let a = 1.0 + LN_2 * f;
    let b = 0.24022648 + 0.055503324 * f;
    let c = 0.009618438 + 0.0013398867 * f;
    return scale * (a + f2 * b + (f2 * f2) * (c + 0.0001535333 * f2));
}

fn forward(c: u32, x: f32) -> f32 {
    let a = p.vst_a[c];
    let s0 = p.vst_s0[c];
    return 2.0 * x / (sqrt(max(a * x + s0 * s0, 0.0)) + s0);
}

fn inverse_clean(c: u32, d: f32) -> f32 {
    let a = p.vst_a[c];
    return a * d * d / 4.0 + d * p.vst_s0[c];
}

fn inverse(c: u32, d: f32) -> f32 {
    let a = p.vst_a[c];
    let s0 = p.vst_s0[c];
    let below = a * d + 2.0 * s0;
    // At or just short of the pole the algebraic inverse, as
    // `Vst::inverse` takes it: a stop against the series' cube
    // overflowing to an infinity or a NaN. Past the reach the series is
    // as it was, large near the pole.
    if below <= a * POLE_REACH {
        return inverse_clean(c, d);
    }
    // The series for samples that kept `k` of the variance through the
    // demosaic, as `Vst::inverse` writes it.
    let k = p.vst_k[c];
    let r = a / below * sqrt(k);
    let ka = k * a;
    return a * d * d / 4.0 + d * s0 + ka / 4.0
        + ka * (0.25 * SQRT_3_2 * r - 11.0 / 8.0 * r * r + 5.0 / 8.0 * SQRT_3_2 * r * r * r);
}

fn to_yuv(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        (v.x + v.y + v.z) / SQRT3,
        (v.x - v.z) / SQRT2,
        (v.x - 2.0 * v.y + v.z) / SQRT6,
    );
}

fn from_yuv(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        v.x / SQRT3 + v.y / SQRT2 + v.z / SQRT6,
        v.x / SQRT3 - 2.0 * v.z / SQRT6,
        v.x / SQRT3 - v.y / SQRT2 + v.z / SQRT6,
    );
}

// The pixel of the frame at `at` in the picture read, and in the
// picture written.
fn load3(at: vec2<i32>) -> vec3<f32> {
    let here = vec2<i32>(at.x, at.y - i32(p.src_y0));
    return vec3<f32>(
        textureLoad(src, here, 0, 0).x,
        textureLoad(src, here, 1, 0).x,
        textureLoad(src, here, 2, 0).x,
    );
}

fn store3(at: vec2<i32>, v: vec3<f32>) {
    let here = vec2<i32>(at.x, at.y - i32(p.dst_y0));
    textureStore(dst, here, 0, vec4<f32>(v.x, 0.0, 0.0, 0.0));
    textureStore(dst, here, 1, vec4<f32>(v.y, 0.0, 0.0, 0.0));
    textureStore(dst, here, 2, vec4<f32>(v.z, 0.0, 0.0, 0.0));
}

// The sums' place for the frame's pixel `at`.
fn in_acc(at: vec2<i32>) -> vec2<i32> {
    return vec2<i32>(at.x, at.y - i32(p.acc_rows.x));
}

fn unstabilized(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(inverse(0u, v.x), inverse(1u, v.y), inverse(2u, v.z));
}

// ---- The non-local means ----
//
// A workgroup is a tile of 16 by 16 output pixels. The transformed
// picture under the tile and the search's and patch's reach either side
// is loaded once; then for each pair of opposite offsets of the window
// the squared differences of the tile, the tile moved back by the
// offset, and their patch margin are made once into workgroup memory,
// and each pixel's two patch sums are read from there. The reach either
// side, search plus patch radius, is at most HALO, so a pair's map is
// at most 16 + HALO + the patch radius wide, under 32.

const MT: u32 = 16u;
const HALO: i32 = 8;
const SIDE: u32 = 32u;
const PLANE: u32 = 1024u;

var<workgroup> stab: array<f32, 3072>;
var<workgroup> dmap: array<f32, 1024>;

// The weight of the patch whose corner is `at` in the pair's map, `mw`
// wide: its sum taken column by column, as the reference sums it, its
// center's difference added at the center weight.
fn pair_weight(at: u32, mw: u32, span: i32, r: i32) -> f32 {
    if r == 1 {
        return pair_weight_3(at, mw);
    }
    var hs = 0.0;
    for (var i = 0; i < span; i++) {
        var v = 0.0;
        for (var j = 0; j < span; j++) {
            v += dmap[at + u32(j) * mw + u32(i)];
        }
        hs += v;
    }
    let dc0 = dmap[at + u32(r) * mw + u32(r)];
    return weight((hs + p.center * dc0) * p.norm - 2.0);
}

// The automatic patch, radius one, unrolled: the loop's sums written in
// its order, each column's from the top and the columns from the left.
// The compiler may still round them otherwise, so the answer's last
// bits can differ from the loop's.
fn pair_weight_3(at: u32, mw: u32) -> f32 {
    let a1 = at + mw;
    let a2 = a1 + mw;
    let v0 = dmap[at] + dmap[a1] + dmap[a2];
    let dc0 = dmap[a1 + 1u];
    let v1 = dmap[at + 1u] + dc0 + dmap[a2 + 1u];
    let v2 = dmap[at + 2u] + dmap[a1 + 2u] + dmap[a2 + 2u];
    let hs = v0 + v1 + v2;
    return weight((hs + p.center * dc0) * p.norm - 2.0);
}

@compute @workgroup_size(16, 16)
fn means(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) l: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let w = i32(p.size.x);
    let h = i32(p.size.y);
    let ox = i32(wg.x * MT) - HALO;
    let oy = i32(p.rows.x + wg.y * MT) - HALO;
    for (var k = li; k < PLANE; k += 256u) {
        let x = clamp(ox + i32(k % SIDE), 0, w - 1);
        let y = clamp(oy + i32(k / SIDE), 0, h - 1) - i32(p.src_y0);
        for (var c = 0u; c < 3u; c++) {
            stab[c * PLANE + k] = forward(c, textureLoad(src, vec2<i32>(x, y), c, 0).x);
        }
    }
    workgroupBarrier();

    let r = i32(p.radius);
    let s = i32(p.search);
    let px = ox + HALO + i32(l.x);
    let py = oy + HALO + i32(l.y);
    let inside = px < w && py < i32(p.rows.y);
    let me = u32(HALO + i32(l.y)) * SIDE + u32(HALO + i32(l.x));
    // The zero offset: the pixel its own partner at a weight of one.
    var sum = vec3<f32>(stab[me], stab[PLANE + me], stab[2u * PLANE + me]);
    var wsum = 1.0;
    // The offsets in pairs, `d` and `-d`, as the reference takes them
    // (nlm.rs's `accumulate`): the pair `(q, q + d)` weighs the same
    // whichever is the center, so the map of `d`'s differences is `-d`'s
    // moved by `d`, and the weight `-d` gives a pixel `p` is the one `d`
    // gives `p - d`. The map is made once a pair, over the tile and the
    // tile moved back by `d` with their patch margin, and each pixel
    // reads both of its weights from it: half the maps and half the
    // barriers of an offset at a time. `d` walks the offsets before the
    // zero one in the window's order; `-d` is the rest.
    let span = 2 * r + 1;
    for (var dr = -s; dr <= 0; dr++) {
        for (var dc = -s; dc <= s; dc++) {
            if dr == 0 && dc >= 0 {
                break;
            }
            // The map's corner and size in the tile's own coordinates,
            // where the tile's pixels are 0 to 15: the tile and the tile
            // moved back by the offset, and the patch margin round both.
            let mx = min(0, -dc) - r;
            let my = min(0, -dr) - r;
            let mw = u32(16 + abs(dc) + 2 * r);
            let mh = u32(16 + abs(dr) + 2 * r);
            // Squared differences where both pixels of a pair are in the
            // picture; zero elsewhere, as the reference's sums take the
            // outside. The map's entries in order, 256 at a time: walked a
            // column and a row 16 apart, a map a few wider than 16 each
            // way left more than half the threads idle.
            for (var k = li; k < mw * mh; k += 256u) {
                let j = k / mw;
                let i = k - j * mw;
                let tx = HALO + mx + i32(i);
                let ty = HALO + my + i32(j);
                let qx = ox + tx;
                let qy = oy + ty;
                var d = 0.0;
                if qx >= 0 && qx < w && qy >= 0 && qy < h && qx + dc >= 0 && qx + dc < w
                    && qy + dr >= 0 && qy + dr < h {
                    let a = u32(ty) * SIDE + u32(tx);
                    let b = u32(ty + dr) * SIDE + u32(tx + dc);
                    let e0 = stab[a] - stab[b];
                    d = e0 * e0;
                    let e1 = stab[PLANE + a] - stab[PLANE + b];
                    d += e1 * e1;
                    let e2 = stab[2u * PLANE + a] - stab[2u * PLANE + b];
                    d += e2 * e2;
                }
                dmap[k] = d;
            }
            workgroupBarrier();
            if inside {
                // `d`: the patch round this pixel, its partner `d` on.
                let qx = px + dc;
                let qy = py + dr;
                if qx >= 0 && qx < w && qy >= 0 && qy < h {
                    let at = u32(i32(l.y) - my - r) * mw + u32(i32(l.x) - mx - r);
                    let wt = pair_weight(at, mw, span, r);
                    let q = u32(i32(me) + dr * i32(SIDE) + dc);
                    sum += wt * vec3<f32>(stab[q], stab[PLANE + q], stab[2u * PLANE + q]);
                    wsum += wt;
                }
                // `-d`: the patch round the pixel `d` back, its partner.
                let bx = px - dc;
                let by = py - dr;
                if bx >= 0 && bx < w && by >= 0 && by < h {
                    let at = u32(i32(l.y) - dr - my - r) * mw + u32(i32(l.x) - dc - mx - r);
                    let wt = pair_weight(at, mw, span, r);
                    let q = u32(i32(me) - dr * i32(SIDE) - dc);
                    sum += wt * vec3<f32>(stab[q], stab[PLANE + q], stab[2u * PLANE + q]);
                    wsum += wt;
                }
            }
            workgroupBarrier();
        }
    }
    if !inside {
        return;
    }
    let v = sum / wsum;
    // Mode 1: the wavelets follow, in luma and chroma; mode 0: the
    // answer, out of the stabilized space.
    if p.mode == 1u {
        store3(vec2<i32>(px, py), to_yuv(v));
    } else {
        store3(vec2<i32>(px, py), unstabilized(v));
    }
}

// Into the stabilized space without the means: mode 1 rotated to luma
// and chroma for the wavelets, mode 2 straight back out, as the
// reference does where neither the means nor the wavelets run.
@compute @workgroup_size(16, 16)
fn stabilize(@builtin(global_invocation_id) id: vec3<u32>) {
    let y = p.rows.x + id.y;
    if id.x >= p.size.x || y >= p.rows.y {
        return;
    }
    let at = vec2<i32>(i32(id.x), i32(y));
    let v = load3(at);
    let s = vec3<f32>(forward(0u, v.x), forward(1u, v.y), forward(2u, v.z));
    if p.mode == 1u {
        store3(at, to_yuv(s));
    } else {
        store3(at, unstabilized(s));
    }
}

// ---- The variance pyramid ----
//
// A workgroup is a tile of the level: each pixel's detail against the
// level's 5-tap blur, squared, summed over the tile into its mean, and
// the blur taken every other pixel into the next level.

var<workgroup> red: array<vec4<f32>, 64>;

@compute @workgroup_size(8, 8)
fn pyramid(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) l: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let w = i32(p.size.x);
    let h = i32(p.size.y);
    let ty = p.rows.x / 8u + wg.y;
    let x = i32(wg.x * 8u + l.x);
    let y = i32(ty * 8u + l.y);
    var v = vec4<f32>(0.0);
    if x < w && y < h {
        var blur = vec3<f32>(0.0);
        for (var c = 0u; c < 3u; c++) {
            var s = 0.0;
            for (var j = 0; j < 5; j++) {
                let yy = clamp(y + j - 2, 0, h - 1);
                var hs = 0.0;
                for (var i = 0; i < 5; i++) {
                    let xx = clamp(x + i - 2, 0, w - 1);
                    hs += FILTER[i] * textureLoad(src, vec2<i32>(xx, yy), c, 0).x;
                }
                s += FILTER[j] * hs;
            }
            blur[c] = s;
            let d = textureLoad(src, vec2<i32>(x, y), c, 0).x - s;
            v[c] = d * d;
        }
        v.w = 1.0;
        if p.mode == 1u && x % 2 == 0 && y % 2 == 0 {
            store3(vec2<i32>(x / 2, y / 2), blur);
        }
    }
    red[li] = v;
    workgroupBarrier();
    for (var half = 32u; half > 0u; half >>= 1u) {
        if li < half {
            red[li] += red[li + half];
        }
        workgroupBarrier();
    }
    if li == 0u {
        let t = red[0];
        let at = p.grid_base + (ty * p.tiles.x + wg.x) * 3u;
        grids_out[at] = t.x / t.w;
        grids_out[at + 1u] = t.y / t.w;
        grids_out[at + 2u] = t.z / t.w;
    }
}

// ---- One à trous scale ----
//
// The guarded 5x5 blur at spacing `mult` into the next scale's planes,
// and the detail it leaves soft-thresholded into the sums. The first
// scale writes the sums rather than adding to them.

fn grid(tx: u32, ty: u32, c: u32) -> f32 {
    return grids[p.grid_base + (ty * p.tiles.x + tx) * 3u + c];
}

@compute @workgroup_size(16, 16)
fn atrous(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = i32(p.size.x);
    let h = i32(p.size.y);
    if id.x >= p.size.x || p.rows.x + id.y >= p.rows.y {
        return;
    }
    let x = i32(id.x);
    let y = i32(p.rows.x + id.y);
    let m = i32(p.mult);
    let c0 = load3(vec2<i32>(x, y));
    var sum = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var jj = 0; jj < 5; jj++) {
        let yy = clamp(y + m * (jj - 2), 0, h - 1);
        for (var ii = 0; ii < 5; ii++) {
            let xx = clamp(x + m * (ii - 2), 0, w - 1);
            let q = load3(vec2<i32>(xx, yy));
            let e0 = c0.x - q.x;
            var dist = e0 * e0;
            let e1 = c0.y - q.y;
            dist += e1 * e1;
            let e2 = c0.z - q.z;
            dist += e2 * e2;
            let e = min(dist * p.inv_sigma2 - 9.0, GUARD_FLOOR);
            let wt = FILTER[jj] * FILTER[ii] * weight(e);
            wsum += wt;
            sum += wt * q;
        }
    }
    let coarse = sum / wsum;
    store3(vec2<i32>(x, y), coarse);
    // Only the band's own rows are summed: the others are its reach.
    if u32(y) < p.acc_rows.x || u32(y) >= p.acc_rows.y {
        return;
    }

    // The band's variance here, between the tile centers.
    let tile = f32(p.tile);
    let fy = max((f32(y) + 0.5) / tile - 0.5, 0.0);
    let ty = min(u32(fy), p.tiles.y - 1u);
    let ty1 = min(ty + 1u, p.tiles.y - 1u);
    let ay = min(fy - f32(ty), 1.0);
    let fx = max((f32(x) + 0.5) / tile - 0.5, 0.0);
    let tx = min(u32(fx), p.tiles.x - 1u);
    let tx1 = min(tx + 1u, p.tiles.x - 1u);
    let ax = min(fx - f32(tx), 1.0);
    let at = in_acc(vec2<i32>(x, y));
    for (var c = 0u; c < 3u; c++) {
        let v00 = grid(tx, ty, c);
        let v10 = grid(tx1, ty, c);
        let v01 = grid(tx, ty1, c);
        let v11 = grid(tx1, ty1, c);
        let top = v00 + (v10 - v00) * ax;
        let bottom = v01 + (v11 - v01) * ax;
        let variance = top + (bottom - top) * ay;
        let std_x = sqrt(max(variance - p.floor, 1e-12));
        let t = p.gain[c] * p.noise / std_x;
        let d = c0[c] - coarse[c];
        var a = max(d - t, 0.0) + min(d + t, 0.0);
        if p.first == 0u {
            a = textureLoad(acc, at, c).x + a;
        }
        textureStore(acc, at, c, vec4<f32>(a, 0.0, 0.0, 0.0));
    }
}

// The residue and the detail summed, rotated back, and out of the
// stabilized space.
@compute @workgroup_size(16, 16)
fn finish(@builtin(global_invocation_id) id: vec3<u32>) {
    let y = p.rows.x + id.y;
    if id.x >= p.size.x || y >= p.rows.y {
        return;
    }
    let at = vec2<i32>(i32(id.x), i32(y));
    let sums = in_acc(at);
    let detail = vec3<f32>(
        textureLoad(acc, sums, 0).x,
        textureLoad(acc, sums, 1).x,
        textureLoad(acc, sums, 2).x,
    );
    store3(at, unstabilized(from_yuv(load3(at) + detail)));
}
