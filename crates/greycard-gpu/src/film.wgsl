// The film's per-pixel model on the GPU: a scene color exposed on the
// film, developed with its couplers, printed (or not) and scanned into
// the output, through the very tables greycard-film's
// `Model::render` reads on `Path::Folded` (its `baked` module). Each
// stage is a function of its own, so the spatial passes can come
// between them later.
//
// Ported, by way of greycard-film, from spektrafilm
// (https://github.com/andreavolpato/spektrafilm),
// `src/spektrafilm/runtime/stages/filming.py`, `printing.py`, and
// `scanning.py`, and `utils/fast_interp_lut.py` and `fast_interp.py`,
// copyright 2026 Andrea Volpato, GPL-3.0-or-later.

struct Params {
    // x: the chromaticity table's side; y: the flags; z, w: the
    // enlarger's and the scanner's points an axis.
    shape: vec4<u32>,
    // The input's RGB to XYZ, by rows.
    input: array<vec4<f32>, 3>,
    // The couplers' matrix, by donor layer.
    coupler: array<vec4<f32>, 3>,
    // The plain curves' most density, which a positive's silver counts
    // down from.
    dmax: vec4<f32>,
    // Amplitude-matched Langmuir saturation knee and reference point
    // (donor-side for negatives, receiver-side for positives).
    langmuir_k: vec4<f32>,
    langmuir_ref: vec4<f32>,
    // log10 of: x the film's gain, y the print's mid-grey factor, z the
    // print exposure.
    logs: vec4<f32>,
    // Each table's least input and points per unit of it.
    enl_min: vec4<f32>,
    enl_scale: vec4<f32>,
    scan_min: vec4<f32>,
    scan_scale: vec4<f32>,
    // Where each curve starts in `curves` and its points: by set (0 the
    // film's plain curves, 1 its curves before the couplers, 2 the
    // paper's), then by channel.
    curve_at: array<vec4<u32>, 3>,
    curve_len: array<vec4<u32>, 3>,
    // A band of the dispatch's rows (pace.rs): x its first invocation
    // row.
    band: vec4<u32>,
}

const COUPLERS: u32 = 1u;
const POSITIVE: u32 = 2u;
const PRINTED: u32 = 4u;
const SHAPED: u32 = 8u;
const LANGMUIR: u32 = 16u;

// log10(1e-10): the log of no light.
const LOG_FLOOR: f32 = -10.0;
const LOG10_2: f32 = 0.30102999566;
const LOG2_10: f32 = 3.32192809489;
// greycard-film's `SCENE_LIMIT`.
const SCENE_LIMIT: f32 = 1e30;

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var pic: texture_2d_array<f32>;
@group(0) @binding(2) var out: texture_storage_2d_array<r32float, write>;
@group(0) @binding(3) var tc: texture_2d<f32>;
// A table's nodes: its values and its slopes along each axis, four
// slabs of n deep; and its cells' least and most corners, two slabs of
// n - 1 deep.
@group(0) @binding(4) var enl_nodes: texture_3d<f32>;
@group(0) @binding(5) var enl_cells: texture_3d<f32>;
@group(0) @binding(6) var scan_nodes: texture_3d<f32>;
@group(0) @binding(7) var scan_cells: texture_3d<f32>;
// Every curve's points, log exposure and density.
@group(0) @binding(8) var<storage, read> curves: array<vec2<f32>>;

fn log10(v: f32) -> f32 {
    return log2(v) * LOG10_2;
}

// `pixel::scene_entry`: a NaN anywhere is a black pixel; an infinity,
// or anything past it, the limit. Read from the bits, which a compiler
// may not assume away as it may a NaN.
fn scene_entry(rgb: vec3<f32>) -> vec3<f32> {
    let bits = bitcast<vec3<u32>>(rgb);
    let magnitude = bits & vec3<u32>(0x7fffffffu);
    if any(magnitude > vec3<u32>(0x7f800000u)) {
        return vec3<f32>(0.0);
    }
    let limit = bitcast<vec3<f32>>((bits & vec3<u32>(0x80000000u)) | vec3<u32>(bitcast<u32>(SCENE_LIMIT)));
    return select(rgb, limit, magnitude >= vec3<u32>(bitcast<u32>(SCENE_LIMIT)));
}

// A coordinate's cell and its fraction, the last cell's far edge the
// cell before it at 1 (`upsample::base_fraction`).
struct Cell {
    i: u32,
    t: f32,
}

