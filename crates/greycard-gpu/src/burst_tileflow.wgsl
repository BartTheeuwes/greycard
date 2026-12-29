// Local sub-pixel tile alignment (`AlignmentMode::TileFlow`) on the GPU:
// the device twin of `greycard_core::merge::burst::tileflow`.
//
// Every compute pass reads one shared 128-byte uniform struct (bound with a
// dynamic offset so an entire alternate frame runs in one command encoder
// submission with zero mid-frame CPU syncs).

struct Uniforms {
    // u0: (w, h, gw, gh)
    u0: vec4<u32>,
    // u1: (t, step, aux0, aux1)
    u1: vec4<u32>,
    // u2: (aux2, aux3, aux4, aux5)
    u2: vec4<u32>,
    // f0: pass-specific scalar floats
    f0: vec4<f32>,
    // m0..m2: binned Transform / Homography matrix (dm0 = m0 - 1, dm4 = m4 - 1)
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    // f1: extra pass-specific floats (e.g., max_flow, scale)
    f1: vec4<f32>,
};

struct LkTile {
    // (m00, m01, m02, m10)
    m0: vec4<f32>,
    // (m11, m12, valid_flag, 0.0)
    m1: vec4<f32>,
};

const INF_COST: f32 = 1e30;
const PI_F: f32 = 3.141592653589793;

// Normalized 13-tap Gaussian weights for sigma = 2.0 (r = 6), matching
// `tileflow.rs::nconv_flow` (`k[d] = exp(-d^2 / 8.0)`, normalized by sum).
const G_W0: f32 = 0.19967563;
const G_W1: f32 = 0.17621312;
const G_W2: f32 = 0.12110939;
const G_W3: f32 = 0.06482519;
const G_W4: f32 = 0.02702316;
const G_W5: f32 = 0.00877313;
const G_W6: f32 = 0.00221820;
// 1.0 / (G_W0 * G_W0)
const G_INV_PEAK: f32 = 25.081291;

fn is_finite_f32(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7f800000u) != 0x7f800000u;
}

fn round_half_away(x: f32) -> i32 {
    if (x >= 0.0) {
        return i32(floor(x + 0.5));
    }
    return -i32(floor(-x + 0.5));
}

fn lanczos3_w(t: f32) -> f32 {
    let a = abs(t);
    if (a < 1e-8) {
        return 1.0;
    }
    if (a >= 3.0) {
        return 0.0;
    }
    let pi_t = PI_F * a;
    let pi_t3 = pi_t * (1.0 / 3.0);
    return (sin(pi_t) / pi_t) * (sin(pi_t3) / pi_t3);
}

fn gaussian_tap(d: i32) -> f32 {
    let a = abs(d);
    if (a == 0) { return G_W0; }
    if (a == 1) { return G_W1; }
    if (a == 2) { return G_W2; }
    if (a == 3) { return G_W3; }
    if (a == 4) { return G_W4; }
    if (a == 5) { return G_W5; }
    if (a == 6) { return G_W6; }
    return 0.0;
}

fn median9(
    a0: f32, a1: f32, a2: f32,
    a3: f32, a4: f32, a5: f32,
    a6: f32, a7: f32, a8: f32,
) -> f32 {
    var v0 = a0; var v1 = a1; var v2 = a2;
    var v3 = a3; var v4 = a4; var v5 = a5;
    var v6 = a6; var v7 = a7; var v8 = a8;
    var tmp = 0.0;

    // Optimal 19-comparator 9-element median network (scalar registers only,
    // 100% FXC-safe).
    if (v1 > v2) { tmp = v1; v1 = v2; v2 = tmp; }
    if (v4 > v5) { tmp = v4; v4 = v5; v5 = tmp; }
    if (v7 > v8) { tmp = v7; v7 = v8; v8 = tmp; }
    if (v0 > v1) { tmp = v0; v0 = v1; v1 = tmp; }
    if (v3 > v4) { tmp = v3; v3 = v4; v4 = tmp; }
    if (v6 > v7) { tmp = v6; v6 = v7; v7 = tmp; }
    if (v1 > v2) { tmp = v1; v1 = v2; v2 = tmp; }
    if (v4 > v5) { tmp = v4; v4 = v5; v5 = tmp; }
    if (v7 > v8) { tmp = v7; v7 = v8; v8 = tmp; }
    if (v0 > v3) { tmp = v0; v0 = v3; v3 = tmp; }
    if (v5 > v8) { tmp = v5; v5 = v8; v8 = tmp; }
    if (v4 > v7) { tmp = v4; v4 = v7; v7 = tmp; }
    if (v3 > v6) { tmp = v3; v3 = v6; v6 = tmp; }
    if (v1 > v4) { tmp = v1; v1 = v4; v4 = tmp; }
    if (v2 > v5) { tmp = v2; v2 = v5; v5 = tmp; }
    if (v4 > v7) { tmp = v4; v4 = v7; v7 = tmp; }
    if (v4 > v2) { tmp = v4; v4 = v2; v2 = tmp; }
    if (v6 > v4) { tmp = v6; v6 = v4; v4 = tmp; }
    if (v4 > v2) { tmp = v4; v4 = v2; v2 = tmp; }
    return v4;
}

// =========================================================================
// Pass 1: In-place alternate VST (`build_alt_vst`)
// =========================================================================

@group(0) @binding(0) var<uniform> u_vst: Uniforms;
@group(0) @binding(1) var<storage, read_write> alt_vst_buf: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn alt_vst_inplace(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_vst.u0.x;
    let h = u_vst.u0.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let idx = gid.y * w + gid.x;
    let v = alt_vst_buf[idx];
    let s = v * u_vst.f0.x;
    let lo = u_vst.f0.y;
    let hi = u_vst.f0.z;
    let clamped = select(hi, clamp(s, lo, hi), is_finite_f32(s));
    if (u_vst.u1.w != 0u) {
        alt_vst_buf[idx] = sqrt(max(clamped, 0.0) + u_vst.f0.w);
    } else {
        alt_vst_buf[idx] = clamped;
    }
}

// =========================================================================
// Pass 2: Lanczos-3 global pre-warp + NaN fallback to `ref_vst`
// =========================================================================

