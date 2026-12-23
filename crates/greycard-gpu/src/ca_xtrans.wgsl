// The lateral chromatic aberration correction on an X-Trans mosaic:
// the data-parallel stages of greycard-core's `develop::ca_xtrans`, the
// reference here. That carries RawTherapee's `rtengine/CA_correct_RT.cc`
// (copyright 2008-2010 Emil Martinec; 2018 Ingo Weyrich for the
// iterated correction and the color-shift avoidance; GPL-3.0-or-later)
// to X-Trans; the tiles, the votes, the fit, the resample's guards and
// the color-shift avoidance are theirs, how X-Trans reaches them is
// the reference's.
//
// Here: green at every site and the stand-in Bayer mosaic the votes are
// cast on (the votes themselves are `ca.wgsl`'s, on that mosaic), the
// resample of red and blue by the fitted shifts, and the color-shift
// avoidance's factors on 3x3 cells and their multiply (the blur
// between is `ca.wgsl`'s). What needs double precision or a decision
// is the reference's own code on the CPU, uploaded: the interpolation
// table, the fit, and each tile's reads of the color difference with
// the reads that replace them by the frame's edge. Every expression
// takes the reference's operations in the reference's order.

struct Params {
    // The mosaic's size.
    size: vec2<u32>,
    // Tiles across and down.
    tiles: vec2<u32>,
    // The color-shift factors' 3x3 cells across and down.
    cells: vec2<u32>,
    // The width of the edge band whose sites have reads of their own.
    reach: u32,
    pad0: u32,
    // The guards' floor under green's change, squared: `a * level + b`
    // (the reference's `Floor`).
    floor: vec2<f32>,
    pad1: vec2<u32>,
    // The color (0 red, 1 green, 2 blue) at each site of the 6x6
    // period, row-major, four to a vector.
    colors: array<vec4<u32>, 9>,
}

// A weighted read of the mosaic: a row offset, a column offset and a
// weight.
struct Tap {
    dy: i32,
    dx: i32,
    w: f32,
}

// One estimate of a color at a site of the period: the reference's
// `sites::interpolation` taps.
struct Interp {
    n: u32,
    taps: array<Tap, 16>,
}

// One read of the color difference: the reference's `Read`. An entry
// of the edge band whose `n` is all ones keeps its tile's read.
struct Read {
    n: u32,
    taps: array<Tap, 12>,
}

@group(0) @binding(0) var<uniform> p: Params;
// The mosaic as uploaded, for the color-shift avoidance.
@group(0) @binding(1) var original: texture_2d<f32>;
// The mosaic a pass reads: the upload, or the last pass's result.
@group(0) @binding(2) var cur: texture_2d<f32>;
// The pass's result (first the stand-in mosaic, then the resample);
// in the avoidance, the mosaic it multiplies.
@group(0) @binding(3) var next: texture_storage_2d<r32float, read_write>;
// Green at every site.
@group(0) @binding(4) var green: texture_storage_2d<r32float, read_write>;
// The color-shift factors, red and blue, a 3x3 cell each.
@group(0) @binding(5) var factor_r: texture_storage_2d<r32float, read_write>;
@group(0) @binding(6) var factor_b: texture_storage_2d<r32float, read_write>;
// The estimates, `[(row % 6) * 6 + col % 6][color]`.
@group(0) @binding(10) var<storage, read> interp: array<Interp>;
// Per tile, its fitted shift: red's (vertical, horizontal), blue's.
@group(0) @binding(11) var<storage, read> shifts: array<vec4<f32>>;
// Per tile, a read for each site of the period.
@group(0) @binding(12) var<storage, read> reads: array<Read>;
// Per site of the edge band, the read it takes in its tile's place.
@group(0) @binding(13) var<storage, read> band: array<Read>;

const STEP: u32 = 112u;
const EPS: f32 = 1.0e-5;
const KEEP: u32 = 0xffffffffu;

fn width() -> i32 {
    return i32(p.size.x);
}

fn height() -> i32 {
    return i32(p.size.y);
}

// 0 red, 1 green, 2 blue at a position in the frame.
fn color_at(y: i32, x: i32) -> u32 {
    let k = u32(y % 6) * 6u + u32(x % 6);
    return p.colors[k / 4u][k % 4u];
}