// A NaN coordinate reads cell 0 here, where `Lut3::eval` gives NaN;
// and `log_exposure` and `log_floor` give the floor for a NaN, where
// `log10_floor` passes it on. Neither is reachable: `scene_entry`
// takes a NaN anywhere in the pixel as black before any of them.
fn cell_of(coord: f32, n: u32) -> Cell {
    let top = f32(n - 1u);
    let c = select(0.0, min(coord, top), coord > 0.0);
    if c >= top {
        return Cell(n - 2u, 1.0);
    }
    let b = floor(c);
    return Cell(u32(b), c - b);
}

// The Mitchell-Netravali cubic, B = C = 1/3.
fn mitchell(t: f32) -> f32 {
    let x = abs(t);
    let x2 = x * x;
    let x3 = x2 * x;
    if x < 1.0 {
        return (7.0 * x3 - 12.0 * x2 + 16.0 / 3.0) / 6.0;
    }
    if x < 2.0 {
        return (-7.0 / 3.0 * x3 + 12.0 * x2 - 20.0 * x + 32.0 / 3.0) / 6.0;
    }
    return 0.0;
}

fn reflect(i: i32, n: i32) -> i32 {
    if i < 0 {
        return -i;
    }
    if i >= n {
        return 2 * (n - 1) - i;
    }
    return i;
}

// The film's response at square coordinates (`TcTable::lookup`).
fn tc_lookup(q: vec2<f32>) -> vec3<f32> {
    let n = p.shape.x;
    let x = cell_of(q.x * f32(n - 1u), n);
    let y = cell_of(q.y * f32(n - 1u), n);
    var acc = vec3<f32>(0.0);
    var sum = 0.0;
    for (var a = 0; a < 4; a++) {
        let wx = mitchell(x.t + 1.0 - f32(a));
        let xi = reflect(i32(x.i) - 1 + a, i32(n));
        for (var b = 0; b < 4; b++) {
            let w = wx * mitchell(y.t + 1.0 - f32(b));
            let yj = reflect(i32(y.i) - 1 + b, i32(n));
            acc += w * textureLoad(tc, vec2<i32>(yj, xi), 0).xyz;
            sum += w;
        }
    }
    return select(acc, acc / sum, sum != 0.0);
}

// `log10_floor` of a linear exposure times the gain whose log is
// `log_gain`, taken in the log so a large exposure at a large gain
// does not overflow.
fn log_exposure(raw: f32, log_gain: f32) -> f32 {
    if !(raw > 0.0) {
        return LOG_FLOOR;
    }
    let l = log10(raw) + log_gain;
    if l > 0.0 {
        return l;
    }
    return log10(exp2(l * LOG2_10) + 1e-10);
}

// Filming: the film's log exposure to a scene color
// (`Model::expose`).
fn expose(scene: vec3<f32>) -> vec3<f32> {
    let rgb = scene_entry(scene);
    let xyz = vec3<f32>(dot(p.input[0].xyz, rgb), dot(p.input[1].xyz, rgb), dot(p.input[2].xyz, rgb));
    let b = xyz.x + xyz.y + xyz.z;
    let d = max(b, 1e-10);
    // Held where the square's clamp gives the same answer, so a sum
    // near zero cannot overflow the quotients.
    let tx = clamp(xyz.x / d, -1e15, 1e15);
    let ty = clamp(xyz.y / d, -1e15, 1e15);
    let q = clamp(vec2<f32>((1.0 - tx) * (1.0 - tx), ty / max(1.0 - tx, 1e-10)), vec2<f32>(0.0), vec2<f32>(1.0));
    let raw = tc_lookup(q) * b;
    let g = p.logs.x;
    return vec3<f32>(log_exposure(raw.x, g), log_exposure(raw.y, g), log_exposure(raw.z, g));
}