@group(0) @binding(0) var<uniform> u_warp: Uniforms;
@group(0) @binding(1) var<storage, read> warp_alt_vst: array<f32>;
@group(0) @binding(2) var<storage, read> warp_ref_vst: array<f32>;
@group(0) @binding(3) var<storage, read_write> warp_out: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn lanczos3_warp(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_warp.u0.x;
    let h = u_warp.u0.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let idx = gid.y * w + gid.x;
    let fx = f32(gid.x);
    let fy = f32(gid.y);

    var ux = 0.0;
    var uy = 0.0;
    var ok = true;
    if (u_warp.u1.z != 0u) {
        // Projective homography: (dm0 + 1)*x + m1*y + m2 over m6*x + m7*y + m8.
        let nw = u_warp.m1.z * fx + u_warp.m1.w * fy + u_warp.m2.x;
        if (!is_finite_f32(nw) || nw <= 1e-12) {
            ok = false;
        } else {
            let num_x = fx + (u_warp.m0.x * fx + u_warp.m0.y * fy + u_warp.m0.z);
            let num_y = fy + (u_warp.m0.w * fx + u_warp.m1.x * fy + u_warp.m1.y);
            ux = num_x / nw;
            uy = num_y / nw;
        }
    } else {
        ux = fx + (u_warp.m0.x * fx + u_warp.m0.y * fy + u_warp.m0.z);
        uy = fy + (u_warp.m0.w * fx + u_warp.m1.x * fy + u_warp.m1.y);
    }

    let max_u = f32(w - 1u);
    let max_v = f32(h - 1u);
    if (!ok || !is_finite_f32(ux) || !is_finite_f32(uy) || ux < 0.0 || uy < 0.0 || ux > max_u || uy > max_v) {
        warp_out[idx] = warp_ref_vst[idx];
        return;
    }

    let x0 = i32(floor(ux));
    let y0 = i32(floor(uy));
    let tx = ux - f32(x0);
    let ty = uy - f32(y0);

    let wx0 = lanczos3_w(tx + 2.0);
    let wx1 = lanczos3_w(tx + 1.0);
    let wx2 = lanczos3_w(tx);
    let wx3 = lanczos3_w(tx - 1.0);
    let wx4 = lanczos3_w(tx - 2.0);
    let wx5 = lanczos3_w(tx - 3.0);
    let inv_wx = 1.0 / (wx0 + wx1 + wx2 + wx3 + wx4 + wx5);

    let wy0 = lanczos3_w(ty + 2.0);
    let wy1 = lanczos3_w(ty + 1.0);
    let wy2 = lanczos3_w(ty);
    let wy3 = lanczos3_w(ty - 1.0);
    let wy4 = lanczos3_w(ty - 2.0);
    let wy5 = lanczos3_w(ty - 3.0);
    let inv_wy = 1.0 / (wy0 + wy1 + wy2 + wy3 + wy4 + wy5);

    let wi = i32(w);
    let hi = i32(h);
    let sx0 = u32(clamp(x0 - 2, 0, wi - 1));
    let sx1 = u32(clamp(x0 - 1, 0, wi - 1));
    let sx2 = u32(clamp(x0, 0, wi - 1));
    let sx3 = u32(clamp(x0 + 1, 0, wi - 1));
    let sx4 = u32(clamp(x0 + 2, 0, wi - 1));
    let sx5 = u32(clamp(x0 + 3, 0, wi - 1));

    var acc = 0.0;
    for (var ky = 0; ky < 6; ky++) {
        let sy = u32(clamp(y0 + ky - 2, 0, hi - 1));
        let row = sy * w;
        let rx = (warp_alt_vst[row + sx0] * wx0
            + warp_alt_vst[row + sx1] * wx1
            + warp_alt_vst[row + sx2] * wx2
            + warp_alt_vst[row + sx3] * wx3
            + warp_alt_vst[row + sx4] * wx4
            + warp_alt_vst[row + sx5] * wx5) * inv_wx;
        var wy_k = wy0;
        if (ky == 1) { wy_k = wy1; }
        else if (ky == 2) { wy_k = wy2; }
        else if (ky == 3) { wy_k = wy3; }
        else if (ky == 4) { wy_k = wy4; }
        else if (ky == 5) { wy_k = wy5; }
        acc += rx * (wy_k * inv_wy);
    }

    warp_out[idx] = select(warp_ref_vst[idx], acc, is_finite_f32(acc));
}

// =========================================================================
// Pass 3: Exact center-preserving 2x2 box pyramid downsample
// =========================================================================

@group(0) @binding(0) var<uniform> u_down: Uniforms;
@group(0) @binding(1) var<storage, read> down_src: array<f32>;
@group(0) @binding(2) var<storage, read_write> down_dst: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn box_downsample(@builtin(global_invocation_id) gid: vec3<u32>) {
    let nw = u_down.u0.x;
    let nh = u_down.u0.y;
    let pw = u_down.u0.z;
    if (gid.x >= nw || gid.y >= nh) {
        return;
    }
    let r0 = (2u * gid.y) * pw + 2u * gid.x;
    let r1 = r0 + pw;
    down_dst[gid.y * nw + gid.x] =
        0.25 * (down_src[r0] + down_src[r0 + 1u] + down_src[r1] + down_src[r1 + 1u]);
}

// =========================================================================
// Pass 4: Coarse-to-fine flow upsample (or zero-fill at coarsest level)
// =========================================================================

@group(0) @binding(0) var<uniform> u_up: Uniforms;
@group(0) @binding(1) var<storage, read> up_coarse: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> up_fine: array<vec2<f32>>;

@compute @workgroup_size(16, 16, 1)
fn upsample_flow(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gw = u_up.u0.z;
    let gh = u_up.u0.w;
    if (gid.x >= gw || gid.y >= gh) {
        return;
    }
    let idx = gid.y * gw + gid.x;
    if (u_up.u2.x != 0u) {
        up_fine[idx] = vec2<f32>(0.0, 0.0);
        return;
    }
    let cgw = u_up.u1.z;
    let cgh = u_up.u1.w;
    let half_t = u_up.f0.x;
    let step_f = u_up.f0.y;
    let inv_step = u_up.f0.z;

    let cy_fine = f32(gid.y) * step_f + half_t;
    let cy_coarse = (cy_fine - 0.5) * 0.5;
    let gyf = clamp((cy_coarse - half_t) * inv_step, 0.0, f32(cgh - 1u));
    let y0 = min(u32(floor(gyf)), cgh - 1u);
    let y1 = min(y0 + 1u, cgh - 1u);
    let ay = gyf - f32(y0);

    let cx_fine = f32(gid.x) * step_f + half_t;
    let cx_coarse = (cx_fine - 0.5) * 0.5;
    let gxf = clamp((cx_coarse - half_t) * inv_step, 0.0, f32(cgw - 1u));
    let x0 = min(u32(floor(gxf)), cgw - 1u);
    let x1 = min(x0 + 1u, cgw - 1u);
    let ax = gxf - f32(x0);

    let c00 = up_coarse[y0 * cgw + x0];
    let c10 = up_coarse[y0 * cgw + x1];
    let c01 = up_coarse[y1 * cgw + x0];
    let c11 = up_coarse[y1 * cgw + x1];
    let w00 = (1.0 - ax) * (1.0 - ay);
    let w10 = ax * (1.0 - ay);
    let w01 = (1.0 - ax) * ay;
    let w11 = ax * ay;
    up_fine[idx] = 2.0 * (w00 * c00 + w10 * c10 + w01 * c01 + w11 * c11);
}