fn cfa(y: i32, x: i32) -> f32 {
    return textureLoad(cur, vec2<i32>(x, y), 0).r;
}

fn gr(y: i32, x: i32) -> f32 {
    return textureLoad(green, vec2<i32>(x, y)).r;
}

// The reference's `edge_mean` for color `c`: the site's own sample,
// else the mean of the color's sites in the 3x3, else in the 5x5, else
// zero; the mean as the first site's sample and the mean of the
// differences from it, so that equal samples read back exactly
// whatever the division's rounding.
fn edge_mean(y: i32, x: i32, c: u32) -> f32 {
    if color_at(y, x) == c {
        return cfa(y, x);
    }
    let w = width();
    let h = height();
    for (var radius = 1; radius <= 2; radius++) {
        var anchor = 0.0;
        var sum = 0.0;
        var count = 0u;
        for (var ny = max(y - radius, 0); ny <= min(y + radius, h - 1); ny++) {
            for (var nx = max(x - radius, 0); nx <= min(x + radius, w - 1); nx++) {
                if (ny == y && nx == x) || color_at(ny, nx) != c {
                    continue;
                }
                let s = cfa(ny, nx);
                if count == 0u {
                    anchor = s;
                }
                sum += s - anchor;
                count++;
            }
        }
        if count > 0u {
            return anchor + sum / f32(count);
        }
    }
    return 0.0;
}

// The reference's `estimate`: color `c` at a site by its taps, from the
// first tap's sample and the weighted differences from it, so that a
// flat field reads back exactly whatever the rounding; or by the
// edge's mean within two sites of an edge.
fn estimate(y: i32, x: i32, c: u32) -> f32 {
    if y < 2 || x < 2 || y + 2 >= height() || x + 2 >= width() {
        return edge_mean(y, x, c);
    }
    let e = (u32(y % 6) * 6u + u32(x % 6)) * 3u + c;
    let n = interp[e].n;
    if n == 0u {
        return 0.0;
    }
    let first = interp[e].taps[0];
    let anchor = cfa(y + first.dy, x + first.dx);
    var s = 0.0;
    for (var i = 0u; i < n; i++) {
        let t = interp[e].taps[i];
        s += t.w * (cfa(y + t.dy, x + t.dx) - anchor);
    }
    return anchor + s;
}

// Green at every site.
@compute @workgroup_size(16, 16, 1)
fn green_plane(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    let v = estimate(i32(gid.y), i32(gid.x), 1u);
    textureStore(green, vec2<i32>(gid.xy), vec4<f32>(v, 0.0, 0.0, 0.0));
}

// The stand-in Bayer mosaic, RGGB from the origin: green where RGGB has
// it, else the RGGB color's estimate.
@compute @workgroup_size(16, 16, 1)
fn standin(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    let y = i32(gid.y);
    let x = i32(gid.x);
    let parity = (gid.y & 1u) * 2u + (gid.x & 1u);
    var v: f32;
    if parity == 0u {
        v = estimate(y, x, 0u);
    } else if parity == 3u {
        v = estimate(y, x, 2u);
    } else {
        v = gr(y, x);
    }
    textureStore(next, vec2<i32>(gid.xy), vec4<f32>(v, 0.0, 0.0, 0.0));
}

// The reference's `green_at`: green between sites, bilinear, the point
// held inside the frame.
fn green_at(yf: f32, xf: f32) -> f32 {
    let w = width();
    let h = height();
    let y = clamp(yf, 0.0, f32(h - 1));
    let x = clamp(xf, 0.0, f32(w - 1));
    let y0 = i32(floor(y));
    let x0 = i32(floor(x));
    let y1 = min(y0 + 1, h - 1);
    let x1 = min(x0 + 1, w - 1);
    let fy = y - f32(y0);
    let fx = x - f32(x0);
    let top = gr(y0, x0) + fx * (gr(y0, x1) - gr(y0, x0));
    let bottom = gr(y1, x0) + fx * (gr(y1, x1) - gr(y1, x0));
    return top + fy * (bottom - top);
}