// A curve, linear between its points, its ends held; of repeated
// points the later segment (`curves::interp`). Sixteen halvings reach
// any curve of up to 65536 points, which the host holds them to.
fn curve(group: u32, channel: u32, x: f32) -> f32 {
    let at = p.curve_at[group][channel];
    let len = p.curve_len[group][channel];
    let first = curves[at];
    if x <= first.x {
        return first.y;
    }
    let last = curves[at + len - 1u];
    if x >= last.x {
        return last.y;
    }
    var lo = 0u;
    var hi = len - 1u;
    for (var s = 0u; s < 16u; s++) {
        if hi - lo > 1u {
            let mid = (lo + hi) / 2u;
            if curves[at + mid].x <= x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
    }
    let a = curves[at + lo];
    let b = curves[at + lo + 1u];
    let dx = b.x - a.x;
    let inv = select(0.0, 1.0 / dx, dx != 0.0);
    return a.y + (x - a.x) * inv * (b.y - a.y);
}

fn density(group: u32, log_e: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(curve(group, 0u, log_e.x), curve(group, 1u, log_e.y), curve(group, 2u, log_e.z));
}

fn langmuir_saturate(v: vec3<f32>) -> vec3<f32> {
    let k = p.langmuir_k.xyz;
    let r = p.langmuir_ref.xyz;
    let on = k > vec3<f32>(0.0);
    let safe_denom = select(vec3<f32>(1.0), k + v, on);
    let sat = v * (k + r) / safe_denom;
    return select(v, sat, on);
}

// The couplers' inhibition of each layer's log exposure
// (`FilmDevelop::correction`).
fn coupler_correction(log_e: vec3<f32>) -> vec3<f32> {
    if (p.shape.y & COUPLERS) == 0u {
        return vec3<f32>(0.0);
    }
    let d = density(0u, log_e);
    let positive = (p.shape.y & POSITIVE) != 0u;
    var silver = select(d, p.dmax.xyz - d, positive);
    if !positive && (p.shape.y & LANGMUIR) != 0u {
        silver = langmuir_saturate(silver);
    }
    return silver.x * p.coupler[0].xyz + silver.y * p.coupler[1].xyz + silver.z * p.coupler[2].xyz;
}

// The film's density at a log exposure less a coupler correction
// (`FilmDevelop::develop_corrected`).
fn develop_corrected(log_e: vec3<f32>, correction: vec3<f32>) -> vec3<f32> {
    if (p.shape.y & COUPLERS) == 0u {
        return density(0u, log_e);
    }
    var corr = correction;
    if (p.shape.y & POSITIVE) != 0u && (p.shape.y & LANGMUIR) != 0u {
        corr = langmuir_saturate(corr);
    }
    return density(1u, log_e - corr);
}

fn hermite(y0: vec3<f32>, y1: vec3<f32>, m0: vec3<f32>, m1: vec3<f32>, t: f32) -> vec3<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return (2.0 * t3 - 3.0 * t2 + 1.0) * y0 + (t3 - 2.0 * t2 + t) * m0 + (-2.0 * t3 + 3.0 * t2) * y1
        + (t3 - t2) * m1;
}

fn lerp(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    return a + t * (b - a);
}

fn node(t: texture_3d<f32>, n: u32, slab: u32, i: u32, j: u32, k: u32) -> vec3<f32> {
    return textureLoad(t, vec3<u32>(k, j, i + slab * n), 0).xyz;
}