// =========================================================================
// Pass 5: Mean-subtracted SSD block matching + optional parabolic sub-pixel
// =========================================================================

@group(0) @binding(0) var<uniform> u_bm: Uniforms;
@group(0) @binding(1) var<storage, read> bm_ref_img: array<f32>;
@group(0) @binding(2) var<storage, read> bm_alt_img: array<f32>;
@group(0) @binding(3) var<storage, read> bm_prior: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read> bm_conf: array<f32>;
@group(0) @binding(5) var<storage, read_write> bm_out: array<vec2<f32>>;

var<workgroup> bm_ref_sh: array<f32, 256>;
var<workgroup> bm_alt_sh: array<f32, 576>;
var<workgroup> bm_red: array<f32, 64>;
var<workgroup> bm_costs: array<f32, 289>;

@compute @workgroup_size(64, 1, 1)
fn block_match(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let w = u_bm.u0.x;
    let h = u_bm.u0.y;
    let gw = u_bm.u0.z;
    let gh = u_bm.u0.w;
    let t = u_bm.u1.x;
    let step = u_bm.u1.y;
    let radius = i32(u_bm.u1.z);
    let side = u_bm.u1.w;
    let n_cands = u_bm.u2.x;
    let min_n = u_bm.u2.y;
    let use_conf = u_bm.u2.z;
    let flags = u_bm.u2.w;
    let parabolic = (flags & 1u) != 0u;
    let use_shared = (flags & 2u) != 0u;

    let gx = wid.x;
    let gy = wid.y;
    let tid = lid.x;
    if (gx >= gw || gy >= gh) {
        return;
    }
    let tile_idx = gy * gw + gx;
    let ox = gx * step;
    let oy = gy * step;
    let x_end = min(ox + t, w);
    let y_end = min(oy + t, h);
    let wi = i32(w);
    let hi = i32(h);

    let pf = bm_prior[tile_idx];
    let is_active = (use_conf == 0u) || (bm_conf[tile_idx] > 0.0);
    let px = round_half_away(pf.x);
    let py = round_half_away(pf.y);

    let win_side = t + 2u * u32(radius);
    let win_n = win_side * win_side;
    let ax_base = i32(ox) + px - radius;
    let ay_base = i32(oy) + py - radius;

    // Preload ref tile and alt search window into workgroup memory for standard
    // `t <= 16, t + 2*r <= 24` tiles. Every slot is initialized unconditionally
    // because `zero_initialize_workgroup_memory` is false.
    if (use_shared) {
        for (var k = 0u; k < 4u; k++) {
            let p = tid + k * 64u;
            let ly = p / 16u;
            let lx = p % 16u;
            var rv = 0.0;
            if (is_active && lx < t && ly < t && (ox + lx) < w && (oy + ly) < h) {
                rv = bm_ref_img[(oy + ly) * w + (ox + lx)];
            }
            bm_ref_sh[p] = rv;
        }
        for (var p = tid; p < 576u; p += 64u) {
            var av = 0.0;
            if (is_active && p < win_n) {
                let wy = p / win_side;
                let wx = p % win_side;
                let ax = ax_base + i32(wx);
                let ay = ay_base + i32(wy);
                if (ax >= 0 && ax < wi && ay >= 0 && ay < hi) {
                    av = bm_alt_img[u32(ay) * w + u32(ax)];
                }
            }
            bm_alt_sh[p] = av;
        }
    }
    workgroupBarrier();

    // Evaluate all `(2*r + 1)^2` candidates using cancellation-free two-pass
    // centered variance. Control flow around every `workgroupBarrier()` is
    // strictly uniform (`u_bm.u2.x`).
    for (var c_idx = 0u; c_idx < n_cands; c_idx++) {
        let iy = c_idx / side;
        let ix = c_idx % side;
        let dy_off = i32(iy) - radius;
        let dx_off = i32(ix) - radius;
        let dx = px + dx_off;
        let dy = py + dy_off;

        let yy_start = max(i32(oy), -dy);
        let yy_end = min(i32(y_end), hi - dy);
        let xx_start = max(i32(ox), -dx);
        let xx_end = min(i32(x_end), wi - dx);
        let row_len = max(0, xx_end - xx_start);
        let y_rows = max(0, yy_end - yy_start);
        let n = u32(row_len * y_rows);
        let valid_cand = is_active && (n >= min_n);

        // Keep up to 4 per-thread diffs in scalar registers when `n <= 256`
        // so pass 2 avoids re-reading shared/global memory.
        var d0 = 0.0;
        var d1 = 0.0;
        var d2 = 0.0;
        var d3 = 0.0;
        var local_sum = 0.0;

        if (valid_cand) {
            let u_row_len = u32(row_len);
            let x0_u = u32(xx_start);
            let y0_u = u32(yy_start);
            let lx0 = x0_u - ox;
            let ly0 = y0_u - oy;
            if (n <= 256u) {
                for (var k = 0u; k < 4u; k++) {
                    let p = tid + k * 64u;
                    if (p < n) {
                        let ry = p / u_row_len;
                        let rx = p % u_row_len;
                        var dv = 0.0;
                        if (use_shared) {
                            let lx = lx0 + rx;
                            let ly = ly0 + ry;
                            let rv = bm_ref_sh[ly * 16u + lx];
                            let av = bm_alt_sh[(ly + iy) * win_side + (lx + ix)];
                            dv = av - rv;
                        } else {
                            let xx = x0_u + rx;
                            let yy = y0_u + ry;
                            let rv = bm_ref_img[yy * w + xx];
                            let av = bm_alt_img[u32(i32(yy) + dy) * w + u32(i32(xx) + dx)];
                            dv = av - rv;
                        }
                        if (k == 0u) { d0 = dv; }
                        else if (k == 1u) { d1 = dv; }
                        else if (k == 2u) { d2 = dv; }
                        else { d3 = dv; }
                        local_sum += dv;
                    }
                }
            } else {
                for (var p = tid; p < n; p += 64u) {
                    let ry = p / u_row_len;
                    let rx = p % u_row_len;
                    let xx = x0_u + rx;
                    let yy = y0_u + ry;
                    let rv = bm_ref_img[yy * w + xx];
                    let av = bm_alt_img[u32(i32(yy) + dy) * w + u32(i32(xx) + dx)];
                    local_sum += (av - rv);
                }
            }
        }
        bm_red[tid] = local_sum;
        workgroupBarrier();

        if (tid < 32u) { bm_red[tid] += bm_red[tid + 32u]; }
        workgroupBarrier();
        if (tid < 16u) { bm_red[tid] += bm_red[tid + 16u]; }
        workgroupBarrier();
        if (tid < 8u) { bm_red[tid] += bm_red[tid + 8u]; }
        workgroupBarrier();
        if (tid < 4u) { bm_red[tid] += bm_red[tid + 4u]; }
        workgroupBarrier();
        if (tid < 2u) { bm_red[tid] += bm_red[tid + 2u]; }
        workgroupBarrier();
        let mean_d = select(0.0, (bm_red[0] + bm_red[1]) / f32(n), valid_cand);
        workgroupBarrier();

        var local_sq = 0.0;
        if (valid_cand) {
            if (n <= 256u) {
                if (tid < n) { let dd = d0 - mean_d; local_sq += dd * dd; }
                if (tid + 64u < n) { let dd = d1 - mean_d; local_sq += dd * dd; }
                if (tid + 128u < n) { let dd = d2 - mean_d; local_sq += dd * dd; }
                if (tid + 192u < n) { let dd = d3 - mean_d; local_sq += dd * dd; }
            } else {
                let u_row_len = u32(row_len);
                let x0_u = u32(xx_start);
                let y0_u = u32(yy_start);
                for (var p = tid; p < n; p += 64u) {
                    let ry = p / u_row_len;
                    let rx = p % u_row_len;
                    let xx = x0_u + rx;
                    let yy = y0_u + ry;
                    let rv = bm_ref_img[yy * w + xx];
                    let av = bm_alt_img[u32(i32(yy) + dy) * w + u32(i32(xx) + dx)];
                    let dd = (av - rv) - mean_d;
                    local_sq += dd * dd;
                }
            }
        }
        bm_red[tid] = local_sq;
        workgroupBarrier();

        if (tid < 32u) { bm_red[tid] += bm_red[tid + 32u]; }
        workgroupBarrier();
        if (tid < 16u) { bm_red[tid] += bm_red[tid + 16u]; }
        workgroupBarrier();
        if (tid < 8u) { bm_red[tid] += bm_red[tid + 8u]; }
        workgroupBarrier();
        if (tid < 4u) { bm_red[tid] += bm_red[tid + 4u]; }
        workgroupBarrier();
        if (tid < 2u) { bm_red[tid] += bm_red[tid + 2u]; }
        workgroupBarrier();
        if (tid == 0u) {
            if (valid_cand) {
                let reg_pen = 1e-9 * f32(dx_off * dx_off + dy_off * dy_off);
                bm_costs[c_idx] = (bm_red[0] + bm_red[1]) / f32(n) + reg_pen;
            } else {
                bm_costs[c_idx] = INF_COST;
            }
        }
        workgroupBarrier();
    }

    if (tid == 0u) {
        if (!is_active) {
            bm_out[tile_idx] = pf;
            return;
        }
        var best = INF_COST;
        var bix = u32(radius);
        var biy = u32(radius);
        for (var c_idx = 0u; c_idx < n_cands; c_idx++) {
            let c = bm_costs[c_idx];
            if (c < best) {
                best = c;
                biy = c_idx / side;
                bix = c_idx % side;
            }
        }
        var fx = f32(px + i32(bix) - radius);
        var fy = f32(py + i32(biy) - radius);
        if (parabolic && best < 1e29) {
            if (bix > 0u && bix + 1u < side) {
                let cl = bm_costs[biy * side + bix - 1u];
                let cc = bm_costs[biy * side + bix];
                let cr = bm_costs[biy * side + bix + 1u];
                let denom = cl - 2.0 * cc + cr;
                if (cl < 1e29 && cr < 1e29 && denom > 1e-12) {
                    fx += clamp(0.5 * (cl - cr) / denom, -0.5, 0.5);
                }
            }
            if (biy > 0u && biy + 1u < side) {
                let cu = bm_costs[(biy - 1u) * side + bix];
                let cc = bm_costs[biy * side + bix];
                let cd = bm_costs[(biy + 1u) * side + bix];
                let denom = cu - 2.0 * cc + cd;
                if (cu < 1e29 && cd < 1e29 && denom > 1e-12) {
                    fy += clamp(0.5 * (cu - cd) / denom, -0.5, 0.5);
                }
            }
        }
        bm_out[tile_idx] = vec2<f32>(fx, fy);
    }
}

