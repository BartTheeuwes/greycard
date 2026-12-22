// The defringe on the GPU: `greycard_core::develop::defringe`, after
// RawTherapee's `PF_correct_RT` (Emil Martinec, Ingo Weyrich,
// GPL-3.0-or-later), in two kernels.
//
// `deviation` takes a 16 by 16 tile's chroma, Oklab's `a` and `b`, off
// the picture with its blur's reach around it, blurs it with the
// reference's separable Gaussian (the rows, then the columns, the
// edges clamped, the taps in the reference's order), and writes each
// pixel's squared chroma deviation from that mean and the hue
// windows' weight for the direction of it. Each workgroup also sums
// its deviations, for the frame's mean the CPU adds up in double.
//
// `apply`, given the threshold that mean sets, replaces the chroma of
// each pixel past it and inside a window with its neighborhood's
// average, weighted by one over each neighbor's deviation plus the
// mean, and writes a band of rows of the picture. A workgroup with a
// pixel to replace makes its windows' chroma once, into workgroup
// memory, for all of them to read. Each workgroup sums what the stats
// count. The planes it reads are the band's and the
// window's reach around it, made again by `deviation` for each band,
// so no plane is the frame's.
//
// The chroma is not kept as a plane: it is the picture's own, a
// matrix and a cube root away, and is made again where a kernel reads
// it, which spares the run two planes of the frame (360 MB at 45 MP).

struct Params {
    // The picture's size, the first row of this band, and the blur's
    // taps past the center.
    size: vec2<u32>,
    y0: u32,
    taps: u32,
    // The averaging window's half-width: it spans `2 * reach - 1`.
    reach: u32,
    // The deviation a pixel must beat, and the frame's mean deviation.
    threshold: f32,
    mean: f32,
    // Workgroups across, for where a workgroup's sums go.
    groups_x: u32,
    // The blur's kernel from the center out, up to sixteen taps.
    kernel: array<vec4<f32>, 4>,
    // The two hue windows: center, width, amount, all as given.
    purple: vec4<f32>,
    green: vec4<f32>,
    // The picture's row at the planes' first, what `deviation` writes
    // (the planes, `STORE`; the workgroups' sums, `SUMS`), and the
    // picture's row at the band's first, which `apply` writes from.
    plane_y0: u32,
    flags: u32,
    band_y0: u32,
    pad: u32,
}

// Oklab for the working space (`greycard_core::color::Oklab`), each
// matrix as rows.
struct Color {
    to_lms: array<vec4<f32>, 3>,
    from_lms: array<vec4<f32>, 3>,
    lms_to_lab: array<vec4<f32>, 3>,
    lab_to_lms: array<vec4<f32>, 3>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<uniform> color: Color;
@group(0) @binding(2) var src: texture_2d_array<f32>;
// Layer 0 the squared deviation, layer 1 the windows' weight, of a
// band of rows from `p.plane_y0`.
@group(0) @binding(3) var dev_out: texture_storage_2d_array<r32float, write>;
@group(0) @binding(4) var<storage, read_write> sums: array<f32>;
@group(0) @binding(5) var dev: texture_2d_array<f32>;
// One band of rows of the output, from `p.band_y0`; a dispatch draws
// rows of it from `p.y0`.
@group(0) @binding(6) var dst: texture_storage_2d<rgba32float, write>;

const TILE: u32 = 16u;
const STORE: u32 = 1u;
const SUMS: u32 = 2u;
const COUNT: u32 = 4u;
// The widest blur's reach: three sigmas at the largest radius, 5, on a
// frame of one pixel a photosite. A merge's wider blur is the CPU's.
const MAX_TAPS: u32 = 15u;
const SPAN: u32 = TILE + 2u * MAX_TAPS;
// The widest averaging window's half-width, at the same radius; the
// apply's tile is that window's reach around a tile.
const MAX_REACH: u32 = 11u;
const FULL_CIRCLE: f32 = 360.0;
const TO_DEGREES: f32 = 57.29577951308232;

// The tile's chroma, one channel at a time, and its rows blurred.
// Every element a kernel reads it wrote first, behind a barrier (see
// `plumbing::pipeline`).
var<workgroup> tile: array<f32, 2116>;
var<workgroup> rows: array<f32, 736>;
var<workgroup> totals: array<vec4<f32>, 256>;
// `apply`'s: the chroma of its tile with the averaging window's reach
// around it, 36 by 36 at the widest (`MAX_REACH`, which the host
// holds to), made once for the workgroup's windows to share, and
// whether any pixel of the workgroup is replaced. With `totals` that
// is 14.1 KB of the 16 KB every device gives.
var<workgroup> near_a: array<f32, 1296>;
var<workgroup> near_b: array<f32, 1296>;
var<workgroup> wanted: atomic<u32>;
var<workgroup> any_wanted: u32;

fn kernel_at(i: u32) -> f32 {
    return p.kernel[i / 4u][i % 4u];
}

fn pixel(x: i32, y: i32) -> vec3<f32> {
    let at = vec2<i32>(x, y);
    return vec3<f32>(
        textureLoad(src, at, 0, 0).x,
        textureLoad(src, at, 1, 0).x,
        textureLoad(src, at, 2, 0).x,
    );
}

// A matrix's rows on a color, each sum in the reference's order.
fn apply3(m: array<vec4<f32>, 3>, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        m[0].x * v.x + m[0].y * v.y + m[0].z * v.z,
        m[1].x * v.x + m[1].y * v.y + m[1].z * v.z,
        m[2].x * v.x + m[2].y * v.y + m[2].z * v.z,
    );
}