// A baked table at a point (`Lut3::eval`): Hermite along each axis on
// its limited slopes, the result held to its cell's corners.
fn table(nodes: texture_3d<f32>, cells: texture_3d<f32>, n: u32, lo: vec3<f32>, scale: vec3<f32>, x: vec3<f32>) -> vec3<f32> {
    let coord = (x - lo) * scale;
    let ci = cell_of(coord.x, n);
    let cj = cell_of(coord.y, n);
    let ck = cell_of(coord.z, n);
    let i = ci.i;
    let j = cj.i;
    let k = ck.i;
    let tr = ci.t;
    let tg = cj.t;
    let tb = ck.t;
    let v000 = hermite(node(nodes, n, 0u, i, j, k), node(nodes, n, 0u, i + 1u, j, k), node(nodes, n, 1u, i, j, k), node(nodes, n, 1u, i + 1u, j, k), tr);
    let v010 = hermite(node(nodes, n, 0u, i, j + 1u, k), node(nodes, n, 0u, i + 1u, j + 1u, k), node(nodes, n, 1u, i, j + 1u, k), node(nodes, n, 1u, i + 1u, j + 1u, k), tr);
    let v001 = hermite(node(nodes, n, 0u, i, j, k + 1u), node(nodes, n, 0u, i + 1u, j, k + 1u), node(nodes, n, 1u, i, j, k + 1u), node(nodes, n, 1u, i + 1u, j, k + 1u), tr);
    let v011 = hermite(node(nodes, n, 0u, i, j + 1u, k + 1u), node(nodes, n, 0u, i + 1u, j + 1u, k + 1u), node(nodes, n, 1u, i, j + 1u, k + 1u), node(nodes, n, 1u, i + 1u, j + 1u, k + 1u), tr);
    let my00 = lerp(node(nodes, n, 2u, i, j, k), node(nodes, n, 2u, i + 1u, j, k), tr);
    let my10 = lerp(node(nodes, n, 2u, i, j + 1u, k), node(nodes, n, 2u, i + 1u, j + 1u, k), tr);
    let my01 = lerp(node(nodes, n, 2u, i, j, k + 1u), node(nodes, n, 2u, i + 1u, j, k + 1u), tr);
    let my11 = lerp(node(nodes, n, 2u, i, j + 1u, k + 1u), node(nodes, n, 2u, i + 1u, j + 1u, k + 1u), tr);
    let vz0 = hermite(v000, v010, my00, my10, tg);
    let vz1 = hermite(v001, v011, my01, my11, tg);
    let mz0 = lerp(lerp(node(nodes, n, 3u, i, j, k), node(nodes, n, 3u, i + 1u, j, k), tr), lerp(node(nodes, n, 3u, i, j + 1u, k), node(nodes, n, 3u, i + 1u, j + 1u, k), tr), tg);
    let mz1 = lerp(lerp(node(nodes, n, 3u, i, j, k + 1u), node(nodes, n, 3u, i + 1u, j, k + 1u), tr), lerp(node(nodes, n, 3u, i, j + 1u, k + 1u), node(nodes, n, 3u, i + 1u, j + 1u, k + 1u), tr), tg);
    let v = hermite(vz0, vz1, mz0, mz1, tb);
    let at = vec3<u32>(k, j, i);
    let least = textureLoad(cells, at, 0).xyz;
    let most = textureLoad(cells, at + vec3<u32>(0u, 0u, n - 1u), 0).xyz;
    return min(max(v, least), most);
}

// `log10_floor` of a light whose log is `l`.
fn log_floor(l: f32) -> f32 {
    if l > 0.0 {
        return l;
    }
    return log10(exp2(l * LOG2_10) + 1e-10);
}

// Printing and the paper's development: the film's density to the
// paper's (`Model::enlarge`, `Model::develop_print`).
fn print_density(cmy: vec3<f32>) -> vec3<f32> {
    let l = table(enl_nodes, enl_cells, p.shape.z, p.enl_min.xyz, p.enl_scale.xyz, cmy) + (p.logs.y + p.logs.z);
    return density(2u, vec3<f32>(log_floor(l.x), log_floor(l.y), log_floor(l.z)));
}

// BT.2020's curve undone (`RgbSpace::Rec2020.decode`): greycard-film's
// `parts::fold_unshape`, written out here. greycard-film's
// `baked::tests` and this crate's film test fail if the two drift.
fn bt2020_decode(v: f32) -> f32 {
    if v < 4.5 * 0.018 {
        return v / 4.5;
    }
    return pow((v + 0.099) / 1.099, 1.0 / 0.45);
}

// Scanning, folded: the scanned density to the output (`Model::scan`
// on `Path::Folded`).
fn scan(cmy: vec3<f32>) -> vec3<f32> {
    let v = table(scan_nodes, scan_cells, p.shape.w, p.scan_min.xyz, p.scan_scale.xyz, cmy);
    if (p.shape.y & SHAPED) == 0u {
        return v;
    }
    return vec3<f32>(bt2020_decode(v.x), bt2020_decode(v.y), bt2020_decode(v.z));
}

// The whole model at a pixel (`Model::render`).
fn render(scene: vec3<f32>) -> vec3<f32> {
    let log_e = expose(scene);
    let cmy = develop_corrected(log_e, coupler_correction(log_e));
    if (p.shape.y & PRINTED) == 0u {
        return scan(cmy);
    }
    return scan(print_density(cmy));
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let id = vec3<u32>(gid.x, gid.y + p.band.x, gid.z);
    let size = textureDimensions(pic);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let at = vec2<i32>(id.xy);
    let scene = vec3<f32>(textureLoad(pic, at, 0, 0).x, textureLoad(pic, at, 1, 0).x, textureLoad(pic, at, 2, 0).x);
    let rgb = render(scene);
    textureStore(out, at, 0, vec4<f32>(rgb.x, 0.0, 0.0, 0.0));
    textureStore(out, at, 1, vec4<f32>(rgb.y, 0.0, 0.0, 0.0));
    textureStore(out, at, 2, vec4<f32>(rgb.z, 0.0, 0.0, 0.0));
}