// Fast zero-barrier 1-thread-per-tile block matcher for fine pyramid levels
// (`radius <= 1`, i.e., <= 9 candidates, where 7k–125k tiles already saturate
// GPU occupancy and flat tiles exit in 1 cycle without barrier overhead).
@compute @workgroup_size(16, 16, 1)
fn block_match_fine(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_bm.u0.x;
    let h = u_bm.u0.y;
    let gw = u_bm.u0.z;
    let gh = u_bm.u0.w;
    let gx = gid.x;
    let gy = gid.y;
    if (gx >= gw || gy >= gh) {
        return;
    }
    let tile_idx = gy * gw + gx;
    let pf = bm_prior[tile_idx];
    if (u_bm.u2.z != 0u && bm_conf[tile_idx] <= 0.0) {
        bm_out[tile_idx] = pf;
        return;
    }

    let t = u_bm.u1.x;
    let step = u_bm.u1.y;
    let radius = i32(u_bm.u1.z);
    let side = u_bm.u1.w;
    let n_cands = u_bm.u2.x;
    let min_n = u_bm.u2.y;
    let parabolic = (u_bm.u2.w & 1u) != 0u;

    let ox = gx * step;
    let oy = gy * step;
    let x_end = min(ox + t, w);
    let y_end = min(oy + t, h);
    let wi = i32(w);
    let hi = i32(h);

    let px = round_half_away(pf.x);
    let py = round_half_away(pf.y);

    var c0 = INF_COST; var c1 = INF_COST; var c2 = INF_COST;
    var c3 = INF_COST; var c4 = INF_COST; var c5 = INF_COST;
    var c6 = INF_COST; var c7 = INF_COST; var c8 = INF_COST;
    var best = INF_COST;
    var bix = u32(radius);
    var biy = u32(radius);

    for (var c_idx = 0u; c_idx < n_cands; c_idx++) {
        let iy = c_idx / side;
        let ix = c_idx % side;
        let dy_off = i32(iy) - radius;
        let dx_off = i32(ix) - radius;
        let dx = px + dx_off;
        let dy = py + dy_off;

        let yy_start = max(i32(oy), -dy);
        let yy_end = min(i32(y_end), hi - dy);
        let xx_start = max(i32(ox), -dx);
        let xx_end = min(i32(x_end), wi - dx);
        let row_len = max(0, xx_end - xx_start);
        let y_rows = max(0, yy_end - yy_start);
        let n = u32(row_len * y_rows);

        var cost = INF_COST;
        if (n >= min_n) {
            let x0 = u32(xx_start);
            let y0 = u32(yy_start);
            let ax0 = u32(xx_start + dx);
            let ay0 = u32(yy_start + dy);
            let d_anchor = bm_alt_img[ay0 * w + ax0] - bm_ref_img[y0 * w + x0];
            var s = 0.0;
            var sr = 0.0;
            let rl = u32(row_len);
            let yr = u32(y_rows);
            for (var ry = 0u; ry < yr; ry++) {
                let r_row = (y0 + ry) * w + x0;
                let a_row = (ay0 + ry) * w + ax0;
                for (var rx = 0u; rx < rl; rx++) {
                    let dd = (bm_alt_img[a_row + rx] - bm_ref_img[r_row + rx]) - d_anchor;
                    s += dd * dd;
                    sr += dd;
                }
            }
            let nf = f32(n);
            let bias_free = max((s - sr * sr / nf) / nf, 0.0);
            cost = bias_free + 1e-9 * f32(dx_off * dx_off + dy_off * dy_off);
        }

        if (c_idx == 0u) { c0 = cost; }
        else if (c_idx == 1u) { c1 = cost; }
        else if (c_idx == 2u) { c2 = cost; }
        else if (c_idx == 3u) { c3 = cost; }
        else if (c_idx == 4u) { c4 = cost; }
        else if (c_idx == 5u) { c5 = cost; }
        else if (c_idx == 6u) { c6 = cost; }
        else if (c_idx == 7u) { c7 = cost; }
        else if (c_idx == 8u) { c8 = cost; }

        if (cost < best) {
            best = cost;
            bix = ix;
            biy = iy;
        }
    }

    var fx = f32(px + i32(bix) - radius);
    var fy = f32(py + i32(biy) - radius);
    if (parabolic && side == 3u && best < 1e29) {
        if (bix == 1u) {
            var cl = c0; var cc = c1; var cr = c2;
            if (biy == 1u) { cl = c3; cc = c4; cr = c5; }
            else if (biy == 2u) { cl = c6; cc = c7; cr = c8; }
            let denom = cl - 2.0 * cc + cr;
            if (cl < 1e29 && cr < 1e29 && denom > 1e-12) {
                fx += clamp(0.5 * (cl - cr) / denom, -0.5, 0.5);
            }
        }
        if (biy == 1u) {
            var cu = c0; var cc = c3; var cd = c6;
            if (bix == 1u) { cu = c1; cc = c4; cd = c7; }
            else if (bix == 2u) { cu = c2; cc = c5; cd = c8; }
            let denom = cu - 2.0 * cc + cd;
            if (cu < 1e29 && cd < 1e29 && denom > 1e-12) {
                fy += clamp(0.5 * (cu - cd) / denom, -0.5, 0.5);
            }
        }
    }
    bm_out[tile_idx] = vec2<f32>(fx, fy);
}