// The cube root keeping its sign: the power's estimate and a Newton
// step, as the dual's mask has it, and zero at zero, where the step
// would divide by nothing.
fn cbrt(v: f32) -> f32 {
    let a = abs(v);
    if a == 0.0 {
        return 0.0;
    }
    let r = pow(a, 1.0 / 3.0);
    let s = r - (r * r * r - a) / (3.0 * r * r);
    return select(s, -s, v < 0.0);
}

fn oklab(c: vec3<f32>) -> vec3<f32> {
    let lms = apply3(color.to_lms, c);
    return apply3(color.lms_to_lab, vec3<f32>(cbrt(lms.x), cbrt(lms.y), cbrt(lms.z)));
}

fn to_rgb(lab: vec3<f32>) -> vec3<f32> {
    let lms = apply3(color.lab_to_lms, lab);
    return apply3(color.from_lms, lms * lms * lms);
}

// `rem_euclid` on the circle.
fn around(x: f32) -> f32 {
    let r = x % FULL_CIRCLE;
    return select(r, r + FULL_CIRCLE, r < 0.0);
}

// `hue_of`: degrees in 0..360, 360 itself folded back to 0.
fn hue_of(a: f32, b: f32) -> f32 {
    let h = around(atan2(b, a) * TO_DEGREES);
    return select(h, 0.0, h >= FULL_CIRCLE);
}

fn hue_distance(x: f32, y: f32) -> f32 {
    let d = around(x - y);
    return min(d, FULL_CIRCLE - d);
}

fn smoothed(t: f32) -> f32 {
    let u = clamp(t, 0.0, 1.0);
    return u * u * (3.0 - 2.0 * u);
}

// `HueWindow::weight`.
fn window_weight(w: vec4<f32>, hue: f32) -> f32 {
    let amount = clamp(w.z, 0.0, 1.0);
    let width = clamp(w.y, 0.0, FULL_CIRCLE);
    if amount <= 0.0 || width <= 0.0 {
        return 0.0;
    }
    let half_width = width * 0.5;
    let falloff = min(width * 0.25, (FULL_CIRCLE - width) * 0.5);
    let d = hue_distance(hue, w.x);
    if d <= half_width - falloff {
        return amount;
    }
    if d >= half_width {
        return 0.0;
    }
    return amount * smoothed((half_width - d) / falloff);
}

// The sums of `totals` into its first slot. All 256 invocations call
// it, in uniform control flow.
fn total(li: u32) {
    for (var s = 128u; s > 0u; s = s / 2u) {
        if li < s {
            totals[li] = totals[li] + totals[li + s];
        }
        workgroupBarrier();
    }
}

// The pixel less its blurred self in one chroma channel, for the
// invocation at `lid` of the tile at `origin`. Every invocation of the
// workgroup calls it.
fn deviation_of(channel: u32, origin: vec2<i32>, lid: vec2<u32>, li: u32) -> f32 {
    let r = p.taps;
    let span = TILE + 2u * r;
    let last = vec2<i32>(p.size) - 1;
    for (var k = li; k < span * span; k += 256u) {
        let at = clamp(origin - i32(r) + vec2<i32>(i32(k % span), i32(k / span)), vec2<i32>(0), last);
        tile[k] = oklab(pixel(at.x, at.y))[channel];
    }
    workgroupBarrier();
    // The rows, each of the tile's `span` across its sixteen columns.
    for (var k = li; k < span * TILE; k += 256u) {
        let base = (k / TILE) * span + k % TILE + r;
        var acc = kernel_at(0u) * tile[base];
        for (var t = 1u; t <= r; t++) {
            acc += kernel_at(t) * (tile[base - t] + tile[base + t]);
        }
        rows[k] = acc;
    }
    workgroupBarrier();
    // The column through this invocation's pixel.
    let base = (lid.y + r) * TILE + lid.x;
    var acc = kernel_at(0u) * rows[base];
    for (var t = 1u; t <= r; t++) {
        acc += kernel_at(t) * (rows[base - t * TILE] + rows[base + t * TILE]);
    }
    let own = tile[(lid.y + r) * span + lid.x + r];
    // Before the next channel's load writes over the tile and the rows.
    workgroupBarrier();
    return own - acc;
}

