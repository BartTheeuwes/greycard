// The X-Trans blend on the GPU: `blend_xtrans_bilinear_tuned` in
// `greycard_core::develop::dual`, bilinear blended into a detail
// demosaic by the Bayer dual's mask, the mask's specks dropped and its
// detail grown before the blur. `dual.wgsl` follows this file in one
// module and makes the mask: the lightness of the detail result into
// `plane_a`, the sigmoid of its contrast into `plane_b`, and its blur
// through `plane_d` and back. The opening's passes here run between
// the sigmoid and the blur, the same two planes back and forth.
//
// A band is a run of whole rows of the frame; every plane is a band's
// rows, one float a site, row after row; `rgb` is interleaved.

struct Params {
    size: vec2<u32>,
    // The share of the detail kept on flat ground: 0 for Markesteijn's
    // blend, Mimizan's floor for Mimizan's.
    floor: f32,
    // Pixels the detail grows by after the specks go.
    grow: u32,
    // The band's first row in the frame, the frame's height, and the
    // width of the border `xtrans_border` lays over a detail result
    // kept on the device.
    top: u32,
    frame_h: u32,
    border: u32,
    pad: u32,
    // The RGB index of each site of the band's 6x6 phase, row by
    // row, four to a vector.
    colors: array<vec4<u32>, 9>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> mosaic: array<f32>;
@group(0) @binding(2) var<storage, read_write> plane_a: array<f32>;
@group(0) @binding(3) var<storage, read_write> plane_b: array<f32>;
@group(0) @binding(4) var<storage, read_write> plane_d: array<f32>;
@group(0) @binding(5) var<storage, read_write> rgb: array<f32>;
// The mask's blur kernel, seven taps from the center out, then the
// threshold at each unit of L* from 0 to 100.
@group(0) @binding(6) var<storage, read> consts: array<f32>;
// The frame's border, interleaved RGB, where the detail result is kept
// on the device without it: the top `border` rows whole, the bottom
// ones, then `border` pixels at the left and at the right of every row.
@group(0) @binding(7) var<storage, read> border_rgb: array<f32>;

fn band_w() -> i32 {
    return i32(params.size.x);
}

fn band_h() -> i32 {
    return i32(params.size.y);
}

fn at(x: i32, y: i32) -> u32 {
    return u32(y * band_w() + x);
}

fn inside(id: vec3<u32>) -> bool {
    return id.x < params.size.x && id.y < params.size.y;
}

fn put_rgb(i: u32, v: vec3<f32>) {
    rgb[3u * i] = v.x;
    rgb[3u * i + 1u] = v.y;
    rgb[3u * i + 2u] = v.z;
}

fn get_rgb(i: u32) -> vec3<f32> {
    return vec3<f32>(rgb[3u * i], rgb[3u * i + 1u], rgb[3u * i + 2u]);
}

// Optimization barrier preserving exact float addition order against
// fast-math reassociation (`params.size.x >> 31` is always 0 at
// runtime), as `demosaic.wgsl` has it.
fn pinned(v: f32) -> f32 {
    return bitcast<f32>(bitcast<u32>(v) ^ (params.size.x >> 31u));
}

fn color(x: i32, y: i32) -> u32 {
    let k = u32((y % 6) * 6 + x % 6);
    return params.colors[k / 4u][k % 4u];
}

// The mean of color `c` over the sites `r` or fewer away, clipped to
// the band, row by row as the reference takes them; the site itself
// left out, which is never `c` where this is asked. `count` comes
// back zero where there is none.
fn window_mean(x: i32, y: i32, c: u32, r: i32) -> vec2<f32> {
    var sum = 0.0;
    var count = 0u;
    for (var ny = max(y - r, 0); ny <= min(y + r, band_h() - 1); ny++) {
        for (var nx = max(x - r, 0); nx <= min(x + r, band_w() - 1); nx++) {
            if (ny == y && nx == x) || color(nx, ny) != c {
                continue;
            }
            sum = pinned(sum + mosaic[at(nx, ny)]);
            count++;
        }
    }
    return vec2<f32>(sum, f32(count));
}

// The reference's `bilinear_pixel`, color `c`: the site's own sample,
// the mean of that color among its eight neighbors, or, at a corner
// where they hold none, among the 5x5 round it (`wider_mean`).
fn bilinear(x: i32, y: i32, c: u32) -> f32 {
    if c == color(x, y) {
        return mosaic[at(x, y)];
    }
    let near = window_mean(x, y, c, 1);
    if near.y > 0.0 {
        return near.x / near.y;
    }
    let wide = window_mean(x, y, c, 2);
    if wide.y > 0.0 {
        return wide.x / wide.y;
    }
    return 0.0;
}

// The smallest or largest of the square of radius `r` round each
// value, clamped at the band's edges: along the rows (`plane_b` to
// `plane_d`), then down the columns (back). The reference's
// `grow_by`; a minimum and a maximum are exact, in any order.
fn rows_window(x: i32, y: i32, r: i32, grow: bool) {
    let a = max(x - r, 0);
    let b = min(x + r, band_w() - 1);
    var v = plane_b[at(a, y)];
    for (var xx = a + 1; xx <= b; xx++) {
        let u = plane_b[at(xx, y)];
        v = select(min(v, u), max(v, u), grow);
    }
    plane_d[at(x, y)] = v;
}

fn columns_window(x: i32, y: i32, r: i32, grow: bool) {
    let a = max(y - r, 0);
    let b = min(y + r, band_h() - 1);
    var v = plane_d[at(x, a)];
    for (var yy = a + 1; yy <= b; yy++) {
        let u = plane_d[at(x, yy)];
        v = select(min(v, u), max(v, u), grow);
    }
    plane_b[at(x, y)] = v;
}

// The specks a pixel wide go first: a minimum over 3x3.
@compute @workgroup_size(16, 16)
fn xtrans_shrink_rows(@builtin(global_invocation_id) id: vec3<u32>) {
    if inside(id) {
        rows_window(i32(id.x), i32(id.y), 1, false);
    }
}

@compute @workgroup_size(16, 16)
fn xtrans_shrink_columns(@builtin(global_invocation_id) id: vec3<u32>) {
    if inside(id) {
        columns_window(i32(id.x), i32(id.y), 1, false);
    }
}

// Then what is left grows: a maximum over the square of radius one
// more than the grow, which gives back the pixel the minimum took.
@compute @workgroup_size(16, 16)
fn xtrans_grow_rows(@builtin(global_invocation_id) id: vec3<u32>) {
    if inside(id) {
        rows_window(i32(id.x), i32(id.y), 1 + i32(params.grow), true);
    }
}

@compute @workgroup_size(16, 16)
fn xtrans_grow_columns(@builtin(global_invocation_id) id: vec3<u32>) {
    if inside(id) {
        columns_window(i32(id.x), i32(id.y), 1 + i32(params.grow), true);
    }
}

// The border laid over a band of a detail result kept on the device,
// whose tiles never wrote it: copied, so the band is what the
// reference's demosaic gives, to the bit.
@compute @workgroup_size(16, 16)
fn xtrans_border(@builtin(global_invocation_id) id: vec3<u32>) {
    if !inside(id) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let w = band_w();
    let b = i32(params.border);
    let fy = y + i32(params.top);
    let fh = i32(params.frame_h);
    var k: i32;
    if fy < b {
        k = fy * w + x;
    } else if fy >= fh - b {
        k = (b + fy - (fh - b)) * w + x;
    } else if x < b {
        k = 2 * b * w + fy * 2 * b + x;
    } else if x >= w - b {
        k = 2 * b * w + fy * 2 * b + b + x - (w - b);
    } else {
        return;
    }
    let s = 3u * u32(k);
    put_rgb(at(x, y), vec3<f32>(border_rgb[s], border_rgb[s + 1u], border_rgb[s + 2u]));
}

// `a * b + (1 - a) * c` as the reference's `intp` takes it, unfused.
fn intp(a: f32, b: f32, c: f32) -> f32 {
    return pinned(pinned(a * pinned(b - c)) + c);
}

// The blend: the floor laid under the blurred mask in `plane_b`, then
// bilinear blended into the detail result in `rgb` by it.
@compute @workgroup_size(16, 16)
fn xtrans_blend(@builtin(global_invocation_id) id: vec3<u32>) {
    if !inside(id) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let i = at(x, y);
    var b = plane_b[i];
    if params.floor > 0.0 {
        b = pinned(params.floor + pinned((1.0 - params.floor) * b));
    }
    let px = get_rgb(i);
    put_rgb(
        i,
        vec3<f32>(
            intp(b, px.x, bilinear(x, y, 0u)),
            intp(b, px.y, bilinear(x, y, 1u)),
            intp(b, px.z, bilinear(x, y, 2u)),
        ),
    );
}