// =========================================================================
// Pass 6: 3x3 component-wise median filter on coarse flow levels
// =========================================================================

@group(0) @binding(0) var<uniform> u_med: Uniforms;
@group(0) @binding(1) var<storage, read> med_src: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> med_dst: array<vec2<f32>>;

@compute @workgroup_size(16, 16, 1)
fn median_filter_flow(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gw = u_med.u0.z;
    let gh = u_med.u0.w;
    if (gid.x >= gw || gid.y >= gh) {
        return;
    }
    let gx = i32(gid.x);
    let gy = i32(gid.y);
    let gwi = i32(gw);
    let ghi = i32(gh);
    let xm = u32(clamp(gx - 1, 0, gwi - 1));
    let xc = u32(gx);
    let xp = u32(clamp(gx + 1, 0, gwi - 1));
    let ym = u32(clamp(gy - 1, 0, ghi - 1)) * gw;
    let yc = u32(gy) * gw;
    let yp = u32(clamp(gy + 1, 0, ghi - 1)) * gw;

    let f0 = med_src[ym + xm]; let f1 = med_src[ym + xc]; let f2 = med_src[ym + xp];
    let f3 = med_src[yc + xm]; let f4 = med_src[yc + xc]; let f5 = med_src[yc + xp];
    let f6 = med_src[yp + xm]; let f7 = med_src[yp + xc]; let f8 = med_src[yp + xp];

    let mx = median9(f0.x, f1.x, f2.x, f3.x, f4.x, f5.x, f6.x, f7.x, f8.x);
    let my = median9(f0.y, f1.y, f2.y, f3.y, f4.y, f5.y, f6.y, f7.y, f8.y);
    med_dst[yc + xc] = vec2<f32>(mx, my);
}

// =========================================================================
// Pass 7: Finest-level inverse-compositional Lucas-Kanade (`lk_refine`)
// =========================================================================
// 1 thread per tile (zero barriers, per-tile early exit on convergence,
// single-pass anchor-subtracted residual leaving (du, dv) mathematically exact).

