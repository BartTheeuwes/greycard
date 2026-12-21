// Anisotropic Gaussian kernel splatting on the GPU: the twin of
// `greycard_core::merge::burst::splat::SplatAccumulator::add_frame`.
//
// Each invocation processes one output pixel `(ox, band_y0 + local_y)`
// inside the active horizontal output band, accumulating weighted raw
// photosites (2x2 Bayer, 6x6 X-Trans, monochrome, or 3-channel linear)
// into persistent per-band `num_eff` (`(num_r, num_g, num_b, eff_count)`)
// and `den_pad` (`(den_r, den_g, den_b, 0.0)`) storage buffers.
//
// FXC compatibility: all six per-channel accumulators are plain scalar
// registers updated through explicit channel branches—no dynamic index
// writes into local arrays, vectors, or matrices anywhere in this shader.

struct Params {
    // 0..16: output band geometry and integer anchor for `py0`.
    out_w: u32,
    band_h: u32,
    band_y0: u32,
    py0_i: i32,
    // 16..32: source frame size and uploaded strip rows `[src_y0, src_y0 + src_strip_h)`.
    src_w: u32,
    src_h: u32,
    src_y0: u32,
    src_strip_h: u32,
    // 32..48: kernel field grid size and this band's uploaded slice `[kern_y0, kern_y0 + kern_strip_h)`.
    kern_w: u32,
    kern_h: u32,
    kern_y0: u32,
    kern_strip_h: u32,
    // 48..64: robustness grid size and uploaded strip `[rob_y0, rob_y0 + rob_strip_h)`.
    rob_w: u32,
    rob_h: u32,
    rob_y0: u32,
    rob_strip_h: u32,
    // 64..80: tile-flow grid size and presence flags.
    flow_gw: u32,
    flow_gh: u32,
    has_flow: u32,
    has_rob: u32,
    // 80..96: input_mode (0=CFA, 1=mono, 2=linear3), extend_dr flag, CFA repeat dimensions.
    input_mode: u32,
    extend_dr: u32,
    cfa_w: u32,
    cfa_h: u32,
    // 96..112: output-to-ref scale, fractional anchor of `py0`, kernel grid mapping.
    inv_s: f32,
    py0_f: f32,
    inv_k_bin: f32,
    k_half: f32,
    // 112..128: robustness grid mapping and tile-flow origin in raw pixels.
    inv_r_bin: f32,
    r_half: f32,
    flow_origin_x: f32,
    flow_origin_y: f32,
    // 128..144: tile-flow inverse step, inverse exposure, frame weight, e^2 * ref_mid_var.
    flow_inv_step: f32,
    inv_e: f32,
    frame_weight: f32,
    e2_ref_var: f32,
    // 144..160: band-anchored global affine transform (`m[0]-1`, `m[1]`, `m[1]*py0+m[2]`, `m[3]`).
    g_dm0: f32,
    g_m1: f32,
    qx_base: f32,
    g_m3: f32,
    // 160..176: band-anchored global affine transform (`m[4]-1`, `(m[4]-1)*py0+m[5]`).
    g_dm4: f32,
    qy_base: f32,
    pad0: u32,
    pad1: u32,
    // 176..224: per-channel noise model and 4 * read_sigma thresholds (w unused).
    noise_a: vec4<f32>,
    noise_b: vec4<f32>,
    four_read_sigma: vec4<f32>,
    // 224..368: row-major CFA color index LUT (0=R, 1=G, 2=B), up to 36 entries (6x6).
    cfa_lut: array<vec4<u32>, 9>,
}

const CLIP: f32 = 0.97;
const READ_FLOOR: f32 = 3.725290298461914e-9; // 1.0 / (16384.0 * 16384.0)

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read_write> num_eff: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> den_pad: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> kernels: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read> samples: array<f32>;
@group(0) @binding(5) var<storage, read> robustness: array<f32>;
@group(0) @binding(6) var<storage, read> tile_flow: array<vec2<f32>>;

// IEEE-754 finiteness test via exponent bitmask: immune to fast-math
// optimizations that assume NaN/Inf cannot occur.
fn is_finite_f32(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7f800000u) != 0x7f800000u;
}

// Round halfway cases away from zero, matching Rust's `f64::round` rather
// than WGSL's round-to-even `round()`.
fn round_half_away(x: f32) -> f32 {
    return select(ceil(x - 0.5), floor(x + 0.5), x >= 0.0);
}

// CFA channel index (0=R, 1=G, 2=B) at global source coordinates `(syu, sxu)`.
fn cfa_color(syu: u32, sxu: u32) -> u32 {
    let idx = (syu % p.cfa_h) * p.cfa_w + (sxu % p.cfa_w);
    return p.cfa_lut[idx >> 2u][idx & 3u];
}