// The tile a position is in.
fn tile_of(y: i32, x: i32) -> u32 {
    return (u32(y) / STEP) * p.tiles.x + u32(x) / STEP;
}

// A red or blue site's green at the point its light came from, by its
// own tile's shift.
fn shifted_green(y: i32, x: i32) -> f32 {
    let s = shifts[tile_of(y, x)];
    var shift = s.xy;
    if color_at(y, x) == 2u {
        shift = s.zw;
    }
    return green_at(f32(y) + shift.x, f32(x) + shift.y);
}

// The index of a site of the edge band: the top rows, the bottom rows,
// then the left and right columns of the rows between.
fn band_index(y: i32, x: i32) -> u32 {
    let r = i32(p.reach);
    let w = width();
    let h = height();
    if y < r {
        return u32(y * w + x);
    }
    if y >= h - r {
        return u32((r + y - (h - r)) * w + x);
    }
    var k = x;
    if x >= r {
        k = r + x - (w - r);
    }
    return u32(2 * r * w + (y - r) * 2 * r + k);
}

// The reference's resample at every site: red and blue by the color
// differences their read takes round the point their light came from,
// with the reference's guards, the first widened and the overshoot's
// narrowed by how much green changes there, kept at or above zero;
// green carried.
@compute @workgroup_size(16, 16, 1)
fn correct(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    let w = width();
    let h = height();
    let y = i32(gid.y);
    let x = i32(gid.x);
    let at = vec2<i32>(gid.xy);
    let here = cfa(y, x);
    if color_at(y, x) == 1u {
        textureStore(next, at, vec4<f32>(here, 0.0, 0.0, 0.0));
        return;
    }
    var rd = reads[tile_of(y, x) * 36u + u32(y % 6) * 6u + u32(x % 6)];
    let r = i32(p.reach);
    if y < r || x < r || y >= h - r || x >= w - r {
        let edge = band[band_index(y, x)];
        if edge.n != KEEP {
            rd = edge;
        }
    }
    // (weight, color difference, green there) of each site of the read
    // inside the frame.
    var tw: array<f32, 12>;
    var td: array<f32, 12>;
    var tg: array<f32, 12>;
    var n = 0u;
    for (var i = 0u; i < rd.n; i++) {
        let t = rd.taps[i];
        let jy = y + t.dy;
        let jx = x + t.dx;
        if jy < 0 || jx < 0 || jy >= h || jx >= w {
            continue;
        }
        let gs = shifted_green(jy, jx);
        tw[n] = t.w;
        td[n] = gs - cfa(jy, jx);
        tg[n] = gs;
        n++;
    }
    var total = 0.0;
    for (var i = 0u; i < n; i++) {
        total += tw[i];
    }
    var v = here;
    if total > 0.5 {
        let g0 = gr(y, x);
        let old = g0 - here;
        var num = 0.0;
        for (var i = 0u; i < n; i++) {
            num += tw[i] * td[i];
        }
        var intv = num / total;
        // How much green changes between here and the shifted points,
        // by the read's positive part: a correction is also taken where
        // it grows the color difference by less than that.
        var change = 0.0;
        var weight = 0.0;
        for (var i = 0u; i < n; i++) {
            let pw = max(tw[i], 0.0);
            change += pw * abs(g0 - tg[i]);
            weight += pw;
        }
        // Less what noise alone reads there: on flat green the guards
        // are the reference's, however noisy it is.
        let quiet = sqrt(max(p.floor.x * max(g0, 0.0) + p.floor.y, 0.0));
        change = max(change / max(weight, 1e-12) - quiet, 0.0);
        let rbint = g0 - intv;
        if abs(rbint - here) < 0.25 * (rbint + here) {
            v = toward(here, rbint, taken(old, intv, change));
        } else {
            // Weight by how far green at the shifted points is from
            // green here.
            var wnum = 0.0;
            var wden = 0.0;
            for (var i = 0u; i < n; i++) {
                let pw = max(tw[i], 0.0) / (EPS + abs(g0 - tg[i]));
                wnum += pw * td[i];
                wden += pw;
            }
            intv = wnum / wden;
            v = toward(here, g0 - intv, taken(old, intv, change));
        }
        // Overshot the correction by more than green changes there:
        // desaturate instead, over the same ramp.
        v = toward(v, g0 - 0.5 * (old + intv), desaturated(old, intv, change));
    }
    textureStore(next, at, vec4<f32>(max(v, 0.0), 0.0, 0.0, 0.0));
}