@group(0) @binding(0) var<uniform> u_lk: Uniforms;
@group(0) @binding(1) var<storage, read> lk_ref_img: array<f32>;
@group(0) @binding(2) var<storage, read> lk_alt_img: array<f32>;
@group(0) @binding(3) var<storage, read> lk_tiles: array<LkTile>;
@group(0) @binding(4) var<storage, read> lk_conf: array<f32>;
@group(0) @binding(5) var<storage, read> lk_init: array<vec2<f32>>;
@group(0) @binding(6) var<storage, read_write> lk_out: array<vec2<f32>>;

fn sample_lk_alt(w: u32, h: u32, x: f32, y: f32) -> f32 {
    let cx = clamp(x, 0.0, f32(w - 1u));
    let cy = clamp(y, 0.0, f32(h - 1u));
    let x0 = min(u32(floor(cx)), w - 1u);
    let y0 = min(u32(floor(cy)), h - 1u);
    let x1 = min(x0 + 1u, w - 1u);
    let y1 = min(y0 + 1u, h - 1u);
    let ax = cx - f32(x0);
    let ay = cy - f32(y0);
    let r0 = y0 * w;
    let r1 = y1 * w;
    let v00 = lk_alt_img[r0 + x0];
    let v10 = lk_alt_img[r0 + x1];
    let v01 = lk_alt_img[r1 + x0];
    let v11 = lk_alt_img[r1 + x1];
    return ((v00 * (1.0 - ax) + v10 * ax) * (1.0 - ay))
        + ((v01 * (1.0 - ax) + v11 * ax) * ay);
}

@compute @workgroup_size(16, 16, 1)
fn lk_refine(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_lk.u0.x;
    let h = u_lk.u0.y;
    let gw = u_lk.u0.z;
    let gh = u_lk.u0.w;
    let gx = gid.x;
    let gy = gid.y;
    if (gx >= gw || gy >= gh) {
        return;
    }
    let tile_idx = gy * gw + gx;
    let init_f = lk_init[tile_idx];
    let tile_m = lk_tiles[tile_idx];
    if (lk_conf[tile_idx] <= 0.0 || tile_m.m1.z <= 0.5) {
        lk_out[tile_idx] = init_f;
        return;
    }

    let t = u_lk.u1.x;
    let step = u_lk.u1.y;
    let iters = u_lk.u1.z;
    let max_flow = u_lk.f0.x;

    let ox = gx * step;
    let oy = gy * step;
    let x0 = max(ox, 1u);
    let y0 = max(oy, 1u);
    let x1 = min(ox + t, w - 1u);
    let y1 = min(oy + t, h - 1u);
    if (x1 <= x0 || y1 <= y0) {
        lk_out[tile_idx] = init_f;
        return;
    }

    var u_val = init_f.x;
    var v_val = init_f.y;
    var ok = true;
    let wi = i32(w);
    let hi = i32(h);

    for (var it = 0u; it < iters; it++) {
        let u_floor = floor(u_val);
        let v_floor = floor(v_val);
        let dx = i32(u_floor);
        let dy = i32(v_floor);
        let interior = is_finite_f32(u_val)
            && is_finite_f32(v_val)
            && (i32(x0) + dx >= 0)
            && (i32(x1 - 1u) + dx <= wi - 2)
            && (i32(y0) + dy >= 0)
            && (i32(y1 - 1u) + dy <= hi - 2);

        var b0 = 0.0;
        var b1 = 0.0;
        var b2 = 0.0;

        if (interior) {
            let ax = u_val - u_floor;
            let ay = v_val - v_floor;
            let w00 = (1.0 - ax) * (1.0 - ay);
            let w10 = ax * (1.0 - ay);
            let w01 = (1.0 - ax) * ay;
            let w11 = ax * ay;
            let ax0 = u32(i32(x0) + dx);
            let ay0 = u32(i32(y0) + dy);
            let a_first = w00 * lk_alt_img[ay0 * w + ax0]
                + w10 * lk_alt_img[ay0 * w + ax0 + 1u]
                + w01 * lk_alt_img[(ay0 + 1u) * w + ax0]
                + w11 * lk_alt_img[(ay0 + 1u) * w + ax0 + 1u];
            let e_anchor = a_first - lk_ref_img[y0 * w + x0];

            for (var yy = y0; yy < y1; yy++) {
                let ay_row = u32(i32(yy) + dy);
                let a_off0 = ay_row * w + ax0;
                let a_off1 = a_off0 + w;
                let r_row = yy * w;
                let len = x1 - x0;
                for (var i = 0u; i < len; i++) {
                    let r_off = r_row + x0 + i;
                    let sample = w00 * lk_alt_img[a_off0 + i]
                        + w10 * lk_alt_img[a_off0 + i + 1u]
                        + w01 * lk_alt_img[a_off1 + i]
                        + w11 * lk_alt_img[a_off1 + i + 1u];
                    let ec = (sample - lk_ref_img[r_off]) - e_anchor;
                    let grx = 0.5 * (lk_ref_img[r_off + 1u] - lk_ref_img[r_off - 1u]);
                    let gry = 0.5 * (lk_ref_img[r_off + w] - lk_ref_img[r_off - w]);
                    b0 += grx * ec;
                    b1 += gry * ec;
                    b2 -= ec;
                }
            }
        } else {
            let e_anchor = sample_lk_alt(w, h, f32(x0) + u_val, f32(y0) + v_val)
                - lk_ref_img[y0 * w + x0];
            for (var yy = y0; yy < y1; yy++) {
                let r_row = yy * w;
                let fy = f32(yy) + v_val;
                for (var xx = x0; xx < x1; xx++) {
                    let r_off = r_row + xx;
                    let ec = (sample_lk_alt(w, h, f32(xx) + u_val, fy) - lk_ref_img[r_off]) - e_anchor;
                    let grx = 0.5 * (lk_ref_img[r_off + 1u] - lk_ref_img[r_off - 1u]);
                    let gry = 0.5 * (lk_ref_img[r_off + w] - lk_ref_img[r_off - w]);
                    b0 += grx * ec;
                    b1 += gry * ec;
                    b2 -= ec;
                }
            }
        }

        let du = tile_m.m0.x * b0 + tile_m.m0.y * b1 + tile_m.m0.z * b2;
        let dv = tile_m.m0.w * b0 + tile_m.m1.x * b1 + tile_m.m1.y * b2;
        u_val -= du;
        v_val -= dv;
        if (!is_finite_f32(u_val) || !is_finite_f32(v_val) || abs(u_val) > max_flow || abs(v_val) > max_flow) {
            ok = false;
            break;
        }
        if (du * du + dv * dv < 1e-6) {
            break;
        }
    }

    if (ok) {
        lk_out[tile_idx] = vec2<f32>(u_val, v_val);
    } else {
        lk_out[tile_idx] = init_f;
    }
}