@compute @workgroup_size(16, 16)
fn deviation(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let gy = p.y0 / TILE + wg.y;
    let origin = vec2<i32>(i32(wg.x * TILE), i32(gy * TILE));
    let da = deviation_of(1u, origin, lid.xy, li);
    let db = deviation_of(2u, origin, lid.xy, li);
    let at = origin + vec2<i32>(lid.xy);
    let inside = u32(at.x) < p.size.x && u32(at.y) < p.size.y;
    let d = da * da + db * db;
    let row = u32(at.y) - p.plane_y0;
    // Whether `apply` will replace this pixel, as it decides it.
    var replaced = 0.0;
    if inside && (p.flags & (STORE | COUNT)) != 0u {
        let hue = hue_of(da, db);
        let w = max(window_weight(p.purple, hue), window_weight(p.green, hue));
        if (p.flags & STORE) != 0u && row < textureDimensions(dev_out).y {
            let to = vec2<u32>(u32(at.x), row);
            textureStore(dev_out, to, 0, vec4<f32>(d, 0.0, 0.0, 0.0));
            textureStore(dev_out, to, 1, vec4<f32>(w, 0.0, 0.0, 0.0));
        }
        replaced = select(0.0, 1.0, d > p.threshold && w > 0.0);
    }
    totals[li] = vec4<f32>(select(0.0, d, inside), replaced, 0.0, 0.0);
    workgroupBarrier();
    total(li);
    if li == 0u && (p.flags & SUMS) != 0u {
        sums[gy * p.groups_x + wg.x] = totals[0].x;
    }
    if li == 0u && (p.flags & COUNT) != 0u {
        sums[gy * p.groups_x + wg.x] = totals[0].y;
    }
}

@compute @workgroup_size(16, 16)
fn apply(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let x = id.x;
    let y = p.y0 + id.y;
    let inside = x < p.size.x && y < p.size.y && y - p.band_y0 < textureDimensions(dst).y;
    if li == 0u {
        atomicStore(&wanted, 0u);
    }
    workgroupBarrier();
    // Past the threshold, moved, and the chroma before and after.
    var counted = vec4<f32>(0.0);
    var px = vec3<f32>(0.0);
    // The windows' weight of a pixel past the threshold, 0 otherwise.
    var g = 0.0;
    if inside {
        px = pixel(i32(x), i32(y));
        let d = textureLoad(dev, vec2<u32>(x, y - p.plane_y0), 0, 0).x;
        if d > p.threshold {
            counted.x = 1.0;
            g = textureLoad(dev, vec2<u32>(x, y - p.plane_y0), 1, 0).x;
            if g > 0.0 {
                atomicStore(&wanted, 1u);
            }
        }
    }
    workgroupBarrier();
    if li == 0u {
        any_wanted = atomicLoad(&wanted);
    }
    // The windows' chroma, made once for the workgroup where any pixel
    // of it is replaced, rather than a tap at a time by each replaced
    // pixel (441 at radius 5) while the rest of the workgroup waits.
    // Only what lies on the picture: the windows are held to it.
    let apron = p.reach - 1u;
    let span = TILE + 2u * apron;
    let corner = vec2<i32>(i32(wg.x * TILE), i32(p.y0 + wg.y * TILE)) - i32(apron);
    if workgroupUniformLoad(&any_wanted) != 0u {
        for (var k = li; k < span * span; k += 256u) {
            let at = corner + vec2<i32>(i32(k % span), i32(k / span));
            if all(at >= vec2<i32>(0)) && all(vec2<u32>(at) < p.size) {
                let lab = oklab(pixel(at.x, at.y));
                near_a[k] = lab.y;
                near_b[k] = lab.z;
            }
        }
        workgroupBarrier();
    }
    if inside && g > 0.0 {
        let top = y - min(y, apron);
        let bottom = min(y + p.reach, p.size.y);
        let left = x - min(x, apron);
        let right = min(x + p.reach, p.size.x);
        var atot = 0.0;
        var btot = 0.0;
        var norm = 0.0;
        for (var y1 = top; y1 < bottom; y1++) {
            let row = u32(i32(y1) - corner.y) * span;
            for (var x1 = left; x1 < right; x1++) {
                let w = 1.0 / (textureLoad(dev, vec2<u32>(x1, y1 - p.plane_y0), 0, 0).x + p.mean);
                let k = row + u32(i32(x1) - corner.x);
                atot += w * near_a[k];
                btot += w * near_b[k];
                norm += w;
            }
        }
        let lab = oklab(px);
        var na = atot / norm;
        var nb = btot / norm;
        if g < 1.0 {
            na = lab.y + g * (na - lab.y);
            nb = lab.z + g * (nb - lab.z);
        }
        counted.y = 1.0;
        counted.z = sqrt(lab.y * lab.y + lab.z * lab.z);
        counted.w = sqrt(na * na + nb * nb);
        px = to_rgb(vec3<f32>(lab.x, na, nb));
    }
    if inside {
        textureStore(dst, vec2<u32>(x, y - p.band_y0), vec4<f32>(px, 0.0));
    }
    totals[li] = counted;
    workgroupBarrier();
    total(li);
    if li == 0u {
        let at = (p.y0 / TILE + wg.y) * p.groups_x + wg.x;
        sums[at * 4u] = totals[0].x;
        sums[at * 4u + 1u] = totals[0].y;
        sums[at * 4u + 2u] = totals[0].z;
        sums[at * 4u + 3u] = totals[0].w;
    }
}