@compute @workgroup_size(16, 16, 1)
fn splat(@builtin(global_invocation_id) id: vec3<u32>) {
    let ox = id.x;
    let local_y = id.y;
    if ox >= p.out_w || local_y >= p.band_h {
        return;
    }

    // Reference raw pixel-center coordinates `(px, py)` for `(ox, band_y0 + local_y)`.
    // Splitting integer anchors avoids precision loss when subtracting `sx - qx`
    // and `sy - qy` on 32-45 MP canvases.
    let px = (f32(ox) + 0.5) * p.inv_s - 0.5;
    let px_i = i32(floor(px));
    let px_f = px - f32(px_i);
    let dpy = f32(local_y) * p.inv_s;
    let py_off = p.py0_f + dpy;
    let py = f32(p.py0_i) + py_off;

    // Bilinear robustness interpolation with early exit below 1e-3.
    var r = 1.0;
    if p.has_rob != 0u {
        let hx = (px - p.r_half) * p.inv_r_bin;
        let hy = (py - p.r_half) * p.inv_r_bin;
        let max_rx = max(f32(p.rob_w - 1u) - 1e-4, 0.0);
        let max_ry = max(f32(p.rob_h - 1u) - 1e-4, 0.0);
        let rx_f = clamp(hx, 0.0, max_rx);
        let ry_f = clamp(hy, 0.0, max_ry);
        let x0 = u32(floor(rx_f));
        let y0 = u32(floor(ry_f));
        let x1 = min(x0 + 1u, p.rob_w - 1u);
        let y1 = min(y0 + 1u, p.rob_h - 1u);
        let ax = rx_f - f32(x0);
        let ay = ry_f - f32(y0);
        let ly0 = u32(clamp(i32(y0) - i32(p.rob_y0), 0, i32(p.rob_strip_h) - 1));
        let ly1 = u32(clamp(i32(y1) - i32(p.rob_y0), 0, i32(p.rob_strip_h) - 1));
        let v0 = robustness[ly0 * p.rob_w + x0] * (1.0 - ax)
            + robustness[ly0 * p.rob_w + x1] * ax;
        let v1 = robustness[ly1 * p.rob_w + x0] * (1.0 - ax)
            + robustness[ly1 * p.rob_w + x1] * ax;
        r = v0 * (1.0 - ay) + v1 * ay;
        if r < 1e-3 {
            return;
        }
    }

    let base_w = r * p.frame_weight;

    // Nearest inverse-covariance kernel `[ka, kb, kc]` from this band's kernel slice.
    let kx = (px - p.k_half) * p.inv_k_bin;
    let ky = (py - p.k_half) * p.inv_k_bin;
    let kj = u32(clamp(i32(round_half_away(kx)), 0, i32(p.kern_w) - 1));
    let ki = clamp(i32(round_half_away(ky)), 0, i32(p.kern_h) - 1);
    let local_ki = u32(clamp(ki - i32(p.kern_y0), 0, i32(p.kern_strip_h) - 1));
    let kvec = kernels[local_ki * p.kern_w + kj];
    let ka = kvec.x;
    let kb = kvec.y;
    let kc = kvec.z;

    // Local tile-flow residual `(fx, fy)` in raw pixels, bilinearly sampled.
    var fx = 0.0;
    var fy = 0.0;
    if p.has_flow != 0u {
        let gx = clamp((px - p.flow_origin_x) * p.flow_inv_step, 0.0, f32(p.flow_gw - 1u));
        let gy = clamp((py - p.flow_origin_y) * p.flow_inv_step, 0.0, f32(p.flow_gh - 1u));
        let x0 = min(u32(floor(gx)), p.flow_gw - 1u);
        let y0 = min(u32(floor(gy)), p.flow_gh - 1u);
        let x1 = min(x0 + 1u, p.flow_gw - 1u);
        let y1 = min(y0 + 1u, p.flow_gh - 1u);
        let ax = gx - f32(x0);
        let ay = gy - f32(y0);
        let f00 = tile_flow[y0 * p.flow_gw + x0];
        let f10 = tile_flow[y0 * p.flow_gw + x1];
        let f01 = tile_flow[y1 * p.flow_gw + x0];
        let f11 = tile_flow[y1 * p.flow_gw + x1];
        let w00 = (1.0 - ax) * (1.0 - ay);
        let w10 = ax * (1.0 - ay);
        let w01 = (1.0 - ax) * ay;
        let w11 = ax * ay;
        let f = w00 * f00 + w10 * f10 + w01 * f01 + w11 * f11;
        fx = f.x;
        fy = f.y;
    }

    // Composed motion `q = global(p + f(p))` anchored at `(px_i, py0_i)`:
    // `qx = px_i + px_plus_qx`, `qy = py0_i + py_plus_qy`.
    let px_f_flow = px + fx;
    let dpy_flow = dpy + fy;
    let qx_shift = fx + p.g_dm0 * px_f_flow + p.g_m1 * dpy_flow + p.qx_base;
    let qy_shift = fy + p.g_m3 * px_f_flow + p.g_dm4 * dpy_flow + p.qy_base;
    let px_plus_qx = px_f + qx_shift;
    let py_plus_qy = py_off + qy_shift;

    let cx = px_i + i32(floor(px_plus_qx + 0.5));
    let cy = p.py0_i + i32(floor(py_plus_qy + 0.5));

    // Exact tight bounding radii of the support ellipse `quad <= 16.0`,
    // clamped to `1..=3` (mathematically identical to `-3..=3`).
    let det = ka * kc - kb * kb;
    var rx = 3;
    var ry = 3;
    if det > 1e-12 {
        rx = clamp(i32(ceil(sqrt(max(16.0 * kc / det, 0.0)))), 1, 3);
        ry = clamp(i32(ceil(sqrt(max(16.0 * ka / det, 0.0)))), 1, 3);
    }

    var num_r = 0.0;
    var num_g = 0.0;
    var num_b = 0.0;
    var den_r = 0.0;
    var den_g = 0.0;
    var den_b = 0.0;

    if p.src_strip_h > 0u {
        let sy_lo = i32(p.src_y0);
        let sy_hi = i32(p.src_y0 + p.src_strip_h);
        let src_w_i = i32(p.src_w);

        for (var dy = -ry; dy <= ry; dy += 1) {
            let sy = cy + dy;
            if sy < sy_lo || sy >= sy_hi {
                continue;
            }
            let syu = u32(sy);
            let local_sy = syu - p.src_y0;
            let row_base = local_sy * p.src_w;
            let ddy = f32(sy - p.py0_i) - py_plus_qy;

            for (var dx = -rx; dx <= rx; dx += 1) {
                let sx = cx + dx;
                if sx < 0 || sx >= src_w_i {
                    continue;
                }
                let sxu = u32(sx);
                let ddx = f32(sx - px_i) - px_plus_qx;
                let quad = ka * ddx * ddx + 2.0 * kb * ddx * ddy + kc * ddy * ddy;
                if quad > 16.0 {
                    continue;
                }
                let gw = exp(-0.5 * quad);

                if p.input_mode == 0u {
                    let v_raw = samples[row_base + sxu];
                    if !is_finite_f32(v_raw) {
                        continue;
                    }
                    let c = cfa_color(syu, sxu);
                    var w = base_w * gw;
                    if v_raw >= CLIP {
                        w *= 1e-6;
                    } else if p.extend_dr != 0u {
                        var na: f32;
                        var nb: f32;
                        var thr: f32;
                        if c == 0u {
                            na = p.noise_a.x;
                            nb = p.noise_b.x;
                            thr = p.four_read_sigma.x;
                        } else if c == 1u {
                            na = p.noise_a.y;
                            nb = p.noise_b.y;
                            thr = p.four_read_sigma.y;
                        } else {
                            na = p.noise_a.z;
                            nb = p.noise_b.z;
                            thr = p.four_read_sigma.z;
                        }
                        let level = select(v_raw, 0.0, v_raw < thr);
                        let var_s = max(na * level + nb, READ_FLOOR);
                        w *= clamp(p.e2_ref_var / var_s, 1e-3, 1e3);
                    }
                    let scaled = v_raw * p.inv_e;
                    if c == 0u {
                        num_r += w * scaled;
                        den_r += w;
                    } else if c == 1u {
                        num_g += w * scaled;
                        den_g += w;
                    } else {
                        num_b += w * scaled;
                        den_b += w;
                    }
                } else if p.input_mode == 1u {
                    let v_raw = samples[row_base + sxu];
                    if !is_finite_f32(v_raw) {
                        continue;
                    }
                    var w = base_w * gw;
                    if v_raw >= CLIP {
                        w *= 1e-6;
                    }
                    let ws = w * (v_raw * p.inv_e);
                    num_r += ws;
                    num_g += ws;
                    num_b += ws;
                    den_r += w;
                    den_g += w;
                    den_b += w;
                } else {
                    let idx = (row_base + sxu) * 3u;
                    let s0 = samples[idx];
                    let s1 = samples[idx + 1u];
                    let s2 = samples[idx + 2u];
                    if !is_finite_f32(s0) || !is_finite_f32(s1) || !is_finite_f32(s2) {
                        continue;
                    }
                    var w = base_w * gw;
                    if s0 >= CLIP || s1 >= CLIP || s2 >= CLIP {
                        w *= 1e-6;
                    }
                    num_r += w * (s0 * p.inv_e);
                    num_g += w * (s1 * p.inv_e);
                    num_b += w * (s2 * p.inv_e);
                    den_r += w;
                    den_g += w;
                    den_b += w;
                }
            }
        }
    }

    let out_idx = local_y * p.out_w + ox;
    num_eff[out_idx] += vec4<f32>(num_r, num_g, num_b, base_w);
    den_pad[out_idx] += vec4<f32>(den_r, den_g, den_b, 0.0);
}