// =========================================================================
// Pass 8: Noise-unbiased per-tile Global vs. TileFlow arbitration
// =========================================================================
// 1 thread per tile (zero barriers, single-pass anchor-subtracted variance).

@group(0) @binding(0) var<uniform> u_arb: Uniforms;
@group(0) @binding(1) var<storage, read> arb_ref: array<f32>;
@group(0) @binding(2) var<storage, read> arb_alt: array<f32>;
@group(0) @binding(3) var<storage, read> arb_conf_raw: array<f32>;
@group(0) @binding(4) var<storage, read_write> arb_flow: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read_write> arb_conf: array<f32>;

fn sample_arb_alt(w: u32, h: u32, x: f32, y: f32) -> f32 {
    let cx = clamp(x, 0.0, f32(w - 1u));
    let cy = clamp(y, 0.0, f32(h - 1u));
    let x0 = min(u32(floor(cx)), w - 1u);
    let y0 = min(u32(floor(cy)), h - 1u);
    let x1 = min(x0 + 1u, w - 1u);
    let y1 = min(y0 + 1u, h - 1u);
    let ax = cx - f32(x0);
    let ay = cy - f32(y0);
    let r0 = y0 * w;
    let r1 = y1 * w;
    let v00 = arb_alt[r0 + x0];
    let v10 = arb_alt[r0 + x1];
    let v01 = arb_alt[r1 + x0];
    let v11 = arb_alt[r1 + x1];
    return ((v00 * (1.0 - ax) + v10 * ax) * (1.0 - ay))
        + ((v01 * (1.0 - ax) + v11 * ax) * ay);
}

@compute @workgroup_size(16, 16, 1)
fn arbitrate_global(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_arb.u0.x;
    let h = u_arb.u0.y;
    let gw = u_arb.u0.z;
    let gh = u_arb.u0.w;
    let gx = gid.x;
    let gy = gid.y;
    if (gx >= gw || gy >= gh) {
        return;
    }
    let tile_idx = gy * gw + gx;
    let f_in = arb_flow[tile_idx];
    let u_val = f_in.x;
    let v_val = f_in.y;
    if (!is_finite_f32(u_val) || !is_finite_f32(v_val)) {
        arb_flow[tile_idx] = vec2<f32>(0.0, 0.0);
        arb_conf[tile_idx] = 0.0;
        return;
    }
    let mag = length(f_in);
    if (mag < 1e-4) {
        return;
    }

    let t = u_arb.u1.x;
    let step = u_arb.u1.y;
    let use_textured_mask = u_arb.u1.z != 0u;
    let rvar = max(u_arb.f0.x, 1e-12);
    let avar = max(u_arb.f0.y, 1e-12);
    let pair_var = rvar + avar;

    let ox = gx * step;
    let oy = gy * step;
    let x1 = min(ox + t, w);
    let y1 = min(oy + t, h);
    if (x1 <= ox || y1 <= oy) {
        arb_flow[tile_idx] = vec2<f32>(0.0, 0.0);
        arb_conf[tile_idx] = 0.0;
        return;
    }
    let len = x1 - ox;
    let n = (y1 - oy) * len;
    if (n < 16u) {
        arb_flow[tile_idx] = vec2<f32>(0.0, 0.0);
        arb_conf[tile_idx] = 0.0;
        return;
    }

    let u_floor = floor(u_val);
    let v_floor = floor(v_val);
    let ax = u_val - u_floor;
    let ay = v_val - v_floor;
    let dx = i32(u_floor);
    let dy = i32(v_floor);
    let wi = i32(w);
    let hi = i32(h);
    let interior = (i32(ox) + dx >= 0)
        && (i32(x1 - 1u) + dx <= wi - 2)
        && (i32(oy) + dy >= 0)
        && (i32(y1 - 1u) + dy <= hi - 2);

    var sg = 0.0;
    var srg = 0.0;
    var sf = 0.0;
    var srf = 0.0;
    var valid_n = 0u;

    if (interior) {
        let w00 = (1.0 - ax) * (1.0 - ay);
        let w10 = ax * (1.0 - ay);
        let w01 = (1.0 - ax) * ay;
        let w11 = ax * ay;
        let ax0 = u32(i32(ox) + dx);
        let ay0 = u32(i32(oy) + dy);
        let r_first = arb_ref[oy * w + ox];
        let dg_anchor = arb_alt[oy * w + ox] - r_first;
        let af_first = w00 * arb_alt[ay0 * w + ax0]
            + w10 * arb_alt[ay0 * w + ax0 + 1u]
            + w01 * arb_alt[(ay0 + 1u) * w + ax0]
            + w11 * arb_alt[(ay0 + 1u) * w + ax0 + 1u];
        let df_anchor = af_first - r_first;

        for (var yy = oy; yy < y1; yy++) {
            let ay_row = u32(i32(yy) + dy);
            let a_off0 = ay_row * w + ax0;
            let a_off1 = a_off0 + w;
            let r_off = yy * w + ox;
            for (var i = 0u; i < len; i++) {
                let rv = arb_ref[r_off + i];
                let dg = (arb_alt[r_off + i] - rv) - dg_anchor;
                sg += dg * dg;
                srg += dg;
                let sample = w00 * arb_alt[a_off0 + i]
                    + w10 * arb_alt[a_off0 + i + 1u]
                    + w01 * arb_alt[a_off1 + i]
                    + w11 * arb_alt[a_off1 + i + 1u];
                let df = (sample - rv) - df_anchor;
                sf += df * df;
                srf += df;
            }
        }
        valid_n = n;
    } else {
        let max_x = f32(w - 1u);
        let max_y = f32(h - 1u);
        var dg_anchor = 0.0;
        var df_anchor = 0.0;
        for (var yy = oy; yy < y1; yy++) {
            let fy = f32(yy) + v_val;
            if (fy < 0.0 || fy > max_y) {
                continue;
            }
            let r_row = yy * w;
            for (var xx = ox; xx < x1; xx++) {
                let fx = f32(xx) + u_val;
                if (fx < 0.0 || fx > max_x) {
                    continue;
                }
                let off = r_row + xx;
                let rv = arb_ref[off];
                let dg_raw = arb_alt[off] - rv;
                let df_raw = sample_arb_alt(w, h, fx, fy) - rv;
                if (valid_n == 0u) {
                    dg_anchor = dg_raw;
                    df_anchor = df_raw;
                }
                let dg = dg_raw - dg_anchor;
                let df = df_raw - df_anchor;
                sg += dg * dg;
                srg += dg;
                sf += df * df;
                srf += df;
                valid_n += 1u;
            }
        }
        if (valid_n < (n / 2u) || valid_n == 0u) {
            arb_flow[tile_idx] = vec2<f32>(0.0, 0.0);
            arb_conf[tile_idx] = 0.0;
            return;
        }
    }

    let nf = f32(valid_n);
    let mse_g = max((sg - srg * srg / nf) / nf, 0.0);
    let mse_f = max((sf - srf * srf / nf) / nf, 0.0);

    let s_bilin = ((1.0 - ax) * (1.0 - ax) + ax * ax) * ((1.0 - ay) * (1.0 - ay) + ay * ay);
    let adj_f = mse_f + (1.0 - s_bilin) * avar;

    let slack = 0.08 * pair_var + 0.02 * mse_g;
    let excess = max(adj_f - mse_g, 0.0);
    var keep_worse = 1.0;
    if (excess > slack) {
        let ut = clamp((excess - slack) / max(3.0 * slack, 1e-12), 0.0, 1.0);
        keep_worse = 1.0 - ut * ut * (3.0 - 2.0 * ut);
    }

    let check_jump = !use_textured_mask || (arb_conf_raw[tile_idx] > 0.0);
    var keep_jump = 1.0;
    if (check_jump && mag > 0.6) {
        let j = clamp((mag - 0.6) / 0.6, 0.0, 1.0);
        let jump_gate = j * j * (3.0 - 2.0 * j);
        let gain = (mse_g - adj_f) / max(mse_g, pair_var);
        let g = clamp((gain - 0.03) / 0.09, 0.0, 1.0);
        let gain_ok = g * g * (3.0 - 2.0 * g);
        keep_jump = 1.0 - jump_gate * (1.0 - gain_ok);
    }

    let keep = min(keep_worse, keep_jump);
    if (keep < 1.0) {
        arb_flow[tile_idx] = f_in * keep;
        arb_conf[tile_idx] = arb_conf[tile_idx] * keep;
    }
}

