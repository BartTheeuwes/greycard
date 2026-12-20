// Markesteijn's X-Trans demosaic on the GPU: the stages of
// `greycard_core::develop::xtrans`, ported from RawTherapee's
// `rtengine/xtrans_demosaic.cc` (GPL-3.0-or-later; Frank Markesteijn's
// algorithm from dcraw by Dave Coffin, adapted and optimized for
// RawTherapee by Ingo Weyrich). The algorithm, its constants and its
// tiles are theirs.
//
// The reference's tiles are kept: every buffer holds a block a tile, a
// batch of tiles in a row of them at a time (`z` the tile), and each
// kernel is one of the reference's loops with a thread a site, in its
// order of operations. No stage reads what the same stage writes, so
// the loops' order does not show. Every product and sum is pinned
// (`pin`), so no compiler fuses or reorders them, and the final mean
// divides as the CPU does, correctly rounded (`div_count`).

struct Params {
    size: vec2<u32>,
    // The batch's tile row and its first tile's index in that row.
    top: u32,
    first: u32,
    count: u32,
    // The frame row the band's first row holds.
    band_start: u32,
    ceiling: f32,
    // Four directions, or eight with three passes.
    ndir: u32,
    pass_index: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

const TS: u32 = 114u;
const TSH: u32 = 57u;
const PLANE: i32 = 12996;
const STEP: u32 = 98u;
// A tile's derivatives: a tile less five each side.
const DW: u32 = 104u;
const F32_MAX: f32 = 0x1.fffffep+127f;
// Where the geometry buffer keeps what.
const HEX_AT: u32 = 36u;
const SG_AT: u32 = 180u;
const SHIFT_AT: u32 = 182u;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var mosaic: texture_2d<f32>;
// The 6x6 colors, the 3x3 phase's hexagons as (row, column) steps, the
// solitary green's phase, and the rows with two greens.
@group(0) @binding(2) var<storage, read> geo: array<i32>;
// `ndir` planes a tile of interleaved RGB.
@group(0) @binding(3) var<storage, read_write> rgb: array<f32>;
// The bounds on green, one a pair of columns, as the reference keeps
// them.
@group(0) @binding(4) var<storage, read_write> gb: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read_write> drv: array<f32>;
@group(0) @binding(6) var<storage, read_write> homo: array<u32>;
// The batch's rows of the frame, interleaved RGB.
@group(0) @binding(7) var<storage, read_write> band: array<f32>;

// The value as it is, rounded to f32 where it stands: the uniform's
// top bit is always clear, but the compiler cannot know it, so it can
// neither fuse a multiply into the add that reads it nor reorder.
fn pin(v: f32) -> f32 {
    return bitcast<f32>(bitcast<u32>(v) ^ (params.size.x >> 31u));
}

struct Tile {
    z: u32,
    top: u32,
    left: u32,
    // Where its sites stop being read, in the frame.
    mrow: u32,
    mcol: u32,
}

fn tile(z: u32) -> Tile {
    let top = params.top;
    let left = 3u + (params.first + z) * STEP;
    return Tile(z, top, left, min(top + TS, params.size.y - 3u), min(left + TS, params.size.x - 3u));
}

fn fcol(row: u32, col: u32) -> u32 {
    return u32(geo[(row % 6u) * 6u + col % 6u]);
}

fn isgreen(row: u32, col: u32) -> bool {
    return geo[(row % 3u) * 6u + col % 3u] == 1;
}

fn right_shift(row: u32) -> bool {
    return geo[SHIFT_AT + row % 3u] != 0;
}

fn sgrow() -> u32 {
    return u32(geo[SG_AT]);
}

fn sgcol() -> u32 {
    return u32(geo[SG_AT + 1u]);
}

// Step `k` of the hexagon round a site of phase (`row`, `col`): rows,
// then columns.
fn hex(row: u32, col: u32, k: u32) -> vec2<i32> {
    let i = HEX_AT + (((row % 3u) * 3u + col % 3u) * 8u + k) * 2u;
    return vec2<i32>(geo[i], geo[i + 1u]);
}

// The step in a tile's pixels.
fn tstep(s: vec2<i32>) -> i32 {
    return s.y + s.x * i32(TS);
}

// The mosaic `k` steps of `s` from (`row`, `col`).
fn raw(row: u32, col: u32, s: vec2<i32>, k: i32) -> f32 {
    return textureLoad(mosaic, vec2<i32>(i32(col) + k * s.y, i32(row) + k * s.x), 0).x;
}

fn first_non_green(row: u32, start: u32, end: u32) -> u32 {
    var col = start;
    while col < end && isgreen(row, col) {
        col += 1u;
    }
    return col;
}

// A site's index in the tile's pixels, its direction not included.
fn px(t: Tile, row: u32, col: u32) -> i32 {
    return i32((row - t.top) * TS + (col - t.left));
}

// Channel `ch` of the site `rix` (its direction included) of the tile.
fn at(t: Tile, rix: i32, ch: u32) -> u32 {
    return (t.z * params.ndir * u32(PLANE) + u32(rix)) * 3u + ch;
}

fn gb_at(t: Tile, row: u32, col: u32) -> u32 {
    return t.z * TS * TSH + (row - t.top) * TSH + ((col - t.left) >> 1u);
}

fn lim(v: f32, b: vec2<f32>) -> f32 {
    return max(min(v, b.y), b.x);
}

// The planes a pass works on start here.
fn base() -> i32 {
    return select(0, 4 * PLANE, params.pass_index > 0u);
}

// The darkest and brightest of the hexagon of phase (`row`, `hcol`)
// round (`row`, `col`).
fn hex_bounds(row: u32, col: u32, hcol: u32) -> vec2<f32> {
    var lo = F32_MAX;
    var hi = 0.0;
    for (var k = 0u; k < 6u; k++) {
        let v = raw(row, col, hex(row, hcol, k), 1);
        lo = min(lo, v);
        hi = max(hi, v);
    }
    return vec2<f32>(lo, hi);
}

// The bounds on green, a thread a row, as the reference's loop writes
// them: a pair of neighboring sites shares the first one's, and a slot
// keeps the last written of its two columns.
@compute @workgroup_size(64)
fn bounds(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let row = t.top + id.x;
    if id.x >= TS || row >= t.mrow {
        return;
    }
    let leftstart = first_non_green(row, t.left, t.mcol);
    if right_shift(row) {
        for (var col = leftstart; col < t.mcol; col += 3u) {
            gb[gb_at(t, row, col)] = hex_bounds(row, col, leftstart);
        }
        return;
    }
    var col = leftstart;
    if (fcol(row, leftstart + 1u) & 1u) == 1u {
        gb[gb_at(t, row, col)] = hex_bounds(row, col, col);
        col += 2u;
    }
    let hcol = col;
    while col + 1u < t.mcol {
        let b = hex_bounds(row, col, hcol);
        gb[gb_at(t, row, col)] = b;
        gb[gb_at(t, row, col + 1u)] = b;
        col += 3u;
    }
    if col < t.mcol {
        gb[gb_at(t, row, col)] = hex_bounds(row, col, hcol);
    }
}

// The mosaic into the first four directions, zero past it.
@compute @workgroup_size(16, 16)
fn fill(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= TS || id.y >= TS {
        return;
    }
    let t = tile(id.z);
    let row = t.top + id.y;
    let col = t.left + id.x;
    var v = vec3<f32>(0.0);
    if row < t.mrow && col < t.mcol {
        // The site's channel by a select, not `v[c]`: FXC cannot index a
        // vector to write it outside a counted loop (issue 600).
        let c = vec3<u32>(min(fcol(row, col), 2u));
        let site = textureLoad(mosaic, vec2<u32>(col, row), 0).x;
        v = select(v, vec3<f32>(site), c == vec3<u32>(0u, 1u, 2u));
    }
    let p = i32(id.y * TS + id.x);
    for (var d = 0; d < 4; d++) {
        let rix = d * PLANE + p;
        for (var c = 0u; c < 3u; c++) {
            rgb[at(t, rix, c)] = v[c];
        }
    }
}

// Green horizontally, vertically and along both diagonals.
@compute @workgroup_size(16, 16)
fn green(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let row = t.top + id.y;
    let col = t.left + id.x;
    if id.x >= TS || id.y >= TS || row >= t.mrow || col >= t.mcol || isgreen(row, col) {
        return;
    }
    let h0 = hex(row, col, 0u);
    let h1 = hex(row, col, 1u);
    let h2 = hex(row, col, 2u);
    let h3 = hex(row, col, 3u);
    let p0 = raw(row, col, h0, 0);
    var color: array<f32, 4>;
    color[0] = pin(pin(0.6796875 * pin(raw(row, col, h1, 1) + raw(row, col, h0, 1)))
        - pin(0.1796875 * pin(raw(row, col, h1, 2) + raw(row, col, h0, 2))));
    color[1] = pin(pin(pin(0.87109375 * raw(row, col, h3, 1)) + pin(raw(row, col, h2, 1) * 0.12890625))
        + pin(0.359375 * pin(p0 - raw(row, col, h2, -1))));
    for (var c = 0u; c < 2u; c++) {
        let h = hex(row, col, 4u + c);
        color[2u + c] = pin(pin(pin(0.640625 * raw(row, col, h, 1)) + pin(0.359375 * raw(row, col, h, -2)))
            + pin(0.12890625 * pin(pin(pin(2.0 * p0) - raw(row, col, h, 3)) - raw(row, col, h, -3))));
    }
    let b = gb[gb_at(t, row, col)];
    let p = px(t, row, col);
    let flip = select(1u, 0u, right_shift(row));
    for (var c = 0u; c < 4u; c++) {
        rgb[at(t, i32(c ^ flip) * PLANE + p, 1u)] = lim(color[c], b);
    }
}

// The second set of four directions starts as the first.
@compute @workgroup_size(16, 16)
fn copy(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= TS || id.y >= TS {
        return;
    }
    let t = tile(id.z);
    let p = i32(id.y * TS + id.x);
    for (var d = 0; d < 4; d++) {
        for (var c = 0u; c < 3u; c++) {
            rgb[at(t, (d + 4) * PLANE + p, c)] = rgb[at(t, d * PLANE + p, c)];
        }
    }
}

// Green again, from the interpolated values of closer sites.
@compute @workgroup_size(16, 16)
fn refine(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let row = t.top + id.y;
    let col = t.left + id.x;
    if id.x >= TS || id.y >= TS || row < t.top + 2u || row + 2u >= t.mrow
        || col < t.left + 2u || col + 2u >= t.mcol || isgreen(row, col) {
        return;
    }
    let f = fcol(row, col);
    let b = gb[gb_at(t, row, col)];
    let flip = select(1u, 0u, right_shift(row));
    for (var d = 3u; d < 6u; d++) {
        let rix = base() + i32((d - 2u) ^ flip) * PLANE + px(t, row, col);
        let hx = tstep(hex(row, col, d));
        let val = pin(pin(0.33333333 * pin(pin(rgb[at(t, rix - 2 * hx, 1u)]
            + pin(2.0 * pin(rgb[at(t, rix + hx, 1u)] - rgb[at(t, rix + hx, f)])))
            - rgb[at(t, rix - 2 * hx, f)])) + rgb[at(t, rix, f)]);
        rgb[at(t, rix, 1u)] = lim(val, b);
    }
}

// Red and blue at the solitary green sites.
@compute @workgroup_size(16, 16)
fn solitary(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let row = t.top + id.y;
    let col = t.left + id.x;
    let rowstart = (t.top - sgrow() + 4u) / 3u * 3u + sgrow();
    let colstart = (t.left - sgcol() + 4u) / 3u * 3u + sgcol();
    if id.x >= TS || id.y >= TS || row < rowstart || row + 2u >= t.mrow || (row - rowstart) % 3u != 0u
        || col < colstart || col + 2u >= t.mcol || (col - colstart) % 3u != 0u {
        return;
    }
    var h = fcol(row, colstart + 1u) ^ ((((col - colstart) / 3u) & 1u) * 2u);
    var rix = base() + px(t, row, col);
    var i = 1;
    // Three rows of six as one array, row h at 6h: FXC cannot index an array
    // in an array to write it (issue 600).
    var color: array<f32, 18>;
    var diff: array<f32, 6>;
    for (var d = 0u; d < 6u; d++) {
        diff[d] = 0.0;
        for (var c = 0u; c < 2u; c++) {
            let o = i << c;
            let g = pin(pin(pin(2.0 * rgb[at(t, rix, 1u)]) - rgb[at(t, rix + o, 1u)]) - rgb[at(t, rix - o, 1u)]);
            color[h * 6u + d] = pin(pin(g + rgb[at(t, rix + o, h)]) + rgb[at(t, rix - o, h)]);
            if d > 1u {
                let e = pin(pin(pin(rgb[at(t, rix + o, 1u)] - rgb[at(t, rix - o, 1u)]) - rgb[at(t, rix + o, h)])
                    + rgb[at(t, rix - o, h)]);
                diff[d] = pin(diff[d] + pin(pin(e * e) + pin(g * g)));
            }
            h ^= 2u;
        }
        if d > 2u && (d & 1u) == 1u && diff[d - 1u] < diff[d] {
            for (var c = 0u; c < 2u; c++) {
                color[c * 12u + d] = color[c * 12u + d - 1u];
            }
        }
        if (d & 1u) == 1u || d < 2u {
            for (var c = 0u; c < 2u; c++) {
                rgb[at(t, rix, c * 2u)] = pin(0.5 * color[c * 12u + d]);
            }
            rix += PLANE;
        }
        i ^= i32(TS) ^ 1;
        h ^= 2u;
    }
}

// Red at blue sites and blue at red.
@compute @workgroup_size(16, 16)
fn cross(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let row = t.top + id.y;
    let col = t.left + id.x;
    if id.x >= TS || id.y >= TS || row < t.top + 3u || row + 3u >= t.mrow
        || col < t.left + 3u || col + 3u >= t.mcol || isgreen(row, col) {
        return;
    }
    let f = 2u - fcol(row, col);
    let c = select(1, i32(TS), (row - sgrow()) % 3u != 0u);
    let h = 3 * (c ^ i32(TS) ^ 1);
    var rix = base() + px(t, row, col);
    for (var d = 0; d < 4; d++) {
        let g = rgb[at(t, rix, 1u)];
        var i = c;
        if !(d > 1 || ((d ^ c) & 1) != 0) {
            let across = pin(abs(g - rgb[at(t, rix + c, 1u)]) + abs(g - rgb[at(t, rix - c, 1u)]));
            let along = pin(2.0 * pin(abs(g - rgb[at(t, rix + h, 1u)]) + abs(g - rgb[at(t, rix - h, 1u)])));
            if !(across < along) {
                i = h;
            }
        }
        rgb[at(t, rix, f)] = pin(g + pin(0.5 * pin(pin(pin(rgb[at(t, rix + i, f)] + rgb[at(t, rix - i, f)])
            - rgb[at(t, rix + i, 1u)]) - rgb[at(t, rix - i, 1u)])));
        rix += PLANE;
    }
}

// Red and blue in the 2x2 blocks of green.
@compute @workgroup_size(16, 16)
fn pairs(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let row = t.top + id.y;
    let col = t.left + id.x;
    if id.x >= TS || id.y >= TS || row < t.top + 2u || row + 2u >= t.mrow || (row - sgrow()) % 3u == 0u
        || col < t.left + 2u || col + 2u >= t.mcol || (col - sgcol()) % 3u == 0u {
        return;
    }
    var rix = base() + px(t, row, col);
    for (var d = 0u; d < params.ndir; d += 2u) {
        let h0 = tstep(hex(row, col, d));
        let h1 = tstep(hex(row, col, d + 1u));
        if h0 + h1 != 0 {
            let g = pin(pin(pin(3.0 * rgb[at(t, rix, 1u)]) - pin(2.0 * rgb[at(t, rix + h0, 1u)]))
                - rgb[at(t, rix + h1, 1u)]);
            for (var c = 0u; c < 3u; c += 2u) {
                rgb[at(t, rix, c)] = pin(pin(pin(g + pin(2.0 * rgb[at(t, rix + h0, c)])) + rgb[at(t, rix + h1, c)])
                    * 0.33333333);
            }
        } else {
            let g = pin(pin(pin(2.0 * rgb[at(t, rix, 1u)]) - rgb[at(t, rix + h0, 1u)]) - rgb[at(t, rix + h1, 1u)]);
            for (var c = 0u; c < 3u; c += 2u) {
                rgb[at(t, rix, c)] = pin(pin(pin(g + rgb[at(t, rix + h0, c)]) + rgb[at(t, rix + h1, c)]) * 0.5);
            }
        }
        rix += PLANE;
    }
}

// A site of direction `d` in YPbPr (ITU-R BT.2020).
fn ypbpr(t: Tile, d: u32, y: u32, x: u32) -> vec3<f32> {
    let rix = i32(d) * PLANE + i32(y * TS + x);
    let r = rgb[at(t, rix, 0u)];
    let g = rgb[at(t, rix, 1u)];
    let b = rgb[at(t, rix, 2u)];
    let luma = pin(pin(pin(0.2627 * r) + pin(0.6780 * g)) + pin(0.0593 * b));
    return vec3<f32>(luma, pin(pin(b - luma) * 0.56433), pin(pin(r - luma) * 0.67815));
}

fn second(v: f32, after: f32, before: f32) -> f32 {
    let s = pin(pin(pin(2.0 * v) - after) - before);
    return pin(s * s);
}

// Each direction's second derivative along itself.
@compute @workgroup_size(16, 16)
fn derivative(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let y = id.y;
    let x = id.x;
    if y < 5u || x < 5u || y + 5u >= t.mrow - t.top || x + 5u >= t.mcol - t.left {
        return;
    }
    for (var d = 0u; d < params.ndir; d++) {
        var step = vec2<i32>(0, 1);
        switch d & 3u {
            case 1u: { step = vec2<i32>(1, 0); }
            case 2u: { step = vec2<i32>(1, 1); }
            case 3u: { step = vec2<i32>(1, -1); }
            default: {}
        }
        let v = ypbpr(t, d, y, x);
        let after = ypbpr(t, d, u32(i32(y) + step.x), u32(i32(x) + step.y));
        let before = ypbpr(t, d, u32(i32(y) - step.x), u32(i32(x) - step.y));
        let sum = pin(pin(second(v.x, after.x, before.x) + second(v.y, after.y, before.y))
            + second(v.z, after.z, before.z));
        drv[((t.z * params.ndir + d) * DW + (y - 5u)) * DW + (x - 5u)] = sum;
    }
}

fn drv_at(t: Tile, d: u32, y: u32, x: u32) -> f32 {
    return drv[((t.z * params.ndir + d) * DW + (y - 5u)) * DW + (x - 5u)];
}

// How many of the 3x3 round a site are within eight times the least
// derivative of any direction there; zero where the reference leaves
// its zeroed map.
@compute @workgroup_size(16, 16)
fn homogeneity(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= TS || id.y >= TS {
        return;
    }
    let t = tile(id.z);
    let y = id.y;
    let x = id.x;
    let inside = y >= 6u && x >= 6u && y + 6u < t.mrow - t.top && x + 6u < t.mcol - t.left;
    var tr = F32_MAX;
    if inside {
        for (var d = 0u; d < params.ndir; d++) {
            tr = min(tr, drv_at(t, d, y, x));
        }
        tr *= 8.0;
    }
    for (var d = 0u; d < params.ndir; d++) {
        var count = 0u;
        if inside {
            // Counted from constants: FXC takes an unsigned loop from
            // `y - 1u` to `y + 1u` for one of no iterations (X3557) and
            // drops it (issue 600).
            for (var r = 0u; r < 3u; r++) {
                let row = y + r - 1u;
                for (var c = 0u; c < 3u; c++) {
                    let col = x + c - 1u;
                    count += select(0u, 1u, drv_at(t, d, row, col) <= tr);
                }
            }
        }
        homo[(t.z * params.ndir + d) * u32(PLANE) + y * TS + x] = count;
    }
}

// `a / n` for a count `n` of one to eight, rounded to nearest even as
// the CPU's division rounds it: a GPU's division need not be. The
// quotient of the significand is taken in integers.
fn div_count(a: f32, n: u32) -> f32 {
    let bits = bitcast<u32>(a);
    let e = (bits >> 23u) & 0xffu;
    if n == 1u || e < 16u || e == 255u {
        // Zero, or a quotient too near the subnormals: no real
        // picture's mean.
        return a / f32(n);
    }
    let num = ((bits & 0x7fffffu) | 0x800000u) << 8u;
    let q = num / n;
    let r = num % n;
    let s = firstLeadingBit(q) - 23u;
    var kept = q >> s;
    let rest = q & ((1u << s) - 1u);
    let half = 1u << (s - 1u);
    if rest > half || (rest == half && (r != 0u || (kept & 1u) == 1u)) {
        kept += 1u;
    }
    var exp = e - 8u + s;
    if kept == 0x1000000u {
        kept >>= 1u;
        exp += 1u;
    }
    return bitcast<f32>((bits & 0x80000000u) | (exp << 23u) | (kept & 0x7fffffu));
}

// The mean of the most homogeneous directions, from the 5x5 sums of
// their maps, into the band.
@compute @workgroup_size(16, 16)
fn output(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = tile(id.z);
    let y = id.y;
    let x = id.x;
    var mrow = t.mrow - t.top;
    var mcol = t.mcol - t.left;
    if params.size.y - t.top < TS + 4u {
        mrow = params.size.y - t.top + 2u;
    }
    if params.size.x - t.left < TS + 4u {
        mcol = params.size.x - t.left + 2u;
    }
    if y < min(t.top, 8u) || y + 8u >= mrow || x < min(t.left, 8u) || x + 8u >= mcol {
        return;
    }
    let ndir = params.ndir;
    var hm: array<u32, 8>;
    var most = 0u;
    for (var d = 0u; d < ndir; d++) {
        var sum = 0u;
        let plane = (t.z * ndir + d) * u32(PLANE);
        // Counted from constants, as in `homogeneity` (issue 600).
        for (var r = 0u; r < 5u; r++) {
            let row = plane + (y + r - 2u) * TS;
            for (var c = 0u; c < 5u; c++) {
                sum += homo[row + x + c - 2u];
            }
        }
        hm[d] = sum;
        most = max(most, sum);
    }
    most -= most >> 3u;
    for (var d = 4u; d < ndir; d++) {
        if hm[d - 4u] < hm[d] {
            hm[d - 4u] = 0u;
        } else if hm[d - 4u] > hm[d] {
            hm[d] = 0u;
        }
    }
    var avg = vec3<f32>(0.0);
    var n = 0u;
    for (var d = 0u; d < ndir; d++) {
        if hm[d] >= most {
            let rix = i32(d) * PLANE + i32(y * TS + x);
            // Built whole, no component written by index: FXC writes
            // one only by unrolling every loop around it, and it cannot
            // unroll this one to `ndir` (X3511, issue 600).
            avg = vec3<f32>(
                pin(avg.x + rgb[at(t, rix, 0u)]),
                pin(avg.y + rgb[at(t, rix, 1u)]),
                pin(avg.z + rgb[at(t, rix, 2u)]),
            );
            n += 1u;
        }
    }
    let o = ((t.top + y - params.band_start) * params.size.x + t.left + x) * 3u;
    for (var c = 0u; c < 3u; c++) {
        band[o + c] = clamp(max(div_count(avg[c], n), 0.0), 0.0, params.ceiling);
    }
}