// How much of a correction the resample takes: all where it lessens
// the color difference, or grows it by less than green changes there,
// none from twice that, a ramp between (the reference's `taken`).
fn taken(old: f32, intv: f32, change: f32) -> f32 {
    let grows = abs(intv) - abs(old);
    if grows < change {
        return 1.0;
    }
    return clamp((2.0 * change - grows) / max(change, 1e-12), 0.0, 1.0);
}

// How far the resample desaturates an overshoot: none where the color
// difference keeps its sign or crosses zero by no more than green
// changes there, all from twice that, a ramp between (`desaturated`).
fn desaturated(old: f32, intv: f32, change: f32) -> f32 {
    if old * intv >= 0.0 {
        return 0.0;
    }
    return clamp((abs(intv) - change) / max(change, 1e-12), 0.0, 1.0);
}

// `start` moved `share` of the way to `end`, each exactly at the ends
// (the reference's `toward`).
fn toward(start: f32, end: f32, share: f32) -> f32 {
    if share >= 1.0 {
        return end;
    }
    if share <= 0.0 {
        return start;
    }
    return start + share * (end - start);
}

// The reference's `shift_factor`: the old value over the new, within
// a stop either way, or one where either is too small to say.
fn shift_factor(old: f32, now: f32) -> f32 {
    let tiny = 1.0 / 65535.0;
    if now <= tiny || old <= tiny {
        return 1.0;
    }
    return clamp(old / now, 0.5, 2.0);
}

// The color-shift factors, a 3x3 cell each: the mean of the cell's red
// sites' factors and of its blue sites', one where it has none, the
// sites taken row by row as the reference takes them.
@compute @workgroup_size(16, 16, 1)
fn factors(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.cells.x || gid.y >= p.cells.y {
        return;
    }
    var sum = vec2<f32>(0.0, 0.0);
    var count = vec2<u32>(0u, 0u);
    let y0 = i32(gid.y) * 3;
    let x0 = i32(gid.x) * 3;
    // Counted from a constant to a constant, for FXC (see fxc.rs).
    for (var dy = 0; dy < 3; dy++) {
        let y = y0 + dy;
        for (var dx = 0; dx < 3; dx++) {
            let x = x0 + dx;
            if y >= height() || x >= width() {
                continue;
            }
            let color = color_at(y, x);
            if color == 1u {
                continue;
            }
            let at = vec2<i32>(x, y);
            let f = shift_factor(textureLoad(original, at, 0).r, textureLoad(next, at).r);
            if color == 0u {
                sum.x += f;
                count.x++;
            } else {
                sum.y += f;
                count.y++;
            }
        }
    }
    var fr = 1.0;
    var fb = 1.0;
    if count.x > 0u {
        fr = sum.x / f32(count.x);
    }
    if count.y > 0u {
        fb = sum.y / f32(count.y);
    }
    let at = vec2<i32>(gid.xy);
    textureStore(factor_r, at, vec4<f32>(fr, 0.0, 0.0, 0.0));
    textureStore(factor_b, at, vec4<f32>(fb, 0.0, 0.0, 0.0));
}

// The corrected mosaic's red and blue sites multiplied by their cell's
// blurred factor.
@compute @workgroup_size(16, 16, 1)
fn apply_factors(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= p.size.x || gid.y >= p.size.y {
        return;
    }
    let y = i32(gid.y);
    let x = i32(gid.x);
    let color = color_at(y, x);
    if color == 1u {
        return;
    }
    let at = vec2<i32>(x, y);
    let cell = vec2<i32>(x / 3, y / 3);
    var f: f32;
    if color == 0u {
        f = textureLoad(factor_r, cell).r;
    } else {
        f = textureLoad(factor_b, cell).r;
    }
    let v = textureLoad(next, at).r * f;
    textureStore(next, at, vec4<f32>(v, 0.0, 0.0, 0.0));
}