// =========================================================================
// Pass 9: Flow regularization (`regularize_flow`: mag prior, nconv, outlier, blend)
// =========================================================================

@group(0) @binding(0) var<uniform> u_reg: Uniforms;
@group(0) @binding(1) var<storage, read> reg_flow_a: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> reg_flow_b: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read> reg_conf_in: array<f32>;
@group(0) @binding(4) var<storage, read_write> reg_flow_out: array<vec2<f32>>;
@group(0) @binding(5) var<storage, read_write> reg_conf_out: array<f32>;

@compute @workgroup_size(16, 16, 1)
fn reg_mag_prior(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gw = u_reg.u0.z;
    let gh = u_reg.u0.w;
    if (gid.x >= gw || gid.y >= gh) {
        return;
    }
    let idx = gid.y * gw + gid.x;
    let mag = length(reg_flow_a[idx]);
    let s = mag / 2.5;
    reg_conf_out[idx] = reg_conf_in[idx] / (1.0 + s * s);
}

@compute @workgroup_size(16, 16, 1)
fn reg_outlier_damp(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gw = u_reg.u0.z;
    let gh = u_reg.u0.w;
    if (gid.x >= gw || gid.y >= gh) {
        return;
    }
    let idx = gid.y * gw + gid.x;
    let dev = length(reg_flow_a[idx] - reg_flow_b[idx]);
    let s = dev / 0.35;
    reg_conf_out[idx] = reg_conf_out[idx] * exp(-(s * s));
}

@compute @workgroup_size(16, 16, 1)
fn reg_blend(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gw = u_reg.u0.z;
    let gh = u_reg.u0.w;
    if (gid.x >= gw || gid.y >= gh) {
        return;
    }
    let idx = gid.y * gw + gid.x;
    let c = reg_conf_in[idx];
    let f = reg_flow_a[idx];
    let fl = reg_flow_b[idx];
    reg_flow_out[idx] = c * f + (1.0 - c) * fl;
}

@group(0) @binding(0) var<uniform> u_nc: Uniforms;
@group(0) @binding(1) var<storage, read> nc_flow: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read> nc_conf: array<f32>;
@group(0) @binding(3) var<storage, read_write> nc_tmp: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> nc_out: array<vec2<f32>>;

@compute @workgroup_size(16, 16, 1)
fn nconv_h(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gw = u_nc.u0.z;
    let gh = u_nc.u0.w;
    if (gid.x >= gw || gid.y >= gh) {
        return;
    }
    let gx = i32(gid.x);
    let gwi = i32(gw);
    let row = gid.y * gw;
    var su = 0.0;
    var sv = 0.0;
    var sw = 0.0;
    for (var d = -6; d <= 6; d++) {
        let xx = gx + d;
        if (xx >= 0 && xx < gwi) {
            let wt = gaussian_tap(d);
            let j = row + u32(xx);
            let c = nc_conf[j];
            let f = nc_flow[j];
            su += wt * (f.x * c);
            sv += wt * (f.y * c);
            sw += wt * c;
        }
    }
    nc_tmp[row + gid.x] = vec4<f32>(su, sv, sw, 0.0);
}

@compute @workgroup_size(16, 16, 1)
fn nconv_v(@builtin(global_invocation_id) gid: vec3<u32>) {
    let gw = u_nc.u0.z;
    let gh = u_nc.u0.w;
    if (gid.x >= gw || gid.y >= gh) {
        return;
    }
    let gy = i32(gid.y);
    let ghi = i32(gh);
    var su = 0.0;
    var sv = 0.0;
    var sw = 0.0;
    for (var d = -6; d <= 6; d++) {
        let yy = gy + d;
        if (yy >= 0 && yy < ghi) {
            let wt = gaussian_tap(d);
            let v = nc_tmp[u32(yy) * gw + gid.x];
            su += wt * v.x;
            sv += wt * v.y;
            sw += wt * v.z;
        }
    }
    let bu = su * G_INV_PEAK;
    let bv = sv * G_INV_PEAK;
    let wsum = sw * G_INV_PEAK;
    let denom = wsum + 0.5;
    nc_out[gid.y * gw + gid.x] = vec2<f32>(bu / denom, bv / denom);
}
