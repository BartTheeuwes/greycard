// The viewport: the engine's linear Rec.2020 image drawn at a zoom and
// center, exposure applied, a display tone curve with a shoulder (or a
// clip, for a picture already rendered for a display) in the working
// space, then the matrix
// to linear sRGB and the sRGB encoding. The target is plain 8-bit:
// Slint's renderer treats every texture as encoded bytes and writes
// them to a non-sRGB surface unchanged, so an sRGB-format target would
// be decoded on the way in and shown a gamma too dark.
//
// `tone_agx` and the `agx_` functions, Blender's AgX with its Punchy
// look, are ported from darktable's AgX module, `src/iop/agx.c`,
// GPL-3.0-or-later, written by Kofa in 2025, copyright (C) 2025-2026
// darktable developers, with Blender's parameters (Eary Chow's formation
// on Troy Sobotka's AgX), and `agx_shadows` from OpenColorIO's
// GradingToneTransform, BSD-3-Clause, copyright Contributors to the
// OpenColorIO Project, whose notice `agx.rs` carries and which covers
// that function here; the two rails are darktable's GPL
// `_compress_into_gamut`, Eary Chow's method as darktable ported it, and
// nothing is taken from his own repository; `agx.rs` says what was taken
// and what departs.
//
// `tone_profile`, a camera profile's own tone curve, is the method the
// DNG specification describes for `ProfileToneCurve` (Adobe's); the
// code is ours, written from the specification, as `profile_tone.rs`
// and `tone_curve.rs` are.
//
// The curvature model of the linear gradient in `shape_at` (edge
// distance d = y0 - c * x0^2) is the idea used by darktable's gradient
// mask; the formula alone, no code of it.

struct Params {
    view: vec2<f32>,
    image: vec2<f32>,
    center: vec2<f32>,
    // The rectangle of the leveled plane on show; the plane's size;
    // the rows of the matrix taking a point of the plane about its
    // center to the source about its (`Geometry::matrix`); the
    // perspective's row in persp.xy (`Geometry::perspective`), and in
    // persp.z whether a frame pixel off the source is black
    // (`View::empty_black`), in persp.w whether the alpha is the
    // picture's share of the pixel (`View::weigh_share`); and whether that lands between pixels
    // (cubic.x).
    frame_origin: vec2<f32>,
    frame_size: vec2<f32>,
    plane: vec2<f32>,
    turn0: vec2<f32>,
    turn1: vec2<f32>,
    persp: vec4<f32>,
    cubic: vec4<f32>,
    // x: clipping warning bitmask (1 = shadows, 2 = highlights, 3 = both).
    // y: Alt+drag clipping view (`View::clipping`, 0 = off, 1 = highlights,
    // 2 = shadows). (cubic.z: the source is
    // encoded sRGB already, the camera's JPEG, and takes the second
    // path below, to the display table and nowhere else. cubic.w: 1 the
    // scopes' analysis draw, which stops at the export space's encoded
    // values and goes through no table; 2 to 4 an analysis draw that
    // stops where the curves take the picture in, 2 before every
    // curve, 3 after the locals' curves and before the global one, 4
    // after every point curve and before the color curves (`Tap`).)
    clip: vec4<f32>,
    zoom: f32,
    // Stops.
    exposure: f32,
    // After the shape: 0 the display curve per channel, for a raw; 1 a
    // clip, for a picture already rendered for a display
    // (`finish::Source`); 2 AgX, for a raw (`agx.rs`).
    curve: f32,
    // Slope at mid grey relative to the base curve's.
    contrast: f32,
    // Stops of shift by the guide plane's luminance, and the black
    // point as a fraction of mid grey; `finish.rs` says where each acts.
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    // The color mixer is on.
    mixer: f32,
    // The color curves shift something.
    shaded: f32,
    // How many local adjustments, and which one's mask to paint over
    // the picture (its index plus one; nothing at zero).
    locals: f32,
    show_mask: f32,
    // Global vibrance and saturation, in the same pass as the mixer.
    color: f32,
    saturation: f32,
    vibrance: f32,
    // Quarter turns clockwise the source texture stands behind the
    // source the view is in: a frame turned whose develop at the new
    // turn is still on the way. `image` is the view's source's size,
    // its own full size even where the texture holds it reduced (a
    // picture past the device's textures); the texture is read through
    // `texel_at`, then `to_texture`. Also keeps m0 16-byte aligned.
    source_turn: f32,
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    // The white balance preview: rows of a working-space matrix that
    // takes the develop's white point to the panel's, until the exact
    // develop lands.
    w0: vec4<f32>,
    w1: vec4<f32>,
    w2: vec4<f32>,
    // The working space to Oklab's LMS and back, rows.
    ok_in0: vec4<f32>,
    ok_in1: vec4<f32>,
    ok_in2: vec4<f32>,
    ok_out0: vec4<f32>,
    ok_out1: vec4<f32>,
    ok_out2: vec4<f32>,
    // The mixer's hue shift (degrees), chroma change and lightness
    // change for each of eight bands, two vec4s each.
    mix_hue0: vec4<f32>,
    mix_hue1: vec4<f32>,
    mix_sat0: vec4<f32>,
    mix_sat1: vec4<f32>,
    mix_lum0: vec4<f32>,
    mix_lum1: vec4<f32>,
    // Amount in stops, midpoint, feather, roundness (`vignette.rs`).
    vignette: vec4<f32>,
    // Amount, the lattice's level and the way through its octave,
    // then the kind's character (`grain.rs`): radius; spread, floor,
    // tint, norm.
    grain0: vec4<f32>,
    grain1: vec4<f32>,
    // The Roughness (`Grain::rough`, `Rough::shader`): how far the
    // crystals are drawn alike, pulled to their places, and the factor
    // on the fading candidates' weight, and the scale on the field;
    // how far they gather into clusters, and the clusters' pitch. At
    // the default 0, 0, 1, 1; 0, 1.
    grain2: vec4<f32>,
    grain3: vec4<f32>,
    // The canvas outside the frame: a UI color (`Theme`'s, the
    // panel's choice), already encoded, so it skips the display
    // table below rather than going through it.
    canvas: vec4<f32>,
    // The black and white conversion: its switch in x, its strength
    // in y, and the eight bands' weights in two vec4s (`bw.rs`).
    // Global only: a local adjustment carries none.
    bw: vec4<f32>,
    bw_w0: vec4<f32>,
    bw_w1: vec4<f32>,
    // The tint as a vector, its amount in its hue's direction, in xy
    // (`tint.rs`): what the global look's and each local's add as.
    tint: vec4<f32>,
    // The tone equalizer's guide plane: in xy the source pixels
    // its texture covers, which is its size times the pixels to a
    // texel, which `guide_at` reads the pixels to a texel from and then
    // interpolates by texel as `Guide::at` in `finish.rs` does; in z
    // whether there is one to read.
    guide: vec4<f32>,
    // The frame's own range, its median and top in scene stops over
    // mid grey, in xy (`Guide::range`): where the highlights ramp sits,
    // as `highlights_span` in `finish.rs` places it. A typical frame's
    // when there is no plane. In z a merge's headroom, the stops it
    // keeps over display white (`Kept` in `finish.rs`); none otherwise. In
    // w the stops a film took of the scene, which the regions are read
    // at (`Source::region_stops`); none otherwise.
    frame_range: vec4<f32>,
    // The target pixel this view's top left corner sits at: nonzero
    // for a view drawn into a part of the target, the compare view's
    // tiles.
    tile: vec4<f32>,
    // The look table (`greycard_core::lut`): its strength in x, its
    // nodes an axis in y, which transfer function its input is in in
    // z (0 sRGB, 1 Rec.709, 2 linear, 3 a plain gamma) and that
    // gamma in w. Nothing at a strength of zero, which is also what a
    // view with no look is given.
    look: vec4<f32>,
    // The input value its first and last nodes stand for, per
    // channel: a `.cube`'s DOMAIN_MIN and DOMAIN_MAX. In look_min.w 1
    // for a grey table (`lut::Look::is_grey`), 0 otherwise.
    look_min: vec4<f32>,
    look_max: vec4<f32>,
    // The working space to the table's primaries, linear, rows, and
    // back again (`lut::Look::to_lut` and `from_lut`).
    look_in0: vec4<f32>,
    look_in1: vec4<f32>,
    look_in2: vec4<f32>,
    look_out0: vec4<f32>,
    look_out1: vec4<f32>,
    look_out2: vec4<f32>,
    // The range masks: in x what a live shape reads, so it is sampled
    // once here: 0 nothing, 1 the lightness, 2 the color too (the
    // mean about the pixel); in y draw the shown mask's weight alone,
    // as grey, for measuring it against `Local::weight_sampled`; in z
    // the sample's exposure, the global one without the baseline; in
    // w which local's mask the scopes weigh by (its index plus one;
    // nothing at zero), whose coverage then goes out in the alpha for
    // `scope.wgsl` to read. Only the scopes' analysis draw sets it.
    range: vec4<f32>,
    // The masks' Detail (`detail.rs`): the airlight in xyz and in w
    // whether there are planes to read; Texture's and Clarity's gains,
    // the dehaze's full strength and its floor on the transmission;
    // the develop's clip level in x (none under zero), where the fade
    // toward it starts, as a share of it, in y, Structure's gain in z,
    // and in w the sharpen's pedestal when there is a sharpen's delta
    // to read (`sharpen::apply_delta`), none at zero, negated when the
    // picture was never sharpened, where a mask's share is held at
    // zero from below (`DetailMeta::sharpened`).
    detail: vec4<f32>,
    detail_k: vec4<f32>,
    detail_clip: vec4<f32>,
    // The display curve's white where the frame's baseline puts the
    // sensor's clip (`finish::White`): in scene light in x, in stops
    // over mid grey in y, the shoulder's gain there in z, and AgX's
    // shoulder scale in w.
    white: vec4<f32>,
    // AgX fitted to that white (`agx::shader_params`): its gain, its
    // range, its pivot and its toe scale.
    agx: vec4<f32>,
    // In x whether the range masks read `range_src` rather than the
    // source.
    range_sample: vec4<f32>,
    // In x the taps a side `footprint_mean` averages over a target
    // pixel below 1:1 (`minify::taps`); one, the single tap at the
    // pixel's center, at 1:1 and above. In y the whole factor the
    // source went up reduced by, past the device's textures; one for
    // a picture that went up whole (`to_texture`). In z the side the
    // blocks snap to, 0 where none are drawn (`magnify::blocked`). In
    // w a picture pixel's side in frame pixels past 1:1, 0 at 1:1 and
    // below: the grain is read at those pixels' centers (`magnify`).
    minify: vec4<f32>,
    // In x the midtones, stops of shift by the guide plane's
    // luminance as the highlights and shadows are; `finish.rs` says
    // where it acts. In y the picture's acting grain Amount, 0 to 2,
    // which the masks' Amounts add to (`Grain::drawn`, `grain_share`).
    // Over a film's print, w is 1 and z is where the white point
    // pivots, as `Source::whites_pivot` in `finish.rs` places it.
    tone: vec4<f32>,
    // The output sharpen (`output_sharpen.rs`): the picture's amount
    // (none while its section is off and a mask's share runs it) in x,
    // in y whether the last pass paints where it acts (Show mask), and
    // in w the draw's part in it: 0 none, 1 the first pass, which
    // writes the encoded luminance and stops, 2 the last, which reads
    // its blurs across (`osharp_across`) and sharpens.
    osharp: vec4<f32>,
    // The blurs' taps: their spacing in target pixels (a source pixel
    // apart above 1:1, one target pixel below) in x, the blurs' count
    // in y, in z the margin the luminance is drawn with past each side
    // of the target (the widest blur's reach), and the terms' count in
    // w (`output_sharpen::Plan`).
    osharp_taps: vec4<f32>,
    // Each blur's standard deviation in target pixels (the radius,
    // times the zoom past 1:1) and its taps a side, a layer of
    // `osharp_across` a lane.
    osharp_sigma: vec4<f32>,
    osharp_n: vec4<f32>,
    // Each term's threshold and the layer it reads, -1 for none: term
    // 0 the picture's, then the masks' own settings.
    osharp_threshold: vec4<f32>,
    osharp_reads: vec4<f32>,
    // The camera profile's tone curve when it renders (curve 3): the
    // gain its offset puts on before it in x, and the working space to
    // linear ProPhoto and back, rows (`profile_tone.rs`).
    profile: vec4<f32>,
    pro_in0: vec4<f32>,
    pro_in1: vec4<f32>,
    pro_in2: vec4<f32>,
    pro_out0: vec4<f32>,
    pro_out1: vec4<f32>,
    pro_out2: vec4<f32>,
    // In x 1 where the vignette acts on the picture as shown, after
    // the look table, rather than in the exposure (`vignette::Place`);
    // its center in y and z, as fractions of the frame.
    vignette_place: vec4<f32>,
    // The output's op (`Gamut`, `gamut_output`): the rail's on, knee,
    // limit, and the bound's soft share; the bound's on, onset, and
    // asymptote; the roll's knee and limit, the onset, and the early
    // out's share.
    g_rail: vec4<f32>,
    g_bound: vec4<f32>,
    g_roll: vec4<f32>,
    // The working space to linear sRGB and back, rows: the rail's.
    g_srgb0: vec4<f32>,
    g_srgb1: vec4<f32>,
    g_srgb2: vec4<f32>,
    g_unsrgb0: vec4<f32>,
    g_unsrgb1: vec4<f32>,
    g_unsrgb2: vec4<f32>,
    // The output back to the working space, and cone space to the
    // output, rows.
    g_from0: vec4<f32>,
    g_from1: vec4<f32>,
    g_from2: vec4<f32>,
    g_lms0: vec4<f32>,
    g_lms1: vec4<f32>,
    g_lms2: vec4<f32>,
    // Cone space to the look table's primaries, rows: its cube's.
    g_cube0: vec4<f32>,
    g_cube1: vec4<f32>,
    g_cube2: vec4<f32>,
    // The texels `wide_mean` is read at, lowest (xy) and highest (zw):
    // none while it does not hold this draw's (`wide_held`).
    wide_box: vec4<f32>,
    // The picture pixels the grain past 1:1 was drawn ahead for in
    // `grain_ahead` (`fs_grain`), lowest (xy) and highest (zw); none
    // (lowest past highest) where it was not.
    grain_box: vec4<f32>,
    // What is read past the picture's edge (`greycard_render::edges`):
    // the size in `edge_strips`' texels of the picture its strips stand
    // round, in xy; in z the texels of `src` one of those stands for; and
    // in w 1 for the strips, 2 for the picture mirrored, which stands in
    // for them, and 0 for neither.
    edge_size: vec4<f32>,
    // How far they reach past the picture's left, top, right, and bottom,
    // in the texels of `edge_strips`; without end for the mirror.
    edge_reach: vec4<f32>,
    // The frame positions they are shown within, lowest (xy) and highest
    // (zw): the crop, while the frame is the turned source's bounds.
    edge_within: vec4<f32>,
};

// A local adjustment: its look's parameters as the global ones are
// held, and its mask as a run of shapes. Its tables are at
// `local_tables[index * 512 ..]`, laid out as `curves`.
struct Local {
    exposure: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    mixer: f32,
    shaded: f32,
    shapes_start: u32,
    shapes_count: u32,
    invert: u32,
    enabled: u32,
    color: f32,
    saturation: f32,
    vibrance: f32,
    // Its own Sharpen, the share of the sharpen's delta it puts on:
    // nothing while its Detail is off.
    sharpen: f32,
    // This adjustment's tint as a vector, in xy; its grain Amount in z,
    // nothing while its Grain is off (`Baked::grain`).
    tint: vec4<f32>,
    // Its own Texture, Clarity, and Dehaze amounts, in xyz, and its
    // Structure in w: nothing while its section is off.
    detail: vec4<f32>,
    // Its own white balance: the rows of the working-space matrix that
    // takes the developed picture to it, in xyz, and in white0.w
    // whether it has one (`Baked::white` in `finish.rs`).
    white0: vec4<f32>,
    white1: vec4<f32>,
    white2: vec4<f32>,
    mix_hue0: vec4<f32>,
    mix_hue1: vec4<f32>,
    mix_sat0: vec4<f32>,
    mix_sat1: vec4<f32>,
    mix_lum0: vec4<f32>,
    mix_lum1: vec4<f32>,
    // Its own midtones, in x; its Opacity, in y, which scales the
    // weight its look goes on by, and the red the overlay shows it in;
    // its share of the output sharpen's amount, in z, which under zero
    // scales the picture's and over it adds: nothing while its Detail
    // is off.
    tone: vec4<f32>,
};

// A mask's shape, as `mask.rs` has it: kind 0 is linear (a: from,
// to; b.x its bend, zero when straight), kind 1 radial (a: center, radii; b: angle in radians,
// feather), kind 2 a brush (its layer of `brushes`, or of
// `wide_rasters` where `wide` says so, its raster's aspect in b.x and
// its size in texels in b.yz), kind 3 a raster not made yet; kind 4 a
// luminance window (a: low, high, their feathers), kind 5 a color
// window (a: hue in degrees, half its width, the hue's feather, the
// chroma floor; b.x the floor's feather); kind 6 a brush that paints
// on the mask and has cut, read as kind 2 is, its paint in its layer
// and its cut in the next, joined in `mask_at`; kind 7 a depth window
// (a: near, far, and their feathers; b as kind 2's) over the frame's
// depth map, its high bytes in its layer and its low ones in the next.
// The low two bits of the
// flags are the mode (0 adds, 1 subtracts, 2 intersects); bit 2
// inverts.
struct Shape {
    kind: u32,
    flags: u32,
    layer: u32,
    // 1 when the layer is one of `wide_rasters`', 0 of `brushes`'.
    wide: u32,
    a: vec4<f32>,
    b: vec4<f32>,
};

// The look at one pixel: the global look with the locals blended in
// by their masks.
struct Look {
    exposure: f32,
    contrast: f32,
    highlights: f32,
    midtones: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    mixer: bool,
    shaded: bool,
    color: bool,
    saturation: f32,
    vibrance: f32,
    bw: bool,
    // The tint as a vector: the global look's, each local's added by
    // its mask's weight.
    tint: vec2<f32>,
    bw_w: array<f32, 8>,
    hue: array<f32, 8>,
    sat: array<f32, 8>,
    lum: array<f32, 8>,
};

const MAX_LOCALS: u32 = 16u;
// What `detail::NEGLIGIBLE` is: a summed Detail amount under it is
// nothing, and one under twice it rises to itself (`detail::soft`).
const DETAIL_NEGLIGIBLE: f32 = 1e-3;

// The mixer's band centers in Oklab hue, degrees, as `mixer.rs` has them.
const BAND_CENTERS: array<f32, 8> = array<f32, 8>(25.0, 60.0, 100.0, 140.0, 195.0, 265.0, 300.0, 335.0);
// Ottosson's matrices, columns as WGSL wants them.
const LMS_TO_LAB: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.21045426, 1.9779985, 0.025904037),
    vec3<f32>(0.7936178, -2.4285922, 0.78277177),
    vec3<f32>(-0.004072047, 0.4505937, -0.80867577),
);
const LAB_TO_LMS: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(1.0, 1.0, 1.0),
    vec3<f32>(0.39633778, -0.105561346, -0.08948418),
    vec3<f32>(0.21580376, -0.06385417, -1.2914855),
);

const MID_GREY: f32 = 0.18;
// The least the summed contrast may come to, as `MIN_CONTRAST` in
// `finish.rs`.
const MIN_CONTRAST: f32 = 0.05;
// The share of a pixel's largest channel under which a channel out of
// the Oklab pass is its rounding, as `RESIDUE` in `finish.rs`.
const RESIDUE: f32 = 1e-6;
// Luminance weights of the working space, Rec.2020.
const LUMA: vec3<f32> = vec3<f32>(0.2627, 0.6780, 0.0593);

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
// The display table: encoded sRGB in, the monitor's encoded RGB out.
@group(0) @binding(3) var lut: texture_3d<f32>;
@group(0) @binding(4) var lut_samp: sampler;
// The curves, baked: red, green and blue outputs for each of 256
// encoded inputs, the master curve composed in; then, from entry 256,
// the color curves' shift of Oklab's a and b for each of 256
// lightnesses, in x and y.
@group(0) @binding(5) var<uniform> curves: array<vec4<f32>, 512>;
@group(0) @binding(6) var<storage, read> locals: array<Local>;
@group(0) @binding(7) var<storage, read> local_tables: array<vec4<f32>>;
@group(0) @binding(8) var<storage, read> shapes: array<Shape>;
// The narrow rasters (a brush's, a learned mask's), a layer each, over
// u 0 to 1 and v 0 to the picture's aspect, each in its layer's top
// left corner at its own size (the array is the largest's).
@group(0) @binding(9) var brushes: texture_2d_array<f32>;
// The wide rasters (a Sky's on a large frame), likewise, in an array
// of their own so the narrow layers keep their size.
@group(0) @binding(13) var wide_rasters: texture_2d_array<f32>;
// The tone equalizer's guide plane: the smoothed log luminance of the
// source over mid grey, in stops, at a reduced scale (`guide_plane` in
// `finish.rs`). One texel of mid grey when there is none.
@group(0) @binding(10) var guide: texture_2d<f32>;
// The look table, in its own encoding, read by node rather than
// sampled: the interpolation is tetrahedral and the hardware's is
// not. Two nodes an axis of identity when there is no look.
@group(0) @binding(11) var look_lut: texture_3d<f32>;
// The masks' detail planes at the source's size, read where the source
// is: Texture's band, Clarity's (its mid-tone weight in it), in
// stops, the haze, and Structure's band, in stops (`DetailPlanes` in
// `detail.rs`). A texel of nothing when no mask asks.
@group(0) @binding(12) var detail_planes: texture_2d<f32>;
// The sharpen's delta at the source's size, in stops, read where the
// source is (`DetailPlanes::sharpen`). A texel of nothing when no mask
// asks.
@group(0) @binding(14) var sharpen_plane: texture_2d<f32>;
// The picture the range masks read when the Detail section is on: the
// one from before it, at the source's size, read where the source is
// (`DetailPlanes::sample`). A texel of nothing when there is none.
@group(0) @binding(15) var range_src: texture_2d<f32>;
// The output sharpen's luminance blurred across, at the target's size
// and a margin past each side, from the first pass (`osharp.w`): a
// layer a blur's radius. A texel of nothing otherwise.
@group(0) @binding(16) var osharp_across: texture_2d_array<f32>;
// The camera profile's tone curve, as `ToneCurve::table`: 4096 steps
// over 0..1, a sample at each end.
@group(0) @binding(17) var<storage, read> profile_curve: array<f32>;
// The black and white's wide mean at the source's size and the
// preview's white, Oklab L, a, and b (`fs_wide`), read where
// `p.wide_box` says; a texel of nothing while it holds no mean.
@group(0) @binding(18) var wide_mean: texture_2d<f32>;
// The grain's field past 1:1, a texel a picture pixel of those
// `p.grain_box` names (`fs_grain`); a texel of nothing elsewhere.
@group(0) @binding(19) var grain_ahead: texture_2d<f32>;
// The strips made past the picture's edge (`edges::atlas`): the left and
// the right side by side, the top under them, and the bottom under that.
// A texel of nothing where there are none.
@group(0) @binding(20) var edge_strips: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle covering the target.
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

// The canvas where no picture is drawn; in the output sharpen's first
// pass the mark of it, `OSHARP_PAST`, so the blurs find the picture's
// edge where this shader put it.
fn canvas_out() -> vec4<f32> {
    if (p.osharp.w > 0.5 && p.osharp.w < 1.5) {
        return vec4<f32>(OSHARP_PAST, OSHARP_PAST, OSHARP_PAST, 1.0);
    }
    return vec4<f32>(p.canvas.rgb, select(1.0, 0.0, p.range.w > 0.5));
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // Frame pixel under this target pixel, then the source pixel under
    // that through the turn, as `to_source` in the edit crate.
    var q = frame_at(pos.xy);
    if (q.x < 0.0 || q.y < 0.0 || q.x >= p.frame_size.x || q.y >= p.frame_size.y) {
        return canvas_out();
    }
    var at = source_of(q);
    // Below 1:1 the pixel covers a square of source pixels, and the
    // picture and the planes are its mean (`footprint_mean`); the
    // masks are read once, at its center, as the export reads them
    // once a pixel of its resized picture.
    let taps = u32(p.minify.x + 0.5);
    let minified = taps > 1u;
    // A frame let past the picture's edge keeps of each pixel the
    // share the picture covers, as the export does (`covered`): of
    // the target pixel here, and past 1:1 of the whole block, so a
    // block the edge runs through is one color and not cut by it.
    var share = 1.0;
    if (p.persp.z > 0.5) {
        var about = q;
        var across = 1.0 / p.zoom;
        if (p.minify.z > 0.0) {
            about = (floor(q / p.minify.z) + 0.5) * p.minify.z;
            across = p.minify.z;
        }
        share = covered(about, across);
        // Under focus peaking's bare draw (tile.z) the picture runs on
        // as its edge over the whole frame, so the step to black is
        // not there to be measured as the sharpest thing in it and
        // painted; the draw after the paint (tile.w) writes the edge
        // and the black over it.
        if (p.tile.z > 0.5) {
            share = 1.0;
        }
        // Black where the picture misses it whole, as the export
        // writes it. Not in the output sharpen's first pass: there the
        // picture runs on as its edge, read clamped below, as the
        // export has it until its last step (`sample_of` in the render
        // crate's `geometry.rs`), so the blur at the edge is the
        // export's and not one held at the picture's last texel.
        if (share <= 0.0 && !(p.osharp.w > 0.5 && p.osharp.w < 1.5)) {
            // Out-of-bounds pixels count as unclipped in the shadow clipping view.
            let empty = select(0.0, 1.0, p.clip.y > 1.5);
            return vec4<f32>(vec3<f32>(empty), select(1.0, 0.0, p.range.w > 0.5 || p.persp.w > 0.5));
        }
    } else if (at.x < 0.0 || at.y < 0.0 || at.x >= p.image.x || at.y >= p.image.y) {
        // Nothing of the source is here, so nothing of a mask either:
        // the canvas, as outside the frame (the turned source's
        // corners, which crop mode shows). What the crop fills past the
        // edge is picture.
        var filled = false;
        // #if EDGE
        filled = p.edge_size.w > 0.5 && all(q >= p.edge_within.xy) && all(q < p.edge_within.zw);
        // #endif
        if (!filled) {
            return canvas_out();
        }
    }
    // Past 1:1 every target pixel of a picture pixel reads at that
    // picture pixel's center, so the whole of what follows, the masks,
    // the grain and the output sharpen among it, is one color a
    // picture pixel: a block (`magnify`). Whether a target pixel is
    // picture or canvas was settled above, at its own center, so the
    // picture's edges stay where they were (a frame let past the
    // picture's edge apart: its blocks are whole). `here` is the center of
    // the target pixel holding that center, one of the block's own,
    // for the output sharpen to read its blur at: a pixel's center,
    // so its taps never lean past the picture's edge onto the mark of
    // the canvas beside it.
    //
    // A block straddling a turned or perspective source's edge is
    // part canvas, where its pixels' own centers are past the edge,
    // and part the edge's color, read clamped at the block's center.
    //
    // Where nothing resamples, the frame's pixels are the source's
    // whole pixels, the frame's origin wherever the crop put it: the
    // export takes the source pixel its position falls in, the floor
    // (`frame_of` in the render crate's `geometry.rs`), and so does
    // the block, at that pixel's center. Quarter turns and mirrors
    // take a whole pixel to a whole pixel, so the floor is the same
    // pixel either side of them.
    var here = pos.xy;
    let side = p.minify.z;
    if (side > 0.0) {
        q = (floor(q / side) + 0.5) * side;
        at = source_of(q);
        if (p.cubic.x < 0.5) {
            at = (floor(at / side) + 0.5) * side;
        }
        here = floor((q - p.center) * p.zoom + p.view * 0.5 + p.tile.xy) + 0.5;
    }
    // The picture, and in its alpha the sharpen's blend mask. The
    // texture is read where it holds this source position; everything
    // else, the masks among it, is in the source's own positions.
    // In the texture's own texels for the picture and the planes of
    // its size; the guide plane reads the source's full pixels.
    let full_at = texel_at(at);
    let tex_at = to_texture(full_at);
    var t4: vec4<f32>;
    if (minified) {
        t4 = footprint_mean(src, pos.xy, taps);
    } else if (p.cubic.x < 0.5) {
        t4 = textureSampleLevel(src, samp, tex_at / vec2<f32>(textureDimensions(src)), 0.0);
    } else {
        t4 = sample_cubic(src, tex_at);
    }
    // #if EDGE
    if (p.edge_size.w > 0.5) {
        if (minified) {
            t4 = edge_mean(pos.xy, taps);
        } else if (p.cubic.x < 0.5) {
            t4 = edge_load(vec2<i32>(floor(tex_at)));
        } else {
            t4 = edge_cubic(tex_at);
        }
    }
    // #endif
    // The second path: the camera's JPEG, display-referred sRGB
    // already, so none of the look, the tone, the curves or the
    // output matrix applies. It goes through the monitor's table as
    // the encoded output does below, and that is all.
    if (p.cubic.z > 0.5) {
        let n = f32(textureDimensions(lut).x);
        let e = clamp(t4.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        let shown = textureSampleLevel(lut, lut_samp, e * (n - 1.0) / n + 0.5 / n, 0.0);
        return vec4<f32>(shown.rgb, 1.0);
    }
    let t = t4.rgb;
    // The look here: the global look, then each local's blended in
    // by its mask's value at this source position, as `finish_pixel`
    // in `finish.rs` does it.
    var look: Look;
    look.exposure = p.exposure;
    // The vignette's stops here: in the exposure, or on the picture
    // as shown after the look table (`vignette_shown`).
    var vignette_stops = 0.0;
    if (p.vignette.x != 0.0) {
        vignette_stops = p.vignette.x * vignette_at(q / p.frame_size, p.frame_size.x / p.frame_size.y);
        if (p.vignette_place.x < 0.5) {
            look.exposure = look.exposure + vignette_stops;
        }
    }
    look.contrast = p.contrast;
    look.highlights = p.highlights;
    look.midtones = p.tone.x;
    look.shadows = p.shadows;
    look.whites = p.whites;
    look.blacks = p.blacks;
    look.mixer = p.mixer > 0.5;
    look.shaded = p.shaded > 0.5;
    look.color = p.color > 0.5;
    look.saturation = select(0.0, p.saturation, look.color);
    look.vibrance = select(0.0, p.vibrance, look.color);
    look.bw = p.bw.x > 0.5;
    look.tint = p.tint.xy;
    // The bands are filled in arrays of their own and stored whole: FXC
    // cannot index an array in a struct to write it (issue 600).
    var bw_w: array<f32, 8>;
    var hue: array<f32, 8>;
    var sat: array<f32, 8>;
    var lum: array<f32, 8>;
    for (var b = 0u; b < 8u; b = b + 1u) {
        // The strength is one scalar on the summed gain
        // (`BlackWhite::stops`), and nothing but the picture's own
        // section writes these, so it rides on the weights here.
        bw_w[b] = select(0.0, band_value(p.bw_w0, p.bw_w1, b) * p.bw.y, look.bw);
        hue[b] = select(0.0, band_value(p.mix_hue0, p.mix_hue1, b), look.mixer);
        sat[b] = select(0.0, band_value(p.mix_sat0, p.mix_sat1, b), look.mixer);
        lum[b] = select(0.0, band_value(p.mix_lum0, p.mix_lum1, b), look.mixer);
    }
    look.bw_w = bw_w;
    let count = min(u32(p.locals), MAX_LOCALS);
    var weights: array<f32, 16>;
    let uv = at / p.image.x;
    // The picture as the range masks read it, as `finish::sample`:
    // the source before any look, at the global exposure alone (not
    // the baseline, the vignette or the locals), in Oklab; its own
    // lightness, not clipped, and for a color window the mean a and b
    // about it. The mean is made once, at no exposure, and kept for
    // the mixer below. With the Detail section on, the picture from
    // before it, read as the source is, and its own mean.
    var sample = vec3<f32>(0.0);
    var mean = vec2<f32>(0.0);
    var have_mean = false;
    // #if MASKS
    if (p.range.x > 0.5) {
        let own = p.range_sample.x > 0.5 && all(textureDimensions(range_src) == textureDimensions(src));
        var ts = t;
        if (own) {
            if (minified) {
                ts = footprint_mean(range_src, pos.xy, taps).rgb;
            } else if (p.cubic.x < 0.5) {
                ts = textureSampleLevel(range_src, samp, tex_at / vec2<f32>(textureDimensions(range_src)), 0.0).rgb;
            } else {
                ts = sample_cubic(range_src, tex_at).rgb;
            }
        }
        let gain = exp2(p.range.z);
        let lab0 = to_oklab(vec3<f32>(dot(p.w0.xyz, ts), dot(p.w1.xyz, ts), dot(p.w2.xyz, ts)) * gain);
        sample = lab0;
        if (p.range.x > 1.5) {
            var m: vec2<f32>;
            if (own) {
                m = local_ab_of(range_src, tex_at);
            } else {
                mean = local_ab(tex_at);
                have_mean = true;
                m = mean;
            }
            sample = vec3<f32>(lab0.x, m * exp2(p.range.z / 3.0));
        }
    }
    // #endif
    // The white balance here, rows: the preview's (the develop's own
    // white until a new one lands), and each local's own blended in
    // over it by its weight, as `white_at` in `finish.rs` blends them
    // over the develop's. A local's says what the light is wherever
    // the global's is, so it is blended against the preview's, not
    // against nothing.
    var wm0 = p.w0.xyz;
    var wm1 = p.w1.xyz;
    var wm2 = p.w2.xyz;
    var whited = false;
    // The masks' Detail amounts here, summed by their weights, as
    // `detail::amounts` sums them.
    var detail_k = vec4<f32>(0.0);
    var detail_s = 0.0;
    // The output sharpen's amounts here, as `Plan::amounts_at` makes
    // them: the masks' takes scale the picture's, their additions sum
    // on top, each into its term (the local's `tone.w`).
    var osharp_scale = 1.0;
    var osharp_add = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
    // The masks' grain Amounts here, summed by their weights, as
    // `finish::grain_share` sums them.
    var grain_k = 0.0;
    // #if MASKS
    for (var k = 0u; k < count; k = k + 1u) {
        let l = locals[k];
        let m = mask_at(l, uv, sample);
        weights[k] = m;
        let w = m * f32(l.enabled) * l.tone.y;
        if (w <= 0.0) { continue; }
        if (any(l.detail != vec4<f32>(0.0))) {
            detail_k = detail_k + w * l.detail;
        }
        detail_s = detail_s + w * l.sharpen;
        if (l.tint.z != 0.0) {
            grain_k = grain_k + w * l.tint.z;
        }
        let osharp_share = w * l.tone.z;
        if (osharp_share < 0.0) {
            osharp_scale = osharp_scale * max(1.0 + osharp_share, 0.0);
        } else {
            let term = clamp(i32(l.tone.w + 0.5), 0, 3);
            osharp_add[term] = osharp_add[term] + osharp_share;
        }
        if (l.white0.w > 0.5 && p.tone.w < 0.5) {
            wm0 = wm0 + w * (l.white0.xyz - p.w0.xyz);
            wm1 = wm1 + w * (l.white1.xyz - p.w1.xyz);
            wm2 = wm2 + w * (l.white2.xyz - p.w2.xyz);
            whited = true;
        }
        look.exposure = look.exposure + w * l.exposure;
        look.contrast = look.contrast + w * (l.contrast - 1.0);
        look.highlights = look.highlights + w * l.highlights;
        look.midtones = look.midtones + w * l.tone.x;
        look.shadows = look.shadows + w * l.shadows;
        look.whites = look.whites + w * l.whites;
        look.blacks = look.blacks + w * l.blacks;
        if (l.mixer > 0.5) {
            look.mixer = true;
            for (var b = 0u; b < 8u; b = b + 1u) {
                hue[b] = hue[b] + w * band_value(l.mix_hue0, l.mix_hue1, b);
                sat[b] = sat[b] + w * band_value(l.mix_sat0, l.mix_sat1, b);
                lum[b] = lum[b] + w * band_value(l.mix_lum0, l.mix_lum1, b);
            }
        }
        if (l.color > 0.5) {
            look.color = true;
            look.saturation = look.saturation + w * l.saturation;
            look.vibrance = look.vibrance + w * l.vibrance;
        }
        look.tint = look.tint + w * l.tint.xy;
        if (l.shaded > 0.5) { look.shaded = true; }
    }
    // #endif
    look.hue = hue;
    look.sat = sat;
    look.lum = lum;
    // The summed contrast held at `MIN_CONTRAST`, as `finish_pixel_with`
    // holds it: two stacked flattenings cannot flatten past it, and
    // `pow` of zero to a power of zero or under is undefined here.
    look.contrast = max(look.contrast, MIN_CONTRAST);
    // The masks' Detail on the developed picture, before any white,
    // as `finish_pixel_with` puts it on, from the planes read where
    // the source was.
    // Through the threshold as `detail::soft`: nothing under
    // `NEGLIGIBLE`, a ramp to twice it, then the amount as it is.
    // None over a film's print, which was made of the picture with it on.
    if (p.tone.w > 0.5) {
        detail_k = vec4<f32>(0.0);
        detail_s = 0.0;
    }
    let ka = abs(detail_k);
    let ramp = sign(detail_k) * 2.0 * (ka - vec4<f32>(DETAIL_NEGLIGIBLE));
    detail_k = select(detail_k, ramp, ka < vec4<f32>(2.0 * DETAIL_NEGLIGIBLE));
    detail_k = select(detail_k, vec4<f32>(0.0), ka < vec4<f32>(DETAIL_NEGLIGIBLE));
    let detailed = any(detail_k != vec4<f32>(0.0));
    let sa = abs(detail_s);
    detail_s = select(detail_s, sign(detail_s) * 2.0 * (sa - DETAIL_NEGLIGIBLE), sa < 2.0 * DETAIL_NEGLIGIBLE);
    detail_s = clamp(select(detail_s, 0.0, sa < DETAIL_NEGLIGIBLE), -1.0, 1.0);
    var td = t;
    // The sharpen's delta first, the develop's last op undone or done
    // again, as `detail::apply` puts it on.
    // #if MASKS
    if (p.detail_clip.w < 0.0) {
        detail_s = max(detail_s, 0.0);
    }
    let pedestal = abs(p.detail_clip.w);
    if (detail_s != 0.0 && pedestal > 0.0 && all(textureDimensions(sharpen_plane) == textureDimensions(src))) {
        var d: f32;
        if (minified) {
            d = footprint_mean(sharpen_plane, pos.xy, taps).r;
        } else if (p.cubic.x < 0.5) {
            d = planes_at(sharpen_plane, tex_at).r;
        } else {
            d = sample_cubic(sharpen_plane, tex_at).r;
        }
        if (d != 0.0) {
            td = (td + pedestal) * exp2(detail_s * d) - pedestal;
        }
    }
    if (detailed && p.detail.w > 0.5 && all(textureDimensions(detail_planes) == textureDimensions(src))) {
        var bands: vec4<f32>;
        if (minified) {
            bands = footprint_mean(detail_planes, pos.xy, taps);
        } else if (p.cubic.x < 0.5) {
            bands = planes_at(detail_planes, tex_at);
        } else {
            bands = sample_cubic(detail_planes, tex_at);
        }
        td = detail_at(td, bands, detail_k);
    }
    // #endif
    // What stands for light goes on before the tonemapper: a film's print
    // has it already, so here it takes none, as `finish_pixel_display`
    // has it. Its exposure still moves the regions `g` reads below.
    let light_stops = select(look.exposure, 0.0, p.tone.w > 0.5);
    var c = vec3<f32>(dot(wm0, td), dot(wm1, td), dot(wm2, td)) * exp2(light_stops);
    // The pass only where it would change something, as
    // `oklab_pass_acts` in `finish.rs`: not for the switches alone.
    // #if OKLAB
    var mixer_acts = false;
    var lum_acts = false;
    var shifts = false;
    for (var b = 0u; b < 8u; b = b + 1u) {
        if (look.hue[b] != 0.0 || look.sat[b] != 0.0) {
            shifts = true;
        }
        if (look.lum[b] != 0.0) {
            lum_acts = true;
        }
    }
    mixer_acts = (shifts || lum_acts) && look.mixer;
    lum_acts = lum_acts && look.mixer;
    let color_acts = look.color && (look.saturation != 0.0 || look.vibrance != 0.0);
    if (mixer_acts || color_acts || look.bw || length(look.tint) > 0.0) {
        // The mixer and the black and white read their hue from the
        // source's mean a and b about this pixel, brought to this
        // exposure: Oklab's a and b scale with the cube root of a gain.
        var ab = vec2<f32>(0.0);
        var wide = vec3<f32>(0.0);
        let by_mean = look.mixer || look.bw;
        let by_wide = by_mean && look.bw;
        // The bands read at the local mean's hue: a hue, saturation, or
        // luminance slider's. With none read the mean is not worked
        // out, nor their shares, which are nothing (`mix_color`).
        let bands = shifts || lum_acts;
        if (by_mean) {
            // The black and white's wider mean, about the same pixel, as
            // `wide_lab_at` in `finish.rs`: drawn once for the source
            // where it holds (`wide_held`), else worked out here from
            // the local mean.
            let held = by_wide && wide_held(tex_at);
            if (!have_mean && (bands || (by_wide && !held))) {
                mean = local_ab(tex_at);
            }
            var wd = vec3<f32>(0.0, mean);
            // #if BW
            if (held) {
                wd = textureLoad(wide_mean, vec2<i32>(floor(tex_at)), 0).xyz;
            } else if (by_wide) {
                wd = wide_lab(tex_at, mean);
            }
            // #endif
            // Under a local white the mean is taken with the pixel,
            // as `rebalanced` in `finish.rs`: rebuilt at the pixel's
            // own lightness, through the same matrix, and read again.
            // The mean is of the picture at the preview's white
            // (`local_ab` reads every tap through it), so the pixel's
            // lightness is read there too, and the matrix it goes
            // through is the locals' relative to the preview's,
            // `wm · W⁻¹`: the preview's is not applied twice while a
            // global slider moves. With no preview the two are one.
            var m = mean;
            // #if MASKS
            if (whited) {
                let w = transpose(mat3x3<f32>(p.w0.xyz, p.w1.xyz, p.w2.xyz));
                let shown = w * td;
                let l = to_oklab(shown).x;
                let rel = transpose(mat3x3<f32>(wm0, wm1, wm2)) * inverse3(w);
                m = to_oklab(rel * from_oklab(vec3<f32>(l, mean))).yz;
                wd = to_oklab(rel * from_oklab(wd));
            }
            // #endif
            ab = m * exp2(light_stops / 3.0);
            wide = wd * exp2(light_stops / 3.0);
        }
        c = mix_color(c, look, ab, wide, by_mean, bands);
    }
    // #endif
    // The guide is the scene's, before any exposure, as `local_ab`
    // is: the exposure here is a shift of it in stops and the contrast
    // a scale. Nothing to read means the pixel's own luminance, as
    // `shape` in `finish.rs` falls back to.
    var g = 0.0;
    let has_guide = p.guide.z > 0.5;
    if (has_guide) {
        // With no shift set the region is asked and its gain is one.
        if (look.shadows != 0.0 || look.midtones != 0.0 || look.highlights != 0.0) {
            g = guide_at(full_at, t);
        }
        g = look.contrast * (g + look.exposure + p.frame_range.w);
    }
    // The frame's range at the picture's own exposure and contrast,
    // not this pixel's, as `finish_pixel_with` has it.
    let span = highlights_span(p.frame_range.xy, p.exposure + p.frame_range.w, p.contrast);
    let kept = kept_of(p.frame_range.xy, p.exposure + p.frame_range.w, p.contrast, p.frame_range.z);
    let shaped = shape(c, look, g, has_guide, span, kept);
    // 1: a picture already rendered for a display, which takes the
    // shape and a clip at white, not a second curve.
    // 2: AgX.
    // 3: the camera profile's own curve.
    // #if PROFILE
    if (p.curve > 2.5) {
        c = tone_profile(shaped);
    } else
    // #endif
    // #if AGX
    if (p.curve > 1.5) {
        c = tone_agx(shaped);
    } else
    // #endif
    if (p.curve > 0.5) {
        c = clamp(shaped, vec3<f32>(0.0), vec3<f32>(1.0));
    } else {
        c = tone(gamut_floor(shaped, p.white.x));
    }
    // A profile's curve can leave the working cube under zero; its lower
    // faces take the clamp's place there.
    // #if PROFILE
    if (p.curve > 2.5) {
        c = gamut_into_working(c);
    }
    // #endif
    // The point curves, on the encoded working-space value, before the
    // matrix, as `finish.rs` does; then the color curves.
    let curves_in = encode(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)));
    // An analysis draw tapped here: what the curves take in, a local's
    // or, past the locals' own, the global one's.
    if (p.cubic.w > 2.5 && p.cubic.w < 3.5) {
        return vec4<f32>(locals_curved(curves_in, count, weights), scope_weight(count, weights));
    }
    if (p.cubic.w > 1.5 && p.cubic.w < 2.5) {
        return vec4<f32>(curves_in, scope_weight(count, weights));
    }
    let curved = curve(curves_in, count, weights);
    // Tapped past every point curve: what the color curves read their
    // lightness from.
    if (p.cubic.w > 3.5) {
        return vec4<f32>(curved, scope_weight(count, weights));
    }
    c = decode(curved);
    // #if SHADE
    if (look.shaded) {
        c = shade(c, count, weights);
    }
    // #endif
    // The look table, last before the output transform, as
    // `finish_pixel_with` has it: read at its cube for the gamut op,
    // clipped at its entry under AgX's rail (`Baked::agx_railed`).
    // #if LOOK
    if (p.look.x > 0.0) {
        // #if AGX
        if (p.curve > 1.5 && p.curve < 2.5) {
            c = look_at(c);
        } else {
        // #endif
        // #if GAMUT
            c = look_kept(c);
        // #endif
        // #if AGX
        }
        // #endif
    }
    // #endif
    // The vignette on the picture as shown, as `finish_pixel_display`
    // puts it on: after the look table, before the output sharpen.
    if (p.vignette_place.x > 0.5 && vignette_stops != 0.0) {
        c = vignette_shown(c, vignette_stops);
    }
    // The output sharpen, here between the look table and the output
    // transform, as `finish_reaching` puts it: the first pass leaves
    // the luminance it reads, the last its blur down that.
    // Where it acts, for its Show mask: the share of the difference
    // from the blur that its threshold passes, the terms' shares
    // weighed by their amounts (`output_sharpen::shown`).
    var osharp_shown = 0.0;
    // #if OSHARP
    if (p.osharp.w > 0.5) {
        let l = osharp_luminance(c);
        if (p.osharp.w < 1.5) {
            return vec4<f32>(l, l, l, 1.0);
        }
        // Each blur down, the picture's edge found once for all of
        // them (every layer marks the canvas alike); then each term's
        // amount and delta, summed as `sharpen_plan_rows` sums them.
        let pt = here + vec2<f32>(p.osharp_taps.z);
        let centre = vec2<i32>(floor(pt));
        if (!osharp_past(osharp_load(centre, 0))) {
            let reach = i32(p.osharp_taps.z + 0.5);
            let lo = pt.y - osharp_edge(centre, vec2<i32>(0, -1), reach);
            let hi = pt.y + osharp_edge(centre, vec2<i32>(0, 1), reach);
            var blurred = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
            let blurs = i32(p.osharp_taps.y + 0.5);
            for (var b = 0; b < blurs; b = b + 1) {
                blurred[b] = osharp_down(pt, lo, hi, b);
            }
            // Each term's amount, as `Plan::amounts_at` makes them: the
            // picture's scaled by the takes, each held at the top, and
            // with terms of the masks' own their sum held there too,
            // every term scaled alike.
            let terms = i32(p.osharp_taps.w + 0.5);
            var amounts = array<f32, 4>(0.0, 0.0, 0.0, 0.0);
            amounts[0] = clamp(p.osharp.x * osharp_scale + osharp_add[0], 0.0, OSHARP_AMOUNT_MAX);
            var sum = amounts[0];
            for (var t = 1; t < terms; t = t + 1) {
                amounts[t] = clamp(osharp_add[t], 0.0, OSHARP_AMOUNT_MAX);
                sum = sum + amounts[t];
            }
            if (terms > 1 && sum > OSHARP_AMOUNT_MAX) {
                let held = OSHARP_AMOUNT_MAX / sum;
                for (var t = 0; t < terms; t = t + 1) {
                    amounts[t] = amounts[t] * held;
                }
            }
            var amount = 0.0;
            var delta = 0.0;
            var passed = 0.0;
            for (var t = 0; t < terms; t = t + 1) {
                let a = amounts[t];
                let reads = i32(p.osharp_reads[t] + 0.5);
                if (a > 0.0 && p.osharp_reads[t] > -0.5) {
                    let d = l - blurred[reads];
                    amount = amount + a;
                    delta = delta + a * osharp_soft(d, p.osharp_threshold[t]);
                    passed = passed + a * osharp_passed(d, p.osharp_threshold[t]);
                }
            }
            if (amount > 0.0) {
                c = osharp_apply(c, l, delta, amount);
                osharp_shown = passed / amount;
            }
        }
    }
    // #endif
    // The proof's gamut mark is looked up at the working-space color,
    // before the gamut op brings it into the output: the mark is where
    // the proof's profile cannot hold the color the edit made, which is
    // where the op moves it, so an sRGB output proofed for sRGB still
    // warns.
    let wide = encode(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)));
    var s = vec3<f32>(dot(p.m0.xyz, c), dot(p.m1.xyz, c), dot(p.m2.xyz, c));
    // Under AgX the output's guard rail in place of the clip's zeroing,
    // its luminance weights in the output rows' fourth lane, as
    // `finish_pixel_with` has it.
    // AgX keeps its own; every other curve's output goes through the
    // gamut op.
    // #if AGX
    if (p.curve > 1.5 && p.curve < 2.5) {
        s = agx_output_rail(s, vec3<f32>(p.m0.w, p.m1.w, p.m2.w));
    } else {
    // #endif
    // #if GAMUT
        s = gamut_unclamped(gamut_output(), c);
    // #endif
    // #if AGX
    }
    // #endif
    var e = encode(clamp(s, vec3<f32>(0.0), vec3<f32>(1.0)));
    // #if GRAIN
    if (p.grain0.x > 0.0) {
        // Its strength here, the picture's Amount and the masks' added:
        // one field, scaled, and as it was to the bit at a factor of one.
        let share = grain_share(grain_k);
        if (share > 0.0) {
            // Past 1:1 the export's grain, read once a picture pixel at
            // its center, magnified as the picture is (issue 597): a
            // Size finer than a pixel, read at each target pixel, shows
            // grain no export holds. Under the blocks `q` is already a
            // center; otherwise the bilinear of the four centers about
            // `q`, weighed and clamped at the frame's edges as the
            // picture's sampler is (`grain_between`).
            // Both read from the field drawn ahead where it holds them
            // (`grain_ahead`).
            var noise: vec3<f32>;
            if (p.minify.w > 0.0 && p.minify.z <= 0.0) {
                noise = grain_between(q, p.minify.w);
            } else if (p.minify.w > 0.0 && grain_held(floor(q / p.minify.w))) {
                noise = grain_texel(floor(q / p.minify.w));
            } else {
                noise = grain_at(q / p.frame_size, p.frame_size.x / p.frame_size.y);
            }
            if (share != 1.0) {
                noise = noise * share;
            }
            e = grain_apply(noise, e);
        }
    }
    // #endif
    // Save unblended picture levels before edge-coverage darkening for clipping checks.
    let whole = e;
    // A pixel the edge of a frame let past the picture runs through:
    // its share of the picture, the rest black, as the export has it.
    // For the scopes (persp.w) it keeps the picture's color, and the
    // share goes into the alpha they weigh by: they count the picture.
    // Mixed with the black in light, as the export mixes it.
    if (p.persp.w < 0.5 && share < 1.0) {
        e = encode(decode(e) * share);
    }
    // The scopes' analysis draw stops here, at the export space's
    // encoded values: what the file will hold, whatever the monitor.
    var d = e;
    // Under focus peaking the picture is drawn twice: first with no
    // overlay (tile.z), for the peaking passes to measure and paint
    // on, then the overlays alone (tile.w), over the paint, every
    // other pixel left as it is.
    let bare = p.tile.z > 0.5;
    // A pixel the edge of a frame let past the picture runs through is
    // drawn over the paint too: the bare draw had it whole.
    var overlaid = share < 1.0;
    if (p.cubic.w < 0.5) {
        // Sample the table at its grid: the first and last points sit
        // half a texel in from the edges.
        let n = f32(textureDimensions(lut).x);
        let shown = textureSampleLevel(lut, lut_samp, e * (n - 1.0) / n + 0.5 / n, 0.0);
        d = shown.rgb;
        // The soft proof's gamut warning, from the table's alpha at the
        // working-space color: grey where the proof's profile cannot
        // hold it.
        let mark = textureSampleLevel(lut, lut_samp, wide * (n - 1.0) / n + 0.5 / n, 0.0);
        if (mark.a > 0.5 && !bare) {
            d = vec3<f32>(0.5, 0.5, 0.5);
            overlaid = true;
        }
    }
    // A mask on show: red over the picture where it acts.
    if (p.show_mask > 0.5 && !bare) {
        let k = u32(p.show_mask) - 1u;
        if (k < count) {
            if (p.range.y > 0.5) {
                return vec4<f32>(vec3<f32>(weights[k]), 1.0);
            }
            // As strong as its look goes on: its Opacity too.
            let acts = weights[k] * clamp(locals[k].tone.y, 0.0, 1.0);
            d = mix(d, vec3<f32>(1.0, 0.15, 0.15), SHOWN_RED * acts);
            overlaid = overlaid || red_shows(acts);
        }
    }
    // The sharpen's mask on show, the same way.
    if (p.cubic.y > 0.5 && !bare) {
        let shown = clamp(t4.a, 0.0, 1.0);
        d = mix(d, vec3<f32>(1.0, 0.15, 0.15), SHOWN_RED * shown);
        overlaid = overlaid || red_shows(shown);
    }
    // The output sharpen's, the same way; alone, as grey, for the
    // GPU check.
    if (p.osharp.y > 0.5 && !bare) {
        let shown = clamp(osharp_shown, 0.0, 1.0);
        if (p.range.y > 0.5) {
            return vec4<f32>(vec3<f32>(shown), 1.0);
        }
        d = mix(d, vec3<f32>(1.0, 0.15, 0.15), SHOWN_RED * shown);
        overlaid = overlaid || red_shows(shown);
    }
    // The clipping warnings, on the output's levels as `scope.wgsl`
    // rounds them: red where a channel lands in the histogram's last
    // bin, blue where one lands in its first and the pixel is black,
    // its brightest channel no higher than level 2; the highlights
    // over the shadows. A channel at zero alone is no shadow: it is
    // what the clamp or the AgX rail leaves of any color outside the
    // output space, at any brightness. All three at zero would leave
    // the noise to say which pixels of a black wall are painted.
    let clip = u32(p.clip.x);
    if (clip != 0u && !bare) {
        let level = floor(e * 255.0 + 0.5);
        let lo = min(min(level.r, level.g), level.b) <= 0.0
            && max(max(level.r, level.g), level.b) <= 2.0;
        let hi = max(max(level.r, level.g), level.b) >= 255.0;
        if ((clip & 2u) != 0u && hi) {
            d = vec3<f32>(1.0, 0.15, 0.15);
            overlaid = true;
        } else if ((clip & 1u) != 0u && lo) {
            d = vec3<f32>(0.2, 0.4, 1.0);
            overlaid = true;
        }
    }
    // Per-channel clipping view (`Clipping::view`), replacing the picture and other overlays.
    if (p.clip.y > 0.5 && !bare) {
        let level = floor(whole * 255.0 + 0.5);
        if (p.clip.y < 1.5) {
            d = select(vec3<f32>(0.0), vec3<f32>(1.0), level >= vec3<f32>(255.0));
        } else {
            d = select(vec3<f32>(1.0), vec3<f32>(0.0), level <= vec3<f32>(0.0));
        }
        overlaid = true;
    }
    if (p.tile.w > 0.5 && !overlaid) {
        discard;
    }
    return vec4<f32>(d, scope_weight(count, weights) * select(1.0, share, p.persp.w > 0.5));
}

// The red a mask on show is mixed in at, at its full: an adjustment's
// and the sharpens'.
const SHOWN_RED: f32 = 0.6;

// Whether a mask, on show at `shown`, moves the pixel by half an 8-bit
// level or more. The sharpens' masks are above zero nearly everywhere
// (the capture sharpen's sigmoid never quite reaches it, and the output
// sharpen's knee passes any difference a little), and an adjustment's
// can be too (a feather's or a model's faint tail, a low Opacity), so a
// pixel counts as overlaid only where its red can be seen: elsewhere,
// under peaking, it would be drawn over the paint as the picture, and
// the peaks vanish.
fn red_shows(shown: f32) -> bool {
    return SHOWN_RED * shown >= 0.5 / 255.0;
}

// The scopes weighed by a mask: its coverage in the alpha, which the
// analysis texture holds in eight bits and `scope.wgsl` reads; one
// otherwise. As strong as its look goes on, its Opacity too, as the
// red of the mask on show is.
fn scope_weight(count: u32, weights: array<f32, 16>) -> f32 {
    if (p.range.w > 0.5) {
        let k = min(u32(p.range.w) - 1u, 15u);
        return select(0.0, weights[k] * clamp(locals[k].tone.y, 0.0, 1.0), k < count);
    }
    return 1.0;
}

// A pixel's factor on the drawn grain, as `finish::grain_share` makes
// it: the masks' summed Amounts through the detail's threshold
// (`detail::soft`), held to -1 to 1, added to the picture's acting
// Amount `p.tone.y`: `max(a + k, 0) / a` over the field drawn at `a`,
// exactly 1 at no `k`; with none of the picture's, the field drawn at a
// full Amount and `max(k, 0)` of it (`grain::scale`).
fn grain_share(sum: f32) -> f32 {
    let mag = abs(sum);
    var k = sum;
    if (mag < DETAIL_NEGLIGIBLE) {
        k = 0.0;
    } else if (mag < 2.0 * DETAIL_NEGLIGIBLE) {
        k = sign(sum) * 2.0 * (mag - DETAIL_NEGLIGIBLE);
    }
    k = clamp(k, -1.0, 1.0);
    let a = p.tone.y;
    if (a > 0.0) {
        if (k == 0.0) {
            return 1.0;
        }
        return max(a + k, 0.0) / a;
    }
    return max(k, 0.0);
}

// The grain, as `grain.rs` has it: the hash, a cell's crystals from
// its bits, the soft bumps of the cell and its neighbors summed and
// tinted, and how it goes on.
fn grain_hash(x: u32, y: u32, seed: u32) -> u32 {
    var h = (x * 0x8da6b343u) ^ (y * 0xd8163841u) ^ (seed * 0xcb1ab31fu);
    h = h ^ (h >> 15u);
    h = h * 0x2c1b3c6du;
    h = h ^ (h >> 12u);
    h = h * 0x297a2d39u;
    h = h ^ (h >> 15u);
    return h;
}

// Which of a cell's four candidates stands for it one level up.
fn grain_pick(level: u32, cell: vec2<u32>) -> u32 {
    return grain_hash(cell.x, cell.y, 0x100u + level) & 3u;
}

// The clumps' slow value noise, -1 to 1, at a place in cells of its
// lattice, as `clump` in `grain.rs` has it.
fn grain_clump(at: vec2<f32>) -> f32 {
    let c = floor(at);
    let i = u32(c.x);
    let j = u32(c.y);
    let t = at - c;
    let s = t * t * (3.0 - 2.0 * t);
    let h00 = f32(grain_hash(i, j, 0x200u) >> 8u) / 16777215.0 * 2.0 - 1.0;
    let h10 = f32(grain_hash(i + 1u, j, 0x200u) >> 8u) / 16777215.0 * 2.0 - 1.0;
    let h01 = f32(grain_hash(i, j + 1u, 0x200u) >> 8u) / 16777215.0 * 2.0 - 1.0;
    let h11 = f32(grain_hash(i + 1u, j + 1u, 0x200u) >> 8u) / 16777215.0 * 2.0 - 1.0;
    let top = h00 + (h10 - h00) * s.x;
    let bottom = h01 + (h11 - h01) * s.x;
    return top + (bottom - top) * s.y;
}

// Whether the field drawn ahead holds picture pixel `i`'s grain.
fn grain_held(i: vec2<f32>) -> bool {
    return all(i >= p.grain_box.xy) && all(i <= p.grain_box.zw);
}

// Picture pixel `i`'s grain from the field drawn ahead, which holds it
// (`grain_held`).
fn grain_texel(i: vec2<f32>) -> vec3<f32> {
    return textureLoad(grain_ahead, vec2<i32>(i - p.grain_box.xy), 0).rgb;
}

// The grain past 1:1 drawn ahead (`grain_field.rs`): a texel a picture
// pixel of those `p.grain_box` names, the field at its center, read by
// `grain_texel`.
@fragment
fn fs_grain(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let i = p.grain_box.xy + floor(pos.xy);
    let at = (i + 0.5) * p.minify.w;
    return vec4<f32>(grain_at(at / p.frame_size, p.frame_size.x / p.frame_size.y), 0.0);
}

// The grain between picture pixels `side` frame pixels a side, past
// 1:1: the bilinear of the field at the four picture pixels'
// centers about `q`, from the field drawn ahead where it holds all
// four and read here where it does not; the pixel centers at halves
// and the edges clamped, as the picture's sampler reads its texture
// (`minify::bilinear`). The grain's signed noise is what is blended,
// before `grain_apply` weighs it by the pixel's own brightness: the
// picture under it is already the bilinear of its pixels, and on a
// flat picture that is the export's grained pixels magnified, exactly
// while nothing clips.
fn grain_between(q: vec2<f32>, side: f32) -> vec3<f32> {
    let last = max(ceil(p.frame_size / side) - 1.0, vec2<f32>(0.0));
    let g = q / side - 0.5;
    let lo = floor(g);
    let t = g - lo;
    let i0 = clamp(lo, vec2<f32>(0.0), last);
    let i1 = clamp(lo + 1.0, vec2<f32>(0.0), last);
    if (grain_held(i0) && grain_held(i1)) {
        let n00 = grain_texel(i0);
        let n10 = grain_texel(vec2<f32>(i1.x, i0.y));
        let n01 = grain_texel(vec2<f32>(i0.x, i1.y));
        let n11 = grain_texel(i1);
        return mix(mix(n00, n10, t.x), mix(n01, n11, t.x), t.y);
    }
    let aspect = p.frame_size.x / p.frame_size.y;
    let at = (vec4<f32>(i0.x, i1.x, i0.y, i1.y) + 0.5) * side;
    let n00 = grain_at(vec2<f32>(at.x, at.z) / p.frame_size, aspect);
    let n10 = grain_at(vec2<f32>(at.y, at.z) / p.frame_size, aspect);
    let n01 = grain_at(vec2<f32>(at.x, at.w) / p.frame_size, aspect);
    let n11 = grain_at(vec2<f32>(at.y, at.w) / p.frame_size, aspect);
    return mix(mix(n00, n10, t.x), mix(n01, n11, t.x), t.y);
}

// The grain at a place in the frame, as `Grain::at` has it: the field
// at the size, and away from the default Roughness drawn more alike, or
// gathered into clumps with a coarser field mixed in.
fn grain_at(uv: vec2<f32>, aspect: f32) -> vec3<f32> {
    let base_cell = 0.1 / 1000.0;
    let x = uv.x / base_cell + 64.0;
    let y = uv.y / aspect / base_cell + 64.0;
    var sum = grain_field(u32(p.grain0.y), p.grain0.z, x, y);
    if (p.grain2.w != 1.0) {
        sum = sum * p.grain2.w;
    }
    return clamp(p.grain0.x, 0.0, 2.0) * p.grain1.w * sum;
}

// The crystals of the cell holding (x, y), in base cells, and its eight
// neighbors at `level`, `f` of the way through its octave, as the
// Roughness asks (`grain2`, `grain3`): `field` in `grain.rs`.
fn grain_field(level: u32, f: f32, x: f32, y: f32) -> vec3<f32> {
    let even = p.grain2.x;
    let clumped = p.grain3.x;
    let pitch = f32(1u << level);
    let ix = u32(max(floor(x / pitch), 1.0));
    let iy = u32(max(floor(y / pitch), 1.0));
    var fade = (4.0 / (f * f) - 1.0) / 3.0;
    if (even > 0.0) {
        fade = fade * p.grain2.z;
    }
    var sum = vec3<f32>(0.0);
    for (var j = 0u; j < 3u; j = j + 1u) {
        for (var i = 0u; i < 3u; i = i + 1u) {
            let cell = vec2<u32>(ix + i - 1u, iy + j - 1u);
            let kept = grain_pick(level, cell);
            for (var d = 0u; d < 4u; d = d + 1u) {
                // The candidate's home, followed down the levels.
                var home = cell;
                var slot = d;
                if (level > 0u) {
                    home = vec2<u32>(2u * cell.x + (d & 1u), 2u * cell.y + (d >> 1u));
                    var l = level - 1u;
                    for (; l > 0u; l = l - 1u) {
                        let c = grain_pick(l, home);
                        home = vec2<u32>(2u * home.x + (c & 1u), 2u * home.y + (c >> 1u));
                    }
                    slot = grain_pick(0u, home);
                }
                let h = grain_hash(home.x, home.y, slot + 1u);
                var ox = f32(h & 0x3fu) / 63.0;
                var oy = f32((h >> 6u) & 0x3fu) / 63.0;
                var r = f32((h >> 12u) & 0x1fu) / 31.0;
                let amp = f32((h >> 17u) & 0x7fu) / 127.0 * 2.0 - 1.0;
                let t1 = f32((h >> 24u) & 0xfu) / 15.0 * 2.0 - 1.0;
                let t2 = f32((h >> 28u) & 0xfu) / 15.0 * 2.0 - 1.0;
                var strength = p.grain1.y + (1.0 - p.grain1.y) * abs(amp);
                if (even > 0.0) {
                    r = r + even * (0.5 - r);
                    strength = strength + even * (1.0 - strength);
                    // Towards the middle of the quarter of the cell it
                    // stands for, in its home cell's own terms.
                    let half = 0.5 * pitch;
                    let mx = f32(2u * cell.x + (d & 1u)) * half + 0.5 * half - f32(home.x);
                    let my = f32(2u * cell.y + (d >> 1u)) * half + 0.5 * half - f32(home.y);
                    ox = ox + p.grain2.y * (mx - ox);
                    oy = oy + p.grain2.y * (my - oy);
                }
                let radius = (p.grain0.w + p.grain1.x * r) * f * pitch;
                let dx = f32(home.x) + ox - x;
                let dy = f32(home.y) + oy - y;
                let q = (dx * dx + dy * dy) / (radius * radius);
                if (q >= 1.0) { continue; }
                if (clumped > 0.0) {
                    // Where it stands in the clusters: kept by chance,
                    // and stronger in the thick of one.
                    let at = vec2<f32>(f32(home.x) + ox, f32(home.y) + oy) / p.grain3.y;
                    let g = grain_clump(at);
                    let chance = 1.0 - 0.5 * clumped * (1.0 - g) * 0.5;
                    let v = f32(grain_hash(home.x, home.y, 0x300u + slot) >> 8u) / 16777216.0;
                    if (v >= chance) { continue; }
                    strength = strength * (1.0 + 0.4 * clumped * g);
                }
                let bump = (1.0 - q) * (1.0 - q);
                let weight = select(fade, 1.0, d == kept);
                let g = bump * (sign(amp) * strength) * weight;
                sum = sum + g * vec3<f32>(1.0 + p.grain1.z * t1, 1.0 + p.grain1.z * t2, 1.0 - p.grain1.z * t1);
            }
        }
    }
    return sum;
}

// The tonal weighting: peaks at 0.6, in the midtones and upper
// midtones, easing off towards both ends without going under half
// its peak, as `Grain::weight` in `grain.rs` has it (see there for
// why: a scanned negative's grain is flattest in the midtones, not
// the shadows).
fn grain_apply(noise: vec3<f32>, e: vec3<f32>) -> vec3<f32> {
    let luma = clamp(0.2126 * e.x + 0.7152 * e.y + 0.0722 * e.z, 0.0, 1.0);
    let r = luma / 0.6;
    let bump = r * sqrt(r) * ((1.0 - luma) / 0.4);
    let w = 0.12 * 0.8 * (0.55 + 0.45 * bump);
    return clamp(e + noise * w, vec3<f32>(0.0), vec3<f32>(1.0));
}

// The vignette on a display-referred color, as `Vignette::shown` in
// `vignette.rs`: toward black by its stops going down; going up, as
// many stops in the shadows, rolled off toward white.
fn vignette_shown(c: vec3<f32>, stops: f32) -> vec3<f32> {
    let k = exp2(-abs(stops));
    if (stops < 0.0) {
        return c * k;
    }
    return select(c / k, c / (k + c * (1.0 - k)), c > vec3<f32>(0.0));
}

// How much of the vignette acts at a fraction of the frame, as
// `Vignette::at` in `vignette.rs`.
fn vignette_at(uv: vec2<f32>, aspect: f32) -> f32 {
    let pq = 2.0 * (uv - p.vignette_place.yz);
    let r = clamp(p.vignette.w, -1.0, 1.0);
    let stretch = pow(select(1.0 / aspect, aspect, aspect >= 1.0), max(r, 0.0));
    var xy: vec2<f32>;
    if (aspect >= 1.0) {
        xy = vec2<f32>(pq.x, pq.y / stretch);
    } else {
        xy = vec2<f32>(pq.x / stretch, pq.y);
    }
    var n = 2.0;
    if (r < 0.0) { n = 2.0 / (1.0 + 0.85 * r); }
    let d = pow(pow(abs(xy.x), n) + pow(abs(xy.y), n), 1.0 / n) / sqrt(2.0);
    let m = clamp(p.vignette.y, 0.0, 1.0);
    let e1 = m + clamp(p.vignette.z, 0.0, 1.0);
    if (e1 - m < 1e-6) {
        return select(0.0, 1.0, d >= e1);
    }
    return smoothstep(m, e1, d);
}

// One texel of a raster's layer: of `wide_rasters` when `wide` is 1,
// of `brushes` otherwise.
fn raster_texel(wide: u32, layer: u32, at: vec2<i32>) -> f32 {
    if (wide == 1u) {
        return textureLoad(wide_rasters, at, layer, 0).r;
    }
    return textureLoad(brushes, at, layer, 0).r;
}

// A raster's value at (u, v / aspect), its layer of `size` texels, as
// `Raster::at` in `brush.rs`: by texel, bilinear in f32, the edges of
// its own size clamped. Not through the sampler, whose filtered read
// of an R8Unorm texture Vulkan holds to no more than the format's
// eight bits: lavapipe's came back a third of a level from the exact
// bilinear, which two masks' stacked looks made whole levels.
fn raster_at(wide: u32, layer: u32, size: vec2<f32>, u: f32, v: f32) -> f32 {
    let last = size - vec2<f32>(1.0);
    let at = clamp(vec2<f32>(u, v) * size - vec2<f32>(0.5), vec2<f32>(0.0), last);
    let lo = floor(at);
    let f = at - lo;
    let hi = min(lo + vec2<f32>(1.0), last);
    let a = raster_texel(wide, layer, vec2<i32>(lo));
    let b = raster_texel(wide, layer, vec2<i32>(i32(hi.x), i32(lo.y)));
    let c = raster_texel(wide, layer, vec2<i32>(i32(lo.x), i32(hi.y)));
    let d = raster_texel(wide, layer, vec2<i32>(hi));
    let top = a * (1.0 - f.x) + b * f.x;
    let bottom = c * (1.0 - f.x) + d * f.x;
    return top * (1.0 - f.y) + bottom * f.y;
}

// Where the guide's log luminance is held, in stops under mid grey, as
// `GUIDE_FLOOR` in `finish.rs`.
const GUIDE_FLOOR: f32 = -12.0;

// The guide at a source position for the source pixel `px`, as
// `Guide::at` in `finish.rs`: over the three by three cells about it,
// weighted by a quadratic B-spline, the least-squares line from the
// cells' own values (y) to the plane's (x), read at the pixel's own, its
// slope held to 0..1, so a pixel by an edge reads its own side of it.
// The line's regularizer is the cells' (z), more in fine structure.
// By texel in f32, the edges clamped, for the reason `raster_at` gives:
// a filtered read comes back at about half precision.
fn guide_at(pos: vec2<f32>, px: vec3<f32>) -> f32 {
    let own = max(log2(max(dot(LUMA, px), 1e-6) / MID_GREY), GUIDE_FLOOR);
    let size = vec2<i32>(textureDimensions(guide));
    let at = pos / (p.guide.x / f32(size.x));
    let lo = floor(at);
    let f = at - lo - vec2<f32>(0.5);
    let below = 0.5 * (vec2<f32>(0.5) - f) * (vec2<f32>(0.5) - f);
    let mid = vec2<f32>(0.75) - f * f;
    let above = 0.5 * (vec2<f32>(0.5) + f) * (vec2<f32>(0.5) + f);
    let wx = vec3<f32>(below.x, mid.x, above.x);
    let wy = vec3<f32>(below.y, mid.y, above.y);
    let last = size - vec2<i32>(1);
    let about = textureLoad(guide, clamp(vec2<i32>(lo), vec2<i32>(0), last), 0).g;
    var m = vec2<f32>(0.0);
    var cc = 0.0;
    var cg = 0.0;
    var hold = 0.0;
    for (var j = 0; j < 3; j = j + 1) {
        for (var i = 0; i < 3; i = i + 1) {
            let k = clamp(vec2<i32>(lo) + vec2<i32>(i - 1, j - 1), vec2<i32>(0), last);
            let t = textureLoad(guide, k, 0);
            let v = t.rg - vec2<f32>(about);
            let w = wx[i] * wy[j];
            m = m + w * v;
            cc = cc + w * v.y * v.y;
            cg = cg + w * v.y * v.x;
            hold = hold + w * t.b;
        }
    }
    let slope = clamp((cg - m.y * m.x) / (max(cc - m.y * m.y, 0.0) + hold), 0.0, 1.0);
    return about + m.x + slope * (own - about - m.y);
}

// The detail planes at a source position, read by texel and
// interpolated in f32 as `guide_at` reads the guide: the bilinear the
// sampler gives the picture, without the sampler's own rounding of
// the weights, which a plane that changes a stop from one pixel to the
// next would show.
fn planes_at(tex: texture_2d<f32>, pos: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(tex));
    let g = pos - vec2<f32>(0.5);
    let lo = floor(g);
    let f = g - lo;
    let last = size - vec2<i32>(1);
    let a = clamp(vec2<i32>(lo), vec2<i32>(0), last);
    let b = clamp(vec2<i32>(lo) + vec2<i32>(1), vec2<i32>(0), last);
    let t00 = textureLoad(tex, a, 0);
    let t10 = textureLoad(tex, vec2<i32>(b.x, a.y), 0);
    let t01 = textureLoad(tex, vec2<i32>(a.x, b.y), 0);
    let t11 = textureLoad(tex, b, 0);
    let top = t00 + (t10 - t00) * f.x;
    let bottom = t01 + (t11 - t01) * f.x;
    return top + (bottom - top) * f.y;
}

// A shape's value at a source position in units of the width, as
// `Shape::at` in `mask.rs`.
fn shape_at(sh: Shape, uv: vec2<f32>, sample: vec3<f32>) -> f32 {
    var s = 0.0;
    if (sh.kind == 0u) {
        let d = sh.a.zw - sh.a.xy;
        let len2 = dot(d, d);
        if (len2 >= 1e-12) {
            let q = uv - sh.a.xy;
            var t = dot(q, d) / len2;
            // Curved, the ramp reads the distance from a parabola
            // (d = y0 - c * x0^2, the idea used by darktable's gradient
            // mask), as `LinearRamp::at` in `mask.rs`.
            if (sh.b.x != 0.0) {
                let across = q.x * d.y - q.y * d.x;
                t = t - sh.b.x * across * across;
            }
            s = 1.0 - step_up(0.0, 1.0, t);
        }
    } else if (sh.kind == 2u) {
        s = raster_at(sh.wide, sh.layer, sh.b.yz, uv.x, uv.y / sh.b.x);
    } else if (sh.kind == 3u) {
        // A raster shape whose raster is not made yet: nothing, which
        // is what `Local::weight` reads a missing raster as. It takes
        // no layer, so it cannot sample the next shape's paint, and
        // its mode and its invert still act, as they do there.
        s = 0.0;
    } else if (sh.kind == 8u) {
        // The whole frame.
        s = 1.0;
    } else if (sh.kind == 4u) {
        // High never under low; an edge at an end of the scale open.
        s = open_window(sample.x, sh.a.x, max(sh.a.y, sh.a.x), sh.a.z, sh.a.w);
    } else if (sh.kind == 7u) {
        // The map's two bytes read as any raster is, by texel and in
        // f32, then put together again: `Raster16::at` to f32's
        // rounding, as each half's bilinear adds up to the whole's.
        let v = uv.y / sh.b.x;
        let high = raster_at(sh.wide, sh.layer, sh.b.yz, uv.x, v);
        let low = raster_at(sh.wide, sh.layer + 1u, sh.b.yz, uv.x, v);
        let depth = (high * 65280.0 + low * 255.0) / 65535.0;
        s = open_window(depth, sh.a.x, sh.a.y, sh.a.z, sh.a.w);
    } else if (sh.kind == 5u) {
        // No chroma, no hue: a true grey is in no window.
        let chroma = length(sample.yz);
        if (chroma > 0.0) {
            let hue = hue_of(sample.yz);
            let d = abs(wrap360(hue - sh.a.x + 180.0) - 180.0);
            let floor_c = max(sh.a.w, 0.0);
            let fade = clamp(sh.b.x, 0.0, floor_c);
            s = range_window(d, 0.0, sh.a.y, 0.0, sh.a.z) * step_up(floor_c - fade, floor_c, chroma);
        }
    } else {
        let sc = vec2<f32>(sin(sh.b.x), cos(sh.b.x));
        let dxy = uv - sh.a.xy;
        let xy = vec2<f32>(sc.y * dxy.x + sc.x * dxy.y, -sc.x * dxy.x + sc.y * dxy.y) / max(sh.a.zw, vec2<f32>(1e-6));
        let e = length(xy);
        let feather = clamp(sh.b.y, 0.0, 1.0);
        if (feather < 1e-6) {
            s = select(0.0, 1.0, e < 1.0);
        } else {
            s = 1.0 - smoothstep(1.0 - feather, 1.0, e);
        }
    }
    if ((sh.flags & 4u) != 0u) { s = 1.0 - s; }
    return s;
}

// Nothing below `e0`, one from `e1` on, Hermite's step between; a
// hard step at `e1`, which is in, when the two meet: `smoothstep` in
// `mask.rs`, which WGSL's own leaves undefined for that case.
fn step_up(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 - e0 < 1e-6) {
        return select(0.0, 1.0, x >= e1);
    }
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// `range_window` on a scale from 0 to 1 whose ends are open: a `low`
// at 0 or under takes everything below, a `high` at 1 or over
// everything above, whatever the feathers, as `open_window` in
// `mask.rs`. A luminance window's and a depth window's.
fn open_window(x: f32, low: f32, high: f32, low_f: f32, high_f: f32) -> f32 {
    var rise = 1.0;
    if (low > 0.0) {
        rise = step_up(low - max(low_f, 0.0), low, x);
    }
    var fall = 1.0;
    if (high < 1.0) {
        fall = step_up(-high - max(high_f, 0.0), -high, -x);
    }
    return rise * fall;
}

// One from `low` to `high`, rising from nothing `low_f` below and
// falling to nothing `high_f` above, as `window` in `mask.rs`.
fn range_window(x: f32, low: f32, high: f32, low_f: f32, high_f: f32) -> f32 {
    return step_up(low - low_f, low, x) * step_up(-high - high_f, -high, -x);
}

// A working-space color in Oklab, as `oklab` in `finish.rs`.
fn to_oklab(c: vec3<f32>) -> vec3<f32> {
    let lms = signed_cbrt(vec3<f32>(dot(p.ok_in0.xyz, c), dot(p.ok_in1.xyz, c), dot(p.ok_in2.xyz, c)));
    return LMS_TO_LAB * lms;
}

// A 3x3 matrix undone, by its columns' cross products over the
// determinant, as `invert3` in the engine; the identity for one too
// near singular to undo, which no white balance matrix is.
fn inverse3(m: mat3x3<f32>) -> mat3x3<f32> {
    let a = m[0];
    let b = m[1];
    let c = m[2];
    let det = dot(a, cross(b, c));
    if (abs(det) < 1e-12) {
        return mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0));
    }
    return transpose(mat3x3<f32>(cross(b, c), cross(c, a), cross(a, b))) * (1.0 / det);
}

// Back from Oklab to the working space, as `Oklab::to_rgb`.
fn from_oklab(lab: vec3<f32>) -> vec3<f32> {
    let lms = LAB_TO_LMS * lab;
    let lin = lms * lms * lms;
    return vec3<f32>(dot(p.ok_out0.xyz, lin), dot(p.ok_out1.xyz, lin), dot(p.ok_out2.xyz, lin));
}

// A local's mask at a source position: its shapes joined or taken
// away in order, as `Mask::at`. Only the switched-on shapes are
// uploaded (`Mask::live`), so one switched off is absent from the
// join here as it is there, whatever its mode.
fn mask_at(l: Local, uv: vec2<f32>, sample: vec3<f32>) -> f32 {
    // Nothing live is nothing everywhere, `invert` or not, as `Mask::at_with`.
    if (l.shapes_count == 0u) { return 0.0; }
    var acc = 0.0;
    for (var i = 0u; i < l.shapes_count; i = i + 1u) {
        let sh = shapes[l.shapes_start + i];
        if (sh.kind == 6u) {
            // Its paint adds and its cut takes away, as `Mask::at_cut`.
            let v = uv.y / sh.b.x;
            let paint = raster_at(sh.wide, sh.layer, sh.b.yz, uv.x, v);
            let cut = raster_at(sh.wide, sh.layer + 1u, sh.b.yz, uv.x, v);
            acc = clamp(acc + paint - acc * paint - cut * acc, 0.0, 1.0);
            continue;
        }
        let s = shape_at(sh, uv, sample);
        let mode = sh.flags & 3u;
        if (mode == 1u) {
            acc = acc * (1.0 - s);
        } else if (mode == 2u) {
            acc = acc * s;
        } else {
            acc = acc + s - acc * s;
        }
    }
    if (l.invert != 0u) { acc = 1.0 - acc; }
    return acc;
}

// Where shadows acts, in stops over mid grey, as `finish.rs` has it.
const SHADOWS_RAMP: vec2<f32> = vec2<f32>(-3.5, 0.0);
// Where highlights acts, by the frame's own range, as `finish.rs` has
// it: the least and most span, the rise and the ease as shares of the
// span, how much of the peak eases off, and the peak.
const HIGHLIGHTS_SPAN: vec2<f32> = vec2<f32>(1.6, 3.5);
const HIGHLIGHTS_RISE: vec2<f32> = vec2<f32>(-0.3, 0.75);
const HIGHLIGHTS_EASE: vec2<f32> = vec2<f32>(0.75, 1.2);
const HIGHLIGHTS_EASE_DEPTH: f32 = 0.5;
const HIGHLIGHTS_PEAK: f32 = 0.42;
// Where midtones acts, by the frame's own range, as `finish.rs` has
// it: its peak, how far under the span's foot it is full, how far it
// reaches either way from there, and what the summed slider is held to.
const MIDTONES_PEAK: f32 = 0.4375;
const MIDTONES_UNDER_FOOT: f32 = 0.5;
const MIDTONES_REACH: f32 = 1.75;
const MIDTONES_LIMIT: f32 = 2.0;
// What the summed shadows and highlights are held to, as `finish.rs`
// has it: the sliders' own limit, as the midtones is.
const SHADOWS_LIMIT: f32 = 2.0;
const HIGHLIGHTS_LIMIT: f32 = 2.0;

// The foot of the highlights ramp's span and the span, in stops over
// mid grey as `shape` reads a region, as `highlights_span` in
// `finish.rs`: hung from the frame's top, its width the frame's
// median to top held to `HIGHLIGHTS_SPAN`.
fn highlights_span(range: vec2<f32>, exposure: f32, contrast: f32) -> vec2<f32> {
    let k = max(contrast, MIN_CONTRAST);
    let top = k * (range.y + exposure);
    let median = k * (range.x + exposure);
    let width = clamp(top - median, HIGHLIGHTS_SPAN.x, HIGHLIGHTS_SPAN.y);
    return vec2<f32>(top - width, width);
}

// The highlights' share by where a region sits in the span, as
// `highlights_weight` in `finish.rs`.
fn highlights_weight(g: f32, span: vec2<f32>) -> f32 {
    let u = (g - span.x) / span.y;
    return HIGHLIGHTS_PEAK * smoothstep(HIGHLIGHTS_RISE.x, HIGHLIGHTS_RISE.y, u)
        * (1.0 - HIGHLIGHTS_EASE_DEPTH * smoothstep(HIGHLIGHTS_EASE.x, HIGHLIGHTS_EASE.y, u));
}
// The midtones' share by where a region sits in the span, as
// `midtones_weight` in `finish.rs`: a bell full `MIDTONES_UNDER_FOOT`
// under the span's foot, nothing `MIDTONES_REACH` either way from there.
fn midtones_weight(g: f32, span: vec2<f32>) -> f32 {
    let d = g - (span.x - MIDTONES_UNDER_FOOT);
    return MIDTONES_PEAK * (1.0 - smoothstep(0.0, 1.0, abs(d) / MIDTONES_REACH));
}
// A merge's kept range as the highlights' negative travel pulls it,
// as `Kept` in `finish.rs`: the frame's median and top at the
// picture's exposure and contrast, the pull's knee (the span's least
// under display white), and what the full travel takes off the top.
// No excess: no pull. The constants and the pull are greycard-edit's
// `kept`, which the finish and Auto share.
const HIGHLIGHTS_TRAVEL: f32 = 2.0;
const KEPT_KNEE: f32 = 0.5;

fn kept_of(range: vec2<f32>, exposure: f32, contrast: f32, headroom: f32) -> vec4<f32> {
    if (headroom <= 0.0) {
        return vec4<f32>(0.0);
    }
    let k = max(contrast, MIN_CONTRAST);
    let top = k * (range.y + exposure);
    let median = k * (range.x + exposure);
    let excess = min(top - p.white.y, k * headroom);
    if (excess <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(median, top, p.white.y - HIGHLIGHTS_SPAN.x, excess);
}

// The pull's soft knee, as `Kept::pull`.
fn kept_ramp(u: f32) -> f32 {
    return u - KEPT_KNEE * (1.0 - exp(-u / KEPT_KNEE));
}

// A region reading `g` with `share` of the pull on it.
fn kept_pull(kept: vec4<f32>, g: f32, share: f32) -> f32 {
    let u = g - kept.z;
    if (u <= 0.0) {
        return g;
    }
    return g - share * kept.w * kept_ramp(u) / kept_ramp(kept.y - kept.z);
}

// How far the blended whites may go either way, as `WHITES_RANGE` in
// `finish.rs`: the exponent has a pole at display white and the sliders
// of a picture and its masks add, so the value arriving here is not
// the slider's ±2.
const WHITES_RANGE: vec2<f32> = vec2<f32>(-3.5, 2.0);
// How far short of the pole the whites is held, as `WHITES_POLE_GAP` in
// `finish.rs`: a profile curve's white can be under the slider's top.
const WHITES_POLE_GAP: f32 = 0.47;
// Where the white point pivots: the foot of the frame's span held to
// this, as `WHITES_PIVOT` in `finish.rs`.
const WHITES_PIVOT: vec2<f32> = vec2<f32>(-2.5, 0.0);

// The whites control, as `white_point` in `finish.rs`: a power about
// the pivot (the foot of the frame's span, held; `whites_pivot`) on the luminance
// over it, its exponent eased in over the
// first stop, that brings a luminance `whites` stops under display white
// (the shoulder's, `p.white.y`, where the raw clips) to display
// white; nothing at or under the pivot. A gain on all three
// channels, so hue holds.
fn white_point(c: vec3<f32>, whites: f32, pivot: f32) -> vec3<f32> {
    let y = dot(LUMA, c);
    let u = log2(max(y, 1e-12) / MID_GREY) - pivot;
    if (whites == 0.0 || u <= 0.0) {
        return c;
    }
    let reach = p.white.y - pivot;
    let top = clamp(reach - WHITES_POLE_GAP, 0.0, WHITES_RANGE.y);
    let w = min(max(whites, WHITES_RANGE.x), top);
    var power = reach / (reach - w);
    power = 1.0 + (power - 1.0) * smoothstep(0.0, 1.0, u);
    return c * exp2(u * (power - 1.0));
}

// Whites down's roll over display white, as `whites_roll` in
// `finish.rs` and `whites_roll_pull` in Auto: after the white point,
// what it leaves over white comes under it in order, by a pull on the
// brightest channel's stops from display white: nothing more than the
// softness under the knee, a slope of `WHITES_ROLL.x` over it to the
// reach, which lands on white, and one again past it, both corners
// rounded. The knee is under white, the room the lights come into, so
// the band under white darkens on any frame. One gain on all three
// channels, so hue holds.
const WHITES_ROLL: vec3<f32> = vec3<f32>(0.2, 0.1, 0.1);

fn roll_ramp(z: f32, w: f32) -> f32 {
    if (z <= 0.0) {
        return 0.0;
    }
    if (z < 2.0 * w) {
        return z * z / (4.0 * w);
    }
    return z - w;
}

fn whites_roll(c: vec3<f32>, whites: f32) -> vec3<f32> {
    if (whites >= 0.0) {
        return c;
    }
    let s = WHITES_ROLL.x;
    let w = WHITES_ROLL.y;
    let down = -max(whites, WHITES_RANGE.x);
    let e = WHITES_ROLL.z;
    let reach = down * down * down / (down * down + e * e);
    let knee = -s * reach / (1.0 - s);
    let n = max(c.r, max(c.g, c.b));
    let t = log2(max(n, 1e-12) / MID_GREY) - p.white.y;
    let pull = (1.0 - s) * (roll_ramp(t - knee + w, w) - roll_ramp(t - reach + w, w));
    if (pull == 0.0) {
        return c;
    }
    return c * exp2(-pull);
}

// The edit's shape of the scene before the curve, as `shape` in
// `finish.rs`: contrast as a power about mid grey per channel, before
// the shoulder, so the mid-tone slope changes and the top still rolls
// off; then the shifts, a gain from the region's luminance (`g`, the
// guide plane's, already at this pixel's exposure and contrast) so the
// texture inside a region keeps its contrast and its hue holds;
// shadows first, midtones on where shadows put the region, and
// highlights on where midtones put it, so the three never turn the
// curve back; then the white point, pivoted at
// the foot of the frame's span, and down, its roll over white; then the
// black point with scene white held.
fn shape(x: vec3<f32>, look: Look, g: f32, has_guide: bool, span: vec2<f32>, kept: vec4<f32>) -> vec3<f32> {
    let c = MID_GREY * pow(max(x, vec3<f32>(0.0)) / MID_GREY, vec3<f32>(look.contrast));
    let l = select(log2(max(dot(LUMA, c), 1e-6) / MID_GREY), g, has_guide);
    var lifted = l + clamp(look.shadows, -SHADOWS_LIMIT, SHADOWS_LIMIT) * (1.0 - smoothstep(SHADOWS_RAMP.x, SHADOWS_RAMP.y, l));
    // The middle on the frame's own span, as the whites' pivot is.
    if (look.midtones != 0.0) {
        lifted = lifted + clamp(look.midtones, -MIDTONES_LIMIT, MIDTONES_LIMIT) * midtones_weight(lifted, span);
    }
    // A merge's kept range pulled under display white first, the ramp
    // then on its span as pulled; the whites' pivot stays on `span`.
    let highlights = clamp(look.highlights, -HIGHLIGHTS_LIMIT, HIGHLIGHTS_LIMIT);
    var read = lifted;
    var ramp_span = span;
    if (kept.w > 0.0 && highlights < 0.0) {
        let share = clamp(-highlights / HIGHLIGHTS_TRAVEL, 0.0, 1.0);
        read = kept_pull(kept, lifted, share);
        let top = kept_pull(kept, kept.y, share);
        let width = clamp(top - kept_pull(kept, kept.x, share), HIGHLIGHTS_SPAN.x, HIGHLIGHTS_SPAN.y);
        ramp_span = vec2<f32>(top - width, width);
    }
    let shifted = read + highlights * highlights_weight(read, ramp_span);
    let pivot = select(clamp(span.x, WHITES_PIVOT.x, WHITES_PIVOT.y), p.tone.z, p.tone.w > 0.5);
    return black_point(whites_roll(white_point(c * exp2(shifted - l), look.whites, pivot), look.whites), look.blacks);
}

// The blacks, as `black_point` in `finish.rs`: a crush is an offset
// and a scale that hold scene white; a lift is a gain on the luminance,
// `BLACKS_LIFT` stops at the slider's top, full in the deep shadows and
// fading out over `BLACKS_RAMP`, so it opens them without a veil.
const BLACKS_TOP: f32 = 0.3;
const BLACKS_LIFT: f32 = 1.2;
const BLACKS_RAMP: vec2<f32> = vec2<f32>(-5.0, 1.5);

fn black_point(c: vec3<f32>, blacks: f32) -> vec3<f32> {
    if (blacks <= 0.0) {
        let black = -blacks * MID_GREY;
        return max((c - black) / (1.0 - black), vec3<f32>(0.0));
    }
    let u = log2(max(dot(LUMA, c), 1e-9) / MID_GREY);
    let fade = 1.0 - smoothstep(BLACKS_RAMP.x, BLACKS_RAMP.y, u);
    return max(c, vec3<f32>(0.0)) * exp2(BLACKS_LIFT * blacks / BLACKS_TOP * fade);
}

fn band_value(v0: vec4<f32>, v1: vec4<f32>, i: u32) -> f32 {
    if (i < 4u) { return v0[i]; }
    return v1[i - 4u];
}

fn signed_cbrt(v: vec3<f32>) -> vec3<f32> {
    return sign(v) * pow(abs(v), vec3<f32>(1.0 / 3.0));
}

fn wrap360(v: f32) -> f32 {
    return v - 360.0 * floor(v / 360.0);
}

// The hue of Oklab's a and b in degrees, 0 to 360; 0 where both are
// zero, as Rust's `atan2` has it there, which WGSL leaves to the
// driver. Wherever a hue is read its weight goes with the chroma, so
// the value matters only in being a number.
fn hue_of(ab: vec2<f32>) -> f32 {
    if (all(ab == vec2<f32>(0.0))) {
        return 0.0;
    }
    return wrap360(degrees(atan2(ab.y, ab.x)));
}

// The Oklab chroma the mixer trusts a hue fully at, and the mean's
// radius, as `mixer.rs` has them.
const CHROMA_FULL: f32 = 0.03;
const MEAN_RADIUS: i32 = 2;
// Stops of light at a black and white weight of one, the degrees of
// hue a color reads the weights over at a saturation of one and the
// least, and the wide mean's step, taps a side, distance, and the
// least lightness that distance is over, as `bw.rs` and `finish.rs`
// have them.
const BW_RANGE: f32 = 1.0;
const BW_BREADTH: f32 = 1.6;
const BW_STRETCH_MIN: f32 = 1.0;
const BW_WIDE_STEP: f32 = 4.0;
const BW_WIDE_TAPS: i32 = 2;
const BW_WIDE_SIGMA: f32 = 0.04;
const BW_LIGHT_FLOOR: f32 = 1e-4;

// Degrees either side of its hue a color of this Oklab chroma and
// lightness reads the black and white's weights over, as `stretch` in
// `bw.rs`. Its inputs are held to where the quotient is a number or
// infinite: no chroma, or a chroma that is no number, reads the widest
// stretch, and a lightness under black, or none, the narrowest, as
// there.
fn bw_stretch(chroma: f32, lightness: f32) -> f32 {
    if (!(chroma > 0.0)) {
        return 180.0;
    }
    let light = select(0.0, lightness, lightness > 0.0);
    return clamp(BW_BREADTH * light / chroma, BW_STRETCH_MIN, 180.0);
}

// The integral of the broken line through the black and white's
// weights from the red band's center to `hue`, round the circle as
// many times as it goes, as `integral` in `bw.rs`.
fn bw_integral(look: Look, hue: f32) -> f32 {
    let x = hue - BAND_CENTERS[0];
    let turns = floor(x / 360.0);
    var rest = x - 360.0 * turns;
    var total = 0.0;
    var part = 0.0;
    for (var k = 0u; k < 8u; k = k + 1u) {
        var next = BAND_CENTERS[0] + 360.0;
        if (k + 1u < 8u) {
            next = BAND_CENTERS[k + 1u];
        }
        let span = next - BAND_CENTERS[k];
        let a = look.bw_w[k];
        let b = look.bw_w[(k + 1u) % 8u];
        let area = 0.5 * span * (a + b);
        total = total + area;
        if (rest >= span) {
            part = part + area;
            rest = rest - span;
        } else if (rest >= 0.0) {
            part = part + rest * a + 0.5 * rest * rest * (b - a) / span;
            rest = -1.0;
        }
    }
    return turns * total + part;
}

// The black and white's weights' mean over `reach` degrees either side
// of `hue`, as `mean_weight` in `bw.rs`.
fn bw_weight(look: Look, hue: f32, stretch: f32) -> f32 {
    return (bw_integral(look, hue + stretch) - bw_integral(look, hue - stretch)) / (2.0 * stretch);
}

// The texture position holding a position of the source the view is
// in, which is the texture turned `source_turn` quarters clockwise:
// the inverse of `orient`'s Rotate90, Rotate180 and Rotate270 in
// continuous coordinates, so a pixel center lands on a pixel center.
fn texel_at(at: vec2<f32>) -> vec2<f32> {
    let turn = u32(p.source_turn + 0.5) % 4u;
    if (turn == 1u) {
        return vec2<f32>(at.y, p.image.x - at.x);
    }
    if (turn == 2u) {
        return p.image - at;
    }
    if (turn == 3u) {
        return vec2<f32>(p.image.y - at.y, at.x);
    }
    return at;
}

// A position of the texture at the source's full size, in the
// texels the texture holds. A picture that went up whole is read
// where it was, with no arithmetic on the way, so it draws as it
// always did. One reduced by `k` (`reduce::plane`) holds pixels
// [k i, k i + k) in texel i, the last box padded with the edge: its
// texel centers are at the box centers, so the position is divided
// by k and nothing else.
fn to_texture(s: vec2<f32>) -> vec2<f32> {
    let k = p.minify.y;
    if (k > 1.5) {
        return s / k;
    }
    return s;
}

// The frame pixel under a target position, as `to_source` in the edit
// crate begins.
fn frame_at(pt: vec2<f32>) -> vec2<f32> {
    return (pt - p.tile.xy - p.view * 0.5) / p.zoom + p.center;
}

// How much of the square `across` wide about the frame position `q`
// the picture covers: the share of a grid of points over it, four a
// side, that fall on the source, as `covered` in the render crate's
// `geometry.rs` counts them.
fn covered(q: vec2<f32>, across: f32) -> f32 {
    var on = 0.0;
    for (var k = 0; k < 16; k = k + 1) {
        let o = (vec2<f32>(f32(k % 4), f32(k / 4)) + 0.5) / 4.0 - 0.5;
        let s = source_of(q + o * across);
        if (s.x >= 0.0 && s.y >= 0.0 && s.x < p.image.x && s.y < p.image.y) {
            on = on + 1.0;
        }
    }
    return on / 16.0;
}

// The source position under a frame position: the perspective first,
// its divisor held above the horizon as `to_source` holds it, then
// the turn.
fn source_of(q: vec2<f32>) -> vec2<f32> {
    let r0 = p.frame_origin + q - p.plane * 0.5;
    let r = r0 / max(1.0 + dot(p.persp.xy, r0), 1e-4);
    return p.image * 0.5 + vec2<f32>(dot(p.turn0, r), dot(p.turn1, r));
}

// A texture of the source's size averaged over the target pixel
// centered at `pt`: `n` by `n` taps, one at the middle of each of as
// many equal cells of the pixel, each taken through the view to the
// source, read through the turn, and read by the sampler's bilinear.
// The planes too: `planes_at`'s exact weights matter where one tap is
// all a pixel shows, a stop's step seen magnified, and are lost in the
// mean of many, at four loads a tap. `minify::footprint_mean` is its
// reference. A tap past the source's edge reads the edge, as the
// sampler clamps.
fn footprint_mean(tex: texture_2d<f32>, pt: vec2<f32>, n: u32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(tex));
    let cell = 1.0 / f32(n);
    var acc = vec4<f32>(0.0);
    for (var j = 0u; j < n; j = j + 1u) {
        for (var i = 0u; i < n; i = i + 1u) {
            let off = (vec2<f32>(f32(i), f32(j)) + 0.5) * cell - 0.5;
            let s = texel_at(source_of(frame_at(pt + off)));
            acc = acc + textureSampleLevel(tex, samp, to_texture(s) / size, 0.0);
        }
    }
    return acc / f32(n * n);
}

// The mean Oklab a and b of the texture about a position, a 5x5 box
// with the edges clamped, as `local_ab` in `finish.rs`: each tap
// through the white balance and to Oklab, then the mean. The edges are
// the frame's (`frame_texels`), as the export, which has the frame
// alone, has them.
fn local_ab(s: vec2<f32>) -> vec2<f32> {
    // #if EDGE
    if (p.edge_size.w > 0.5) {
        let e = edge_texels();
        return local_ab_in(src, clamp(vec2<i32>(floor(s)), e.xy, e.zw), e.xy, e.zw);
    }
    // #endif
    return local_ab_of(src, s);
}

// `local_ab` of another texture of the source's size.
fn local_ab_of(tex: texture_2d<f32>, s: vec2<f32>) -> vec2<f32> {
    let edges = frame_texels(vec2<i32>(textureDimensions(tex)) - vec2<i32>(1, 1));
    return local_ab_in(tex, clamp(vec2<i32>(floor(s)), edges.xy, edges.zw), edges.xy, edges.zw);
}

// `local_ab_of` about the texel `center`, its taps held to `lo` and
// `hi`.
fn local_ab_in(tex: texture_2d<f32>, center: vec2<i32>, lo: vec2<i32>, hi: vec2<i32>) -> vec2<f32> {
    var acc = vec2<f32>(0.0);
    var count = 0;
    for (var j = -MEAN_RADIUS; j <= MEAN_RADIUS; j = j + 1) {
        let sy = clamp(center.y + j, lo.y, hi.y);
        for (var i = -MEAN_RADIUS; i <= MEAN_RADIUS; i = i + 1) {
            let sx = clamp(center.x + i, lo.x, hi.x);
            var t = textureLoad(tex, vec2<i32>(sx, sy), 0).rgb;
            // #if EDGE
            // Only the source's taps are let past the texture's edges.
            if (off_source(vec2<i32>(sx, sy))) {
                t = edge_load(vec2<i32>(sx, sy)).rgb;
            }
            // #endif
            // A texel that is no number, or past any light, is left
            // out (`pixel_lab` in `finish.rs` leaves out such a pixel
            // too): one would make the whole box none, a square as
            // wide as the mean. Read before any arithmetic on it.
            if (texel_kept(t)) {
                let c = vec3<f32>(dot(p.w0.xyz, t), dot(p.w1.xyz, t), dot(p.w2.xyz, t));
                let lms = signed_cbrt(vec3<f32>(dot(p.ok_in0.xyz, c), dot(p.ok_in1.xyz, c), dot(p.ok_in2.xyz, c)));
                acc = acc + (LMS_TO_LAB * lms).yz;
                count = count + 1;
            }
        }
    }
    if (count == 0) {
        return vec2<f32>(0.0);
    }
    return acc / f32(count);
}

// The largest magnitude of a texel the means read, as
// `finish::TAP_LIMIT`: far past any light the develop lets in (65504).
const TAP_LIMIT: f32 = 1e30;

// Whether the means take texel `t`: every channel a finite number of at
// most `TAP_LIMIT`. Two tests, as a compiler may defeat either alone:
// the bits, an exponent of all ones being an infinity or a NaN, taken
// through `zero` so that a compiler assuming no NaN cannot fold the
// test away as a class check; and the magnitude, which a NaN or an
// infinity fails in the hardware's comparison. `zero` is the sign bit
// of the frame's width, a uniform no driver can know: zero, as the
// width is positive, and were it one the XOR would move only the
// lowest bit of the mantissa, never the exponent the test reads.
fn texel_kept(t: vec3<f32>) -> bool {
    let zero = bitcast<u32>(p.frame_size.x) >> 31u;
    let e = (bitcast<vec3<u32>>(t) ^ vec3<u32>(zero)) & vec3<u32>(0x7f800000u);
    return all(e != vec3<u32>(0x7f800000u)) && all(abs(t) <= vec3<f32>(TAP_LIMIT));
}

// The black and white's mean of Oklab L, a, and b about a texture
// position, as `wide_lab_at` in `finish.rs`: taps `bw_wide_step`
// texels apart, each a texel's own L, a, and b through the white
// balance, weighed by the distance of its a and b from `local`, the
// 5x5 mean there, over the texel's own lightness; that lightness and
// that mean count as one tap more. The taps are held to the frame's
// texels (`frame_texels`), as the export, which has the frame alone,
// holds them to its edges.
fn wide_lab(s: vec2<f32>, local: vec2<f32>) -> vec3<f32> {
    // #if EDGE
    if (p.edge_size.w > 0.5) {
        let e = edge_texels();
        return wide_lab_in(clamp(vec2<i32>(floor(s)), e.xy, e.zw), local, e.xy, e.zw);
    }
    // #endif
    let edges = frame_texels(vec2<i32>(textureDimensions(src)) - vec2<i32>(1, 1));
    return wide_lab_in(clamp(vec2<i32>(floor(s)), edges.xy, edges.zw), local, edges.xy, edges.zw);
}

// The wide mean's taps' spacing in the texels of the source as it went
// up, reduced (`p.minify.y`) or not.
fn wide_step() -> i32 {
    let k = p.minify.y;
    return bw_wide_step(select(1.0, 1.0 / k, k > 1.5));
}

// `wide_lab` about the texel `center`, its taps held to `lo` and `hi`.
fn wide_lab_in(center: vec2<i32>, local: vec2<f32>, lo: vec2<i32>, hi: vec2<i32>) -> vec3<f32> {
    let step = wide_step();
    let own = wide_tap(center);
    let sigma = BW_WIDE_SIGMA * max(own.x, BW_LIGHT_FLOOR);
    let falloff = -0.5 / (sigma * sigma);
    var acc = vec3<f32>(own.x, local);
    var total = 1.0;
    for (var j = -BW_WIDE_TAPS; j <= BW_WIDE_TAPS; j = j + 1) {
        let sy = clamp(center.y + j * step, lo.y, hi.y);
        for (var i = -BW_WIDE_TAPS; i <= BW_WIDE_TAPS; i = i + 1) {
            let sx = clamp(center.x + i * step, lo.x, hi.x);
            var raw = textureLoad(src, vec2<i32>(sx, sy), 0).rgb;
            // #if EDGE
            if (off_source(vec2<i32>(sx, sy))) {
                raw = edge_load(vec2<i32>(sx, sy)).rgb;
            }
            // #endif
            // A texel the means leave out counts for nothing, as
            // `wide_lab` in `finish.rs` skips it.
            if (!texel_kept(raw)) {
                continue;
            }
            let t = lab_of(raw);
            let d = t.yz - local;
            let wt = exp(falloff * dot(d, d));
            acc = acc + wt * t;
            total = total + wt;
        }
    }
    return half_of(acc / total);
}

// `v` to the nearest half float, and to zero under the least normal
// one, as `wide_lab` in `finish.rs` rounds it: what `wide_mean` holds,
// so the mean read from it and the mean worked out where it is drawn
// are one number. A half float that is normal is stored as it is
// whatever a driver does with the rest.
fn half_of(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(half_of_one(v.x), half_of_one(v.y), half_of_one(v.z));
}

// Round one channel to IEEE-754 f16 (ties to even), flushing subnormals to
// +0.0 to match `finish.rs::half_of`. Done with integer bit operations rather
// than `quantizeToF16` because Metal and DX12 fast math can elide an
// f32 -> f16 -> f32 round trip as a no-op.
fn half_of_one(v: f32) -> f32 {
    let bits = bitcast<u32>(v);
    let sign = bits & 0x80000000u;
    let a = bits & 0x7fffffffu;
    if (a > 0x7f800000u) {
        return v;
    }
    if (a >= 0x477ff000u) {
        return bitcast<f32>(sign | 0x7f800000u);
    }
    // Below the midpoint between the largest f16 subnormal and the smallest
    // normal f16 (`2^-14`): rounds to a subnormal or zero, so flush to +0.0.
    if (a < HALF_MIN_REACH) {
        return 0.0;
    }
    // Drop the low 13 mantissa bits with round-to-nearest-even. Values in
    // `[HALF_MIN_REACH, HALF_MIN_BITS)` round up to `HALF_MIN_BITS`.
    let r = (a + 0xfffu + ((a >> 13u) & 1u)) & 0xffffe000u;
    return bitcast<f32>(sign | max(r, HALF_MIN_BITS));
}

// Smallest normal f16 (`2^-14`) as f32 bits, and the smallest f32 that rounds
// up to it under ties-to-even.
const HALF_MIN_BITS: u32 = 0x38800000u;
const HALF_MIN_REACH: u32 = 0x387fe000u;

// The wide mean drawn once into `wide_mean`, a texel of it a texel of
// the source, at the preview's white: `wide_lab_in` about each, its
// taps held to the texture's edges alone, so it holds for any frame.
@fragment
fn fs_wide(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let hi = vec2<i32>(textureDimensions(src)) - vec2<i32>(1, 1);
    let at = vec2<i32>(floor(pos.xy));
    let local = local_ab_in(src, at, vec2<i32>(0), hi);
    return vec4<f32>(wide_lab_in(at, local, vec2<i32>(0), hi), 1.0);
}

// Whether `wide_mean` holds `wide_lab`'s answer at `s`: the source's
// mean at this white, read at a texel inside `p.wide_box`, whose taps,
// and its local mean's, all fall inside the frame's texels, where
// holding them to the frame changes nothing (`wide_mean::held_box`).
// A texel nearer the frame's edge than the taps reach is worked out
// where it is drawn, so a crop moved needs no new mean.
fn wide_held(s: vec2<f32>) -> bool {
    let at = vec2<f32>(floor(s));
    return all(at >= p.wide_box.xy) && all(at <= p.wide_box.zw);
}

// The lowest texel each way (xy) and the highest (zw) the frame's
// pixels fall in, within `limit`: the box of its four corner pixels'
// centers in the texture. A crop, a quarter turn, and a reduced
// texture are exact, so the means read what the export reads at the
// frame's edges; under a straighten or a perspective the export's
// frame is resampled and the box is the nearest the texture holds.
// Worked out once a pixel, however many means read it.
var<private> frame_edges: vec4<i32>;
var<private> have_frame_edges: bool = false;

fn frame_texels(limit: vec2<i32>) -> vec4<i32> {
    if (!have_frame_edges) {
        frame_edges = frame_box();
        have_frame_edges = true;
    }
    let lo = clamp(frame_edges.xy, vec2<i32>(0), limit);
    return vec4<i32>(lo, clamp(frame_edges.zw, lo, limit));
}

// `frame_texels` before the limit.
fn frame_box() -> vec4<i32> {
    let f = p.frame_size - vec2<f32>(0.5);
    let c0 = to_texture(texel_at(source_of(vec2<f32>(0.5, 0.5))));
    let c1 = to_texture(texel_at(source_of(vec2<f32>(f.x, 0.5))));
    let c2 = to_texture(texel_at(source_of(vec2<f32>(0.5, f.y))));
    let c3 = to_texture(texel_at(source_of(f)));
    let lo = vec2<i32>(floor(min(min(c0, c1), min(c2, c3))));
    let hi = vec2<i32>(floor(max(max(c0, c1), max(c2, c3))));
    return vec4<i32>(lo, hi);
}

// A texel's Oklab L, a, and b through the white balance.
fn wide_tap(at: vec2<i32>) -> vec3<f32> {
    // #if EDGE
    if (off_source(at)) {
        return lab_of(edge_load(at).rgb);
    }
    // #endif
    return lab_of(textureLoad(src, at, 0).rgb);
}

// A texel's Oklab L, a, and b through the white balance.
fn lab_of(t: vec3<f32>) -> vec3<f32> {
    let c = vec3<f32>(dot(p.w0.xyz, t), dot(p.w1.xyz, t), dot(p.w2.xyz, t));
    let lms = signed_cbrt(vec3<f32>(dot(p.ok_in0.xyz, c), dot(p.ok_in1.xyz, c), dot(p.ok_in2.xyz, c)));
    return LMS_TO_LAB * lms;
}

// The texels apart the wide mean's taps are at a scale of the
// full-size develop, as `wide_step` in `bw.rs`.
fn bw_wide_step(scale: f32) -> i32 {
    return max(i32(floor(BW_WIDE_STEP * scale + 0.25)), 1);
}

// The Oklab chroma a mid grey takes at a full tint, and the
// lightness the tint is strongest at, as `tint.rs` has them.
const TINT_CHROMA: f32 = 0.1;
const TINT_MID: f32 = 0.5646;

// A tint on Oklab's a and b at a lightness, as `Tint::applied` in
// `tint.rs`: the vector's length is the amount and its direction the
// hue. The pixel's a and b blend toward a target on the tint's hue
// whose chroma is the pixel's own or a floor that peaks at TINT_MID
// and is nothing at black or at twice it, whichever is more: a
// straight line in a and b, so an opposite color passes through grey
// and never through the hues between.
fn tint_ab(tint: vec2<f32>, lightness: f32, ab: vec2<f32>) -> vec2<f32> {
    let amount = clamp(length(tint), 0.0, 1.0);
    if (amount <= 0.0) { return ab; }
    let d = (lightness - TINT_MID) / TINT_MID;
    let floor_c = TINT_CHROMA * max(1.0 - d * d, 0.0);
    let want = max(length(ab), floor_c) * (tint / length(tint));
    return ab + amount * (want - ab);
}

// The color mixer, as `mix_with` in `finish.rs`: to Oklab; the hue
// and the confidence read from `ab`, the local mean, when `by_mean`,
// else from the pixel; the two bands the hue lies between share the
// shift of hue and the scales of chroma and lightness, faded by the
// confidence toward grey; applied to the pixel's own a and b; the
// black and white's conversion to a neutral last; back.
fn mix_color(c: vec3<f32>, look: Look, ab: vec2<f32>, wide: vec3<f32>, by_mean: bool, bands: bool) -> vec3<f32> {
    let lms = signed_cbrt(vec3<f32>(dot(p.ok_in0.xyz, c), dot(p.ok_in1.xyz, c), dot(p.ok_in2.xyz, c)));
    let lab = LMS_TO_LAB * lms;
    let chroma = length(lab.yz);
    // The bands at `ab`'s hue where a slider reads them there (`bands`);
    // elsewhere their shares are nothing, read or not.
    var shift = 0.0;
    var sat = 0.0;
    var lum = 0.0;
    if (bands) {
        let seen_ab = select(lab.yz, ab, by_mean);
        let seen = hue_of(seen_ab);
        let trust = smoothstep(0.0, CHROMA_FULL, length(seen_ab));
        var above = 0u;
        for (var k = 0u; k < 8u; k = k + 1u) {
            if (BAND_CENTERS[k] > seen) { above = k; break; }
        }
        let below = (above + 7u) % 8u;
        let span = wrap360(BAND_CENTERS[above] - BAND_CENTERS[below]);
        let t = clamp(wrap360(seen - BAND_CENTERS[below]) / max(span, 1e-3), 0.0, 1.0);
        shift = trust * mix(look.hue[below], look.hue[above], t);
        sat = trust * mix(look.sat[below], look.sat[above], t);
        lum = trust * mix(look.lum[below], look.lum[above], t);
    }
    let light = exp2(lum / 3.0);
    var lab2: vec3<f32>;
    // #if BW
    if (look.bw) {
        // The black and white has the last word here, as `mix_with` in
        // `finish.rs` gives it: the chroma goes, and the band's weight,
        // shared and faded exactly as a mixer slider is, is one more
        // gain on the lightness (`BlackWhite::light` in `bw.rs`). Its
        // hue, chroma, and lightness from the wide mean, as `mix_with`
        // reads them, and the weights' mean over the stretch of hue its
        // saturation reads (`BlackWhite::stops` in `bw.rs`).
        let bw_lab = select(vec3<f32>(lab.x, lab.yz), wide, by_mean);
        let bw_chroma = length(bw_lab.yz);
        let bw_hue = hue_of(bw_lab.yz);
        let bw_reads = bw_weight(look, bw_hue, bw_stretch(bw_chroma, bw_lab.x));
        let bw = smoothstep(0.0, CHROMA_FULL, bw_chroma) * bw_reads * BW_RANGE;
        lab2 = vec3<f32>(lab.x * light * exp2(bw / 3.0), 0.0, 0.0);
    } else {
    // #endif
        let chroma2 = chroma * max(1.0 + sat, 0.0) * light;
        var chroma3 = chroma2;
        if (look.color) {
            chroma3 = chroma2 * color_scale(chroma2, hue_of(lab.yz) + shift, look);
        }
        // The pixel's own a and b scaled by the chroma's change and
        // turned by the shift alone, as `mix_with` in `finish.rs`,
        // rather than rebuilt from the hue through `cos` and `sin`:
        // those Vulkan holds only to an absolute 2^-11, and a saturated
        // primary's near-zero channel, which the round trip lands
        // either side of zero, took that as its sign (100 levels on
        // Mesa, past a steep point curve).
        let k = select(chroma3 / chroma, 0.0, chroma <= 0.0);
        var ab2 = lab.yz * k;
        if (shift != 0.0) {
            let r = radians(shift);
            let cs = cos(r);
            let sn = sin(r);
            ab2 = vec2<f32>(ab2.x * cs - ab2.y * sn, ab2.x * sn + ab2.y * cs);
        }
        lab2 = vec3<f32>(lab.x * light, ab2);
    // #if BW
    }
    // #endif
    // The tint last, after the conversion and by addition, as
    // `Tint::applied` in `tint.rs` does it: a mono picture takes a
    // local tint, which is what hand-coloring is.
    lab2 = vec3<f32>(lab2.x, tint_ab(look.tint, lab2.x, lab2.yz));
    let lms2 = LAB_TO_LMS * lab2;
    let lin = lms2 * lms2 * lms2;
    let out = vec3<f32>(dot(p.ok_out0.xyz, lin), dot(p.ok_out1.xyz, lin), dot(p.ok_out2.xyz, lin));
    // A channel under `RESIDUE` of the largest is the round trip's
    // rounding, not the picture: zero, as `snap_residue` in `finish.rs`.
    let top = max(max(abs(out.x), abs(out.y)), abs(out.z));
    return select(out, vec3<f32>(0.0), abs(out) < vec3<f32>(RESIDUE * top));
}

// Global vibrance and saturation's further scale of chroma, as
// `Color::scale` in `color.rs`: saturation flat, vibrance leaning
// on the room left below an Oklab chroma of 0.3 and backing off
// toward the skin hue at 55 degrees, where it acts at half.
fn color_scale(chroma: f32, hue_degrees: f32, look: Look) -> f32 {
    let sat_scale = max(1.0 + look.saturation, 0.0);
    let room = clamp(1.0 - chroma / 0.3, 0.0, 1.0);
    let d = abs(wrap360(hue_degrees - 55.0 + 180.0) - 180.0);
    let protect = 1.0 - 0.5 * (1.0 - smoothstep(15.0, 45.0, d));
    let vib_scale = max(1.0 + look.vibrance * room * protect, 0.0);
    return sat_scale * vib_scale;
}

// `SHADE_BLACK` and `SHADE_LIGHT` in `finish.rs`: the light the color
// shifts read as black, and from which they read it as it is.
const SHADE_BLACK: f32 = 2e-6;
const SHADE_LIGHT: f32 = 4e-6;

// The color curves, as `shade` in `finish.rs`: to Oklab, a and b
// shifted by the global table at the lightness and each local's by
// its weight, back.
fn shade(c_in: vec3<f32>, count: u32, weights: array<f32, 16>) -> vec3<f32> {
    // Under `SHADE_LIGHT` the shift is read on the light faded to black
    // and its change added to the pixel as it is, as `shade_by` does:
    // the cube root's slope at zero would make a rounding's residue a
    // cast.
    let top = max(c_in.x, max(c_in.y, c_in.z));
    if (top >= SHADE_LIGHT) {
        return shade_full(c_in, count, weights);
    }
    let t = clamp((top - SHADE_BLACK) / (SHADE_LIGHT - SHADE_BLACK), 0.0, 1.0);
    let g = t * (2.0 - t);
    let read = c_in * (g * g * g);
    return c_in - read + shade_full(read, count, weights);
}

fn shade_full(c: vec3<f32>, count: u32, weights: array<f32, 16>) -> vec3<f32> {
    let lms = signed_cbrt(vec3<f32>(dot(p.ok_in0.xyz, c), dot(p.ok_in1.xyz, c), dot(p.ok_in2.xyz, c)));
    let lab = LMS_TO_LAB * lms;
    let v = clamp(lab.x, 0.0, 1.0) * 255.0;
    let i = min(u32(v), 254u);
    let f = v - f32(i);
    var shift = mix(curves[256u + i].xy, curves[257u + i].xy, f);
    // #if MASKS
    for (var k = 0u; k < count; k = k + 1u) {
        let w = weights[k] * f32(locals[k].enabled) * locals[k].tone.y;
        if (w <= 0.0 || locals[k].shaded < 0.5) { continue; }
        let base = k * 512u + 256u + i;
        shift = shift + w * mix(local_tables[base].xy, local_tables[base + 1u].xy, f);
    }
    // #endif
    let lab2 = vec3<f32>(lab.x, lab.yz + shift);
    let lms2 = LAB_TO_LMS * lab2;
    let lin = lms2 * lms2 * lms2;
    return vec3<f32>(dot(p.ok_out0.xyz, lin), dot(p.ok_out1.xyz, lin), dot(p.ok_out2.xyz, lin));
}

// Catmull-Rom's weights for the four taps about a position `t` past
// the second, as `geometry.rs` has them.
fn cubic_weights(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4<f32>(-t3 + 2.0 * t2 - t, 3.0 * t3 - 5.0 * t2 + 2.0, -3.0 * t3 + 4.0 * t2 + t, t3 - t2);
}

// Four taps by their weights, held to the range of the middle two,
// which the position is between, as `held_sum` in `geometry.rs`.
fn held_sum(w: vec4<f32>, a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>) -> vec4<f32> {
    let sum = w.x * a + w.y * b + w.z * c + w.w * d;
    return min(max(sum, min(b, c)), max(b, c));
}

// The fade toward the clip the masks' Texture and Clarity gains are
// put on under, from the pixel's brightest channel, as `clip_fade` in
// the engine's local contrast.
fn detail_fade(c: vec3<f32>) -> f32 {
    let clip = p.detail_clip.x;
    if (clip < 0.0) {
        return 1.0;
    }
    return 1.0 - smoothstep(clip * p.detail_clip.y, clip, max(c.r, max(c.g, c.b)));
}

// The masks' Detail at a pixel, as `detail::apply`: Texture's band as
// a gain under the fade, then Clarity's and Structure's with the fade
// read again before each, then the haze cleared by the transmission at
// the summed amount, bounded as the engine's dehaze bounds the
// global's (`local_clearing`), and
// put on as what it takes off the transmission, `u`, as that has it.
// `k` is the masks' amounts summed by their weights.
fn detail_at(c_in: vec3<f32>, bands: vec4<f32>, k: vec4<f32>) -> vec3<f32> {
    var c = c_in;
    let kt = k.x * p.detail_k.x;
    if (kt != 0.0) {
        c = c * exp2(detail_fade(c) * kt * bands.x);
    }
    let kc = k.y * p.detail_k.y;
    if (kc != 0.0) {
        c = c * exp2(detail_fade(c) * kc * bands.y);
    }
    let ks = k.w * p.detail_clip.z;
    if (ks != 0.0) {
        c = c * exp2(detail_fade(c) * ks * bands.w);
    }
    let s = clamp(k.z, -1.0, 1.0) * p.detail_k.z;
    if (s != 0.0) {
        let a = p.detail.xyz;
        var u: f32;
        if (s > 0.0) {
            let dark = clamp(min(c.r / a.r, min(c.g / a.g, c.b / a.b)), 0.0, 1.0);
            u = clamp(min(s * bands.z, s * dark), 0.0, 1.0 - p.detail_k.w);
        } else {
            u = clamp(s * bands.z, s, 0.0);
        }
        c = (c - a * u) / (1.0 - u);
    }
    return c;
}

// A texture at a position, pixel centers at halves, edges clamped.
fn sample_cubic(tex: texture_2d<f32>, s: vec2<f32>) -> vec4<f32> {
    let f = floor(s - 0.5);
    let wx = cubic_weights(s.x - 0.5 - f.x);
    let wy = cubic_weights(s.y - 0.5 - f.y);
    let limit = vec2<i32>(textureDimensions(tex)) - vec2<i32>(1, 1);
    var rows: array<vec4<f32>, 4>;
    for (var j = 0; j < 4; j = j + 1) {
        let sy = clamp(i32(f.y) + j - 1, 0, limit.y);
        let sx = clamp(vec4<i32>(i32(f.x)) + vec4<i32>(-1, 0, 1, 2), vec4<i32>(0), vec4<i32>(limit.x));
        rows[j] = held_sum(
            wx,
            textureLoad(tex, vec2<i32>(sx.x, sy), 0),
            textureLoad(tex, vec2<i32>(sx.y, sy), 0),
            textureLoad(tex, vec2<i32>(sx.z, sy), 0),
            textureLoad(tex, vec2<i32>(sx.w, sy), 0),
        );
    }
    return held_sum(wy, rows[0], rows[1], rows[2], rows[3]);
}

// #if EDGE
// Whether `at` is no texel of the source.
fn off_source(at: vec2<i32>) -> bool {
    let size = vec2<i32>(textureDimensions(src));
    return any(at < vec2<i32>(0)) || any(at >= size);
}

// The pixel of a side of `n` standing in at `i`, the picture mirrored at
// its edges as often as it takes, as `edges::mirrored`.
fn mirrored(i: i32, n: i32) -> i32 {
    let m = ((i % (2 * n)) + 2 * n) % (2 * n);
    return select(2 * n - 1 - m, m, m < n);
}

// The source's texel at `at` or, past its edge, what stands there: the
// strips' own, held at their ends, or the picture's mirrored, as
// `edges::Past::load`.
fn edge_load(at: vec2<i32>) -> vec4<f32> {
    if (!off_source(at)) {
        return textureLoad(src, at, 0);
    }
    let whole = vec2<i32>(textureDimensions(src));
    if (p.edge_size.w > 1.5) {
        return textureLoad(src, vec2<i32>(mirrored(at.x, whole.x), mirrored(at.y, whole.y)), 0);
    }
    // In the strips' texels, rounded down.
    let by = i32(p.edge_size.z);
    let size = vec2<i32>(p.edge_size.xy);
    let reach = vec4<i32>(p.edge_reach);
    var i = (at - select(vec2<i32>(0), vec2<i32>(by - 1), at < vec2<i32>(0))) / by;
    i = clamp(i, -reach.xy, size - 1 + reach.zw);
    if (i.y < 0) {
        return textureLoad(edge_strips, vec2<i32>(i.x + reach.x, size.y + i.y + reach.y), 0);
    }
    if (i.y >= size.y) {
        return textureLoad(edge_strips, vec2<i32>(i.x + reach.x, i.y + reach.y), 0);
    }
    if (i.x < 0) {
        return textureLoad(edge_strips, vec2<i32>(i.x + reach.x, i.y), 0);
    }
    if (i.x >= size.x) {
        return textureLoad(edge_strips, vec2<i32>(reach.x + i.x - size.x, i.y), 0);
    }
    // A side not reached: the picture's edge.
    return textureLoad(src, clamp(at, vec2<i32>(0), whole - 1), 0);
}

// `sample_cubic` of the source and what is past its edge.
fn edge_cubic(s: vec2<f32>) -> vec4<f32> {
    let f = floor(s - 0.5);
    let wx = cubic_weights(s.x - 0.5 - f.x);
    let wy = cubic_weights(s.y - 0.5 - f.y);
    let at = vec2<i32>(f);
    var rows: array<vec4<f32>, 4>;
    for (var j = 0; j < 4; j = j + 1) {
        rows[j] = held_sum(
            wx,
            edge_load(at + vec2<i32>(-1, j - 1)),
            edge_load(at + vec2<i32>(0, j - 1)),
            edge_load(at + vec2<i32>(1, j - 1)),
            edge_load(at + vec2<i32>(2, j - 1)),
        );
    }
    return held_sum(wy, rows[0], rows[1], rows[2], rows[3]);
}

// `footprint_mean` of the source and what is past its edge: a tap that
// reads only the source goes through the sampler as there, and one that
// does not weighs its four texels here.
fn edge_mean(pt: vec2<f32>, n: u32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(src));
    let cell = 1.0 / f32(n);
    var acc = vec4<f32>(0.0);
    for (var j = 0u; j < n; j = j + 1u) {
        for (var i = 0u; i < n; i = i + 1u) {
            let off = (vec2<f32>(f32(i), f32(j)) + 0.5) * cell - 0.5;
            let s = to_texture(texel_at(source_of(frame_at(pt + off))));
            if (all(s >= vec2<f32>(0.5)) && all(s <= size - 0.5)) {
                acc = acc + textureSampleLevel(src, samp, s / size, 0.0);
            } else {
                let f = floor(s - 0.5);
                let t = s - 0.5 - f;
                let a = vec2<i32>(f);
                let top = mix(edge_load(a), edge_load(a + vec2<i32>(1, 0)), t.x);
                let low = mix(edge_load(a + vec2<i32>(0, 1)), edge_load(a + vec2<i32>(1, 1)), t.x);
                acc = acc + mix(top, low, t.y);
            }
        }
    }
    return acc / f32(n * n);
}

// `frame_texels` of a frame whose picture runs on past the source: the
// box its corners fall in, held to what is there to read.
fn edge_texels() -> vec4<i32> {
    let last = vec2<i32>(textureDimensions(src)) - vec2<i32>(1, 1);
    if (!have_frame_edges) {
        frame_edges = frame_box();
        have_frame_edges = true;
    }
    let reach = vec4<i32>(p.edge_reach * p.edge_size.z);
    let lo = clamp(frame_edges.xy, -reach.xy, last);
    return vec4<i32>(lo, clamp(frame_edges.zw, lo, last + reach.zw));
}
// #endif

// The output sharpen's weight of a tap `d` target pixels out in a blur
// of standard deviation `sigma`, as `output_sharpen::kernel` has it
// before it is summed to one.
fn osharp_weight(d: f32, sigma: f32) -> f32 {
    let s = max(sigma, 1e-3);
    return exp(-(d * d) / (2.0 * s * s));
}

// The encoded luminance the output sharpen reads, as
// `output_sharpen::luminance`.
fn osharp_luminance(c: vec3<f32>) -> f32 {
    return encode(vec3<f32>(clamp(dot(LUMA, c), 0.0, 1.0))).x;
}

// What the first pass writes past the picture's edge, and the blur
// across keeps there: the luminance is never below zero, and a texel
// that is not a number is not this. As `osharp.wgsl`'s.
const OSHARP_PAST: f32 = -1.0;

fn osharp_past(v: f32) -> bool {
    return v < -0.5;
}

fn osharp_load(i: vec2<i32>, layer: i32) -> f32 {
    let limit = vec2<i32>(textureDimensions(osharp_across)) - vec2<i32>(1, 1);
    return textureLoad(osharp_across, clamp(i, vec2<i32>(0), limit), layer, 0).r;
}

// `osharp_across`'s `layer` at a position in pixels, bilinear between
// the texel centers about it, its edges clamped, read by load: as
// `tap` in `osharp.wgsl`.
fn osharp_tap(at: vec2<f32>, layer: i32) -> f32 {
    let u = at - vec2<f32>(0.5);
    let base = floor(u);
    let f = u - base;
    let i = vec2<i32>(base);
    var acc = 0.0;
    if (f.x < 1.0 && f.y < 1.0) { acc = acc + (1.0 - f.x) * (1.0 - f.y) * osharp_load(i, layer); }
    if (f.x > 0.0 && f.y < 1.0) { acc = acc + f.x * (1.0 - f.y) * osharp_load(i + vec2<i32>(1, 0), layer); }
    if (f.x < 1.0 && f.y > 0.0) { acc = acc + (1.0 - f.x) * f.y * osharp_load(i + vec2<i32>(0, 1), layer); }
    if (f.x > 0.0 && f.y > 0.0) { acc = acc + f.x * f.y * osharp_load(i + vec2<i32>(1, 1), layer); }
    return acc;
}

// Texels of picture from `c` toward `dir` before the first past the
// edge, `reach` at most: as `edge` in `osharp.wgsl`. Every layer marks
// the canvas alike, so the first is read.
fn osharp_edge(c: vec2<i32>, dir: vec2<i32>, reach: i32) -> f32 {
    if (!osharp_past(osharp_load(c + dir * reach, 0))) {
        return f32(reach);
    }
    var k = 0;
    while (k < reach && !osharp_past(osharp_load(c + dir * (k + 1), 0))) {
        k = k + 1;
    }
    return f32(k);
}

// The first pass's blur across in `layer`, blurred down about `pt` (a
// point of the margined target) by that layer's blur: the taps held to
// `lo` and `hi`, the last texels the first pass drew as picture, edge
// pixels standing in for what is past it, as `output_sharpen::blur`
// clamps.
fn osharp_down(pt: vec2<f32>, lo: f32, hi: f32, layer: i32) -> f32 {
    let n = i32(p.osharp_n[layer] + 0.5);
    let sigma = p.osharp_sigma[layer];
    let step = p.osharp_taps.x;
    var acc = 0.0;
    var sum = 0.0;
    for (var i = -n; i <= n; i = i + 1) {
        let d = f32(i) * step;
        let v = osharp_tap(vec2<f32>(pt.x, clamp(pt.y + d, lo, hi)), layer);
        // A tap that is not a number gives nothing, as
        // `output_sharpen::blur` leaves it out.
        if (abs(v) <= 1e30) {
            let w = osharp_weight(d, sigma);
            acc = acc + w * v;
            sum = sum + w;
        }
    }
    return acc / sum;
}

// The linear luminance under which a pixel is black and stays so, as
// `output_sharpen::BLACK`.
const OSHARP_BLACK: f32 = 1e-6;

// The top of a term's amount, which the picture's and the masks'
// shares summed into it are held to, and the terms' sum too, as
// `output_sharpen::AMOUNT_MAX`.
const OSHARP_AMOUNT_MAX: f32 = 2.0;

// The amount over which the channels under zero are held at zero
// whole under AgX's rail, under it by the amount's share, as
// `output_sharpen::HOLD_RAMP` (`output_sharpen::held`).
const OSHARP_HOLD_RAMP: f32 = 0.01;

// The share of a difference `d` from the blur that is sharpened under
// threshold `t`: the soft knee, as `output_sharpen::soft`.
fn osharp_soft(d: f32, t: f32) -> f32 {
    if (t > 0.0 && d != 0.0) {
        return d * d * d / (d * d + t * t);
    }
    return d;
}

// The difference under which Show mask paints weakly whatever the
// threshold, half an 8-bit level: `output_sharpen::FAINT`.
const OSHARP_FAINT: f32 = 0.5 / 255.0;

// The share of a difference `d` from the blur that the knee under
// threshold `t` passes, 0 to 1: what Show mask paints, as
// `output_sharpen::passed`.
fn osharp_passed(d: f32, t: f32) -> f32 {
    if (!(abs(d) <= 1e30)) {
        return 0.0;
    }
    let tt = max(t, 0.0);
    return d * d / (d * d + tt * tt + OSHARP_FAINT * OSHARP_FAINT);
}

// `c` with encoded luminance `l` moved by `delta`, the terms' deltas
// summed, at `amount`, their amounts summed (over none; at none the
// pixel is not sharpened and stays as it came), as
// `output_sharpen::apply`: the linear color scaled by what the move does
// to the linear luminance; black stays black, a channel under zero is
// scaled as any other for the gamut op (held at zero under AgX's rail,
// as `output_sharpen::Params::hold`, by the amount), and a brightening
// stops where the largest channel reaches white.
fn osharp_apply(c_in: vec3<f32>, l: f32, delta: f32, amount: f32) -> vec3<f32> {
    // Under AgX's rail every pixel held at zero from below, moved or
    // not: whole from the ramp's top, by the amount's share of it under
    // that.
    var c = c_in;
    if (p.curve > 1.5 && p.curve < 2.5) {
        c = max(c_in, vec3<f32>(0.0));
        if (amount < OSHARP_HOLD_RAMP) {
            let f = clamp(amount / OSHARP_HOLD_RAMP, 0.0, 1.0);
            c = select(c_in, c_in - f * c_in, c_in < vec3<f32>(0.0));
        }
    }
    if (delta == 0.0 || !(abs(delta) <= 1e30)) {
        return c;
    }
    let base = decode(vec3<f32>(l)).x;
    if (base <= OSHARP_BLACK) {
        return c;
    }
    var ratio = decode(vec3<f32>(clamp(l + delta, 0.0, 1.0))).x / base;
    let top = max(max(c.r, c.g), c.b);
    if (ratio > 1.0 && top > 0.0) {
        ratio = min(ratio, max(1.0 / top, 1.0));
    }
    return c * ratio;
}

// The sRGB transfer function.
fn encode(v: vec3<f32>) -> vec3<f32> {
    let low = v * 12.92;
    let high = 1.055 * pow(v, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, v <= vec3<f32>(0.0031308));
}

fn decode(v: vec3<f32>) -> vec3<f32> {
    let low = v / 12.92;
    let high = pow((v + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, v <= vec3<f32>(0.04045));
}

// Each channel through the locals' tables, each adding its departure
// from the line by its weight, held to 0 to 1: what the global table
// takes in.
fn locals_curved(e: vec3<f32>, count: u32, weights: array<f32, 16>) -> vec3<f32> {
    var x = e;
    // #if MASKS
    for (var k = 0u; k < count; k = k + 1u) {
        let w = weights[k] * f32(locals[k].enabled) * locals[k].tone.y;
        if (w <= 0.0) { continue; }
        let v = e * 255.0;
        let i = min(vec3<u32>(v), vec3<u32>(254u));
        let f = v - vec3<f32>(i);
        let base = k * 512u;
        let a = vec3<f32>(local_tables[base + i.x].x, local_tables[base + i.y].y, local_tables[base + i.z].z);
        let b = vec3<f32>(local_tables[base + i.x + 1u].x, local_tables[base + i.y + 1u].y, local_tables[base + i.z + 1u].z);
        x = x + w * (a + f * (b - a) - e);
    }
    // #endif
    return clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Each channel through the locals' tables (`locals_curved`), then
// through the global table, linearly between entries.
fn curve(e: vec3<f32>, count: u32, weights: array<f32, 16>) -> vec3<f32> {
    let v = locals_curved(e, count, weights) * 255.0;
    let i = min(vec3<u32>(v), vec3<u32>(254u));
    let f = v - vec3<f32>(i);
    let a = vec3<f32>(curves[i.x].x, curves[i.y].y, curves[i.z].z);
    let b = vec3<f32>(curves[i.x + 1u].x, curves[i.y + 1u].y, curves[i.z + 1u].z);
    return a + f * (b - a);
}

// The look table's own transfer function, `lut::Encoding` on the CPU:
// 0 sRGB, 1 Rec.709, 2 linear, 3 a plain gamma in `p.look.w`.
fn look_encode(v: vec3<f32>) -> vec3<f32> {
    let which = u32(p.look.z);
    if (which == 0u) {
        return encode(v);
    } else if (which == 1u) {
        let low = v * 4.5;
        let high = 1.099 * pow(v, vec3<f32>(0.45)) - 0.099;
        return select(high, low, v < vec3<f32>(0.018));
    } else if (which == 2u) {
        return v;
    }
    // Sign times the power of the magnitude, as `Encoding::Gamma` on
    // the CPU: `pow` of a negative number is NaN.
    return sign(v) * pow(abs(v), vec3<f32>(1.0 / max(p.look.w, 1e-3)));
}

fn look_decode(v: vec3<f32>) -> vec3<f32> {
    let which = u32(p.look.z);
    if (which == 0u) {
        return decode(v);
    } else if (which == 1u) {
        let low = v / 4.5;
        let high = pow((v + 0.099) / 1.099, vec3<f32>(1.0 / 0.45));
        return select(high, low, v < vec3<f32>(0.081));
    } else if (which == 2u) {
        return v;
    }
    return sign(v) * pow(abs(v), vec3<f32>(max(p.look.w, 1e-3)));
}

fn look_node(r: i32, g: i32, b: i32) -> vec3<f32> {
    return textureLoad(look_lut, vec3<i32>(r, g, b), 0).rgb;
}

// The table at a color in its own encoding, tetrahedrally, as
// `Lut3d::sample` on the CPU: the cell split into six tetrahedra that
// all share the black-to-white diagonal, so a neutral is a blend of
// two neutral corners and comes out neutral exactly.
fn look_sample(e: vec3<f32>) -> vec3<f32> {
    let last = p.look.y - 1.0;
    let span = p.look_max.xyz - p.look_min.xyz;
    let pos = clamp((e - p.look_min.xyz) / span * last, vec3<f32>(0.0), vec3<f32>(last));
    let top = i32(last) - 1;
    let i = clamp(vec3<i32>(floor(pos)), vec3<i32>(0), vec3<i32>(top));
    let f = pos - vec3<f32>(i);
    let c000 = look_node(i.x, i.y, i.z);
    var er: vec3<f32>;
    var eg: vec3<f32>;
    var eb: vec3<f32>;
    if (f.x > f.y) {
        if (f.y > f.z) {
            er = look_node(i.x + 1, i.y, i.z) - c000;
            eg = look_node(i.x + 1, i.y + 1, i.z) - look_node(i.x + 1, i.y, i.z);
            eb = look_node(i.x + 1, i.y + 1, i.z + 1) - look_node(i.x + 1, i.y + 1, i.z);
        } else if (f.x > f.z) {
            er = look_node(i.x + 1, i.y, i.z) - c000;
            eg = look_node(i.x + 1, i.y + 1, i.z + 1) - look_node(i.x + 1, i.y, i.z + 1);
            eb = look_node(i.x + 1, i.y, i.z + 1) - look_node(i.x + 1, i.y, i.z);
        } else {
            er = look_node(i.x + 1, i.y, i.z + 1) - look_node(i.x, i.y, i.z + 1);
            eg = look_node(i.x + 1, i.y + 1, i.z + 1) - look_node(i.x + 1, i.y, i.z + 1);
            eb = look_node(i.x, i.y, i.z + 1) - c000;
        }
    } else if (f.z > f.y) {
        er = look_node(i.x + 1, i.y + 1, i.z + 1) - look_node(i.x, i.y + 1, i.z + 1);
        eg = look_node(i.x, i.y + 1, i.z + 1) - look_node(i.x, i.y, i.z + 1);
        eb = look_node(i.x, i.y, i.z + 1) - c000;
    } else if (f.z > f.x) {
        er = look_node(i.x + 1, i.y + 1, i.z + 1) - look_node(i.x, i.y + 1, i.z + 1);
        eg = look_node(i.x, i.y + 1, i.z) - c000;
        eb = look_node(i.x, i.y + 1, i.z + 1) - look_node(i.x, i.y + 1, i.z);
    } else {
        er = look_node(i.x + 1, i.y + 1, i.z) - look_node(i.x, i.y + 1, i.z);
        eg = look_node(i.x, i.y + 1, i.z) - c000;
        eb = look_node(i.x + 1, i.y + 1, i.z + 1) - look_node(i.x + 1, i.y + 1, i.z);
    }
    return c000 + f.x * er + f.y * eg + f.z * eb;
}

// One working-space linear color through the look, as `lut::Look::at`
// on the CPU: into the table's primaries, clipped into them (an sRGB
// table has nothing to say about a Rec.2020 green, and the clip is
// the gamut map), encoded, looked up, decoded, back, and blended with
// what came in by the strength. Under AgX's rail alone (`look_kept`
// where the gamut op follows).
fn look_at(c: vec3<f32>) -> vec3<f32> {
    let l = vec3<f32>(dot(p.look_in0.xyz, c), dot(p.look_in1.xyz, c), dot(p.look_in2.xyz, c));
    let e = look_encode(clamp(l, vec3<f32>(0.0), vec3<f32>(1.0)));
    let o = look_decode(look_sample(e));
    let back = vec3<f32>(dot(p.look_out0.xyz, o), dot(p.look_out1.xyz, o), dot(p.look_out2.xyz, o));
    return c + p.look.x * (back - c);
}

// A display curve for a linear scene, as `tone` in `finish.rs`:
// Narkowicz's fit of the ACES output transform, per channel, untouched
// up to mid grey; over it a gain eased in by a smoothstep in stops
// until the fit reaches exactly one at the sensor's clip, where the
// baseline puts it, and clipped past that. Mid grey rises by about
// half a stop and a channel the raw clipped is white. Not the engine's
// business (§5): a consumer's choice, and this consumer's default.
//
// Where the curve is one, in scene light (`p.white.x`) and in stops
// over mid grey (`p.white.y`), and the gain the fit takes there
// (`p.white.z`): the frame's `finish::White`, the sensor's clip where
// the frame's baseline puts it.

fn tone(scene: vec3<f32>) -> vec3<f32> {
    // Held at display white, where the CPU returns one, so the fit's
    // squares cannot overflow (past about 1e19 they did, inf over inf
    // is NaN, and the clamp below made NaN black on some devices). A
    // NaN coming in is taken to display white too, as the CPU's
    // `f32::min` takes it to one; WGSL leaves `min` of a NaN to the
    // device, so it is found by its bits, which no compiler folds
    // away. That keeps the curve finite; the shape before it can
    // still overflow on its own and hand this an inf or a NaN.
    let bits = bitcast<vec3<u32>>(scene) & vec3<u32>(0x7fffffffu);
    let nan = bits > vec3<u32>(0x7f800000u);
    let x = select(min(scene, vec3<f32>(p.white.x)), vec3<f32>(p.white.x), nan);
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    let fit = (x * (a * x + b)) / (x * (c * x + d) + e);
    let u = log2(max(x, vec3<f32>(1e-9)) / MID_GREY);
    let gain = 1.0 + (p.white.z - 1.0) * smoothstep(vec3<f32>(0.0), vec3<f32>(p.white.y), u);
    return clamp(fit * gain, vec3<f32>(0.0), vec3<f32>(1.0));
}

// The camera profile's tone curve at `x`, as `ToneCurve::at`: held to
// 0..1 (a NaN is the bottom), the table read by linear interpolation.
fn profile_curve_at(x: f32) -> f32 {
    // The NaN found by its bits, as in `tone_profile`.
    let nan = (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
    let v = select(select(0.0, min(x, 1.0), x > 0.0), 0.0, nan);
    let y = v * 4096.0;
    let i = min(u32(y), 4095u);
    let f = y - f32(i);
    return profile_curve[i] * (1.0 - f) + profile_curve[i + 1u] * f;
}

// The camera profile's tone curve in the display curve's place, as
// `ProfileTone::apply` in `profile_tone.rs`: into linear ProPhoto, the
// profile's offset on, each channel clipped to 0..1, and the curve as
// `hue_preserving_tone` puts it: on the largest and the smallest channel, the
// middle placed between the two results as it sat between them, equal
// channels all on the curve; then back.
fn tone_profile(scene: vec3<f32>) -> vec3<f32> {
    let q = vec3<f32>(dot(p.pro_in0.xyz, scene), dot(p.pro_in1.xyz, scene), dot(p.pro_in2.xyz, scene)) * p.profile.x;
    // A NaN is black, as on the CPU, found by its bits as in `tone`:
    // an RX 7800 XT under Vulkan compared a NaN over zero and drew it
    // white.
    let nan = (bitcast<vec3<u32>>(q) & vec3<u32>(0x7fffffffu)) > vec3<u32>(0x7f800000u);
    let c = select(select(vec3<f32>(0.0), min(q, vec3<f32>(1.0)), q > vec3<f32>(0.0)), vec3<f32>(0.0), nan);
    let hi = max(c.x, max(c.y, c.z));
    let lo = min(c.x, min(c.y, c.z));
    let top = profile_curve_at(hi);
    let bottom = profile_curve_at(lo);
    // Where each channel sits between the two ends, 0 at the smallest
    // and 1 at the largest; all at the top when they are equal.
    let span = hi - lo;
    let at = select(vec3<f32>(1.0), clamp((c - vec3<f32>(lo)) / max(span, 1e-30), vec3<f32>(0.0), vec3<f32>(1.0)), span > 0.0);
    let t = select(select(vec3<f32>(bottom) + (top - bottom) * at, vec3<f32>(bottom), c <= vec3<f32>(lo)), vec3<f32>(top), c >= vec3<f32>(hi));
    return vec3<f32>(dot(p.pro_out0.xyz, t), dot(p.pro_out1.xyz, t), dot(p.pro_out2.xyz, t));
}

// AgX, Blender's wide-gamut formation with its Punchy look, as
// `tone_agx` in `agx.rs`: the gain, the look in the inset space's
// 25-stop log (a shadows grade per channel and as the master, then a
// power), then the formation: the lower guard rail, the inset, the log
// from ten stops under mid grey to the white relative exposure that
// puts the sensor's clip at display white, Jed Smith's sigmoid per
// channel to a
// 2.4-encoded value and the decode, forty percent of the per-channel
// hue shift kept against the HSV hue before the curve, and the outset.
// The constants are what `Agx::blender_punchy` computes; `agx.rs` says
// where each comes from. The five the white sets (the gain, the range,
// the pivot and the sigmoid's two scales) come with the frame's white,
// `p.agx` and `p.white.w` (`agx::shader_params`). Anything not finite, found by its bits as
// `tone` finds a NaN, is white, and so is a channel at or past
// `AGX_WHITE_PAST` (`agx::WHITE_PAST`, 2^64): white long before it, and
// past f32 inside the look long after.
const AGX_WHITE_PAST: f32 = 18446744073709551616.0;
const AGX_LOG_MIN: f32 = -12.4739312;
const AGX_LOOK_LOG_MIN: f32 = -12.47393;
const AGX_LOOK_LOG_RANGE: f32 = 24.9999988;
const AGX_PIVOT_Y: f32 = 0.48943709;
const AGX_SLOPE: f32 = 2.4;
const AGX_TOE_POWER: f32 = 1.5;
const AGX_SHOULDER_POWER: f32 = 1.5;
const AGX_GAMMA: f32 = 2.4;
const AGX_HUE_KEPT: f32 = 0.4;
const AGX_LOOK_POWER: f32 = 1.0912;
// Rec.2020's luminance weights the rails read, darktable's.
const AGX_LUMA: vec3<f32> = vec3<f32>(0.26581804, 0.59846986, 0.1357121);
// Blender's inset, its inverse, and its outset, rows.
const AGX_INSET_0: vec3<f32> = vec3<f32>(0.85662715, 0.09512124, 0.048251606);
const AGX_INSET_1: vec3<f32> = vec3<f32>(0.13731897, 0.76124199, 0.10143904);
const AGX_INSET_2: vec3<f32> = vec3<f32>(0.11189821, 0.07679942, 0.81130237);
const AGX_UNINSET_0: vec3<f32> = vec3<f32>(1.197441077, -0.144261513, -0.053179564);
const AGX_UNINSET_1: vec3<f32> = vec3<f32>(-0.196474626, 1.354095131, -0.157620505);
const AGX_UNINSET_2: vec3<f32> = vec3<f32>(-0.146557417, -0.108284059, 1.254841476);
const AGX_OUTSET_0: vec3<f32> = vec3<f32>(1.1271006, -0.11060664, -0.016493931);
const AGX_OUTSET_1: vec3<f32> = vec3<f32>(-0.14132975, 1.1578237, -0.016493931);
const AGX_OUTSET_2: vec3<f32> = vec3<f32>(-0.14132975, -0.11060664, 1.2519364);

fn agx_mat(r0: vec3<f32>, r1: vec3<f32>, r2: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(r0, c), dot(r1, c), dot(r2, c));
}

// The lower guard rail, as `compensate_low_side` in `agx.rs`: a color
// with a channel under zero offset until that channel is zero, then
// scaled so its luminance, corrected for the negative part by the
// opponent color, is what it was. A color with nothing under zero is
// returned as it is.
fn agx_compensate(c: vec3<f32>, weights: vec3<f32>) -> vec3<f32> {
    let lo = min(min(c.x, c.y), c.z);
    if (lo >= 0.0) {
        return c;
    }
    let hi = max(max(c.x, c.y), c.z);
    let opponent = vec3<f32>(hi) - c;
    let y_compensated = max(max(opponent.x, opponent.y), opponent.z) - dot(weights, opponent) + dot(weights, c);
    let offset = c - vec3<f32>(lo);
    let hi2 = max(max(offset.x, offset.y), offset.z);
    let opponent2 = vec3<f32>(hi2) - offset;
    let y_new = max(max(opponent2.x, opponent2.y), opponent2.z) - dot(weights, opponent2) + dot(weights, offset);
    let ratio = select(1.0, y_compensated / y_new, y_new > y_compensated && y_new > 1e-6);
    return offset * ratio;
}

// The output guard rail, as `output_rail` in `agx.rs`: the lower rail
// in the output space with that space's weights.
fn agx_output_rail(c: vec3<f32>, weights: vec3<f32>) -> vec3<f32> {
    return agx_compensate(c, weights);
}

// HSV's hue in turns, saturation and value, as `hsv` in `agx.rs`.
fn agx_hsv(c: vec3<f32>) -> vec3<f32> {
    let hi = max(max(c.x, c.y), c.z);
    let lo = min(min(c.x, c.y), c.z);
    let d = hi - lo;
    if (d <= 0.0) {
        return vec3<f32>(0.0, 0.0, hi);
    }
    var h = 4.0 + (c.x - c.y) / d;
    if (hi == c.x) {
        h = (c.y - c.z) / d;
    } else if (hi == c.y) {
        h = 2.0 + (c.z - c.x) / d;
    }
    h = h / 6.0;
    h = h - floor(h);
    let s = select(d / hi, 0.0, hi == 0.0);
    return vec3<f32>(h, s, hi);
}

fn agx_hsv_to_rgb(h: f32, s: f32, v: f32) -> vec3<f32> {
    let h6 = h * 6.0;
    let i = i32(floor(h6)) % 6;
    let f = h6 - floor(h6);
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    switch (i) {
        case 0: { return vec3<f32>(v, t, p); }
        case 1: { return vec3<f32>(q, v, p); }
        case 2: { return vec3<f32>(p, v, t); }
        case 3: { return vec3<f32>(p, q, v); }
        case 4: { return vec3<f32>(t, p, v); }
        default: { return vec3<f32>(v, p, q); }
    }
}

// `h1` moved toward `h2` by `t`, the short way round.
fn agx_lerp_hue(h1: f32, h2: f32, t: f32) -> f32 {
    var d = h2 - h1;
    if (d > 0.5) {
        d = d - 1.0;
    } else if (d < -0.5) {
        d = d + 1.0;
    }
    let h = h1 + t * d;
    return h - floor(h);
}

// OpenColorIO's shadows tone grade on one channel, forward, as
// `Shadows::at` in `agx.rs`: x0 0.1, x2 0.4, slope m0 at x0 and one
// at x2, `y1` its precomputed middle.
fn agx_shadows(t: f32, m0: f32, y1: f32) -> f32 {
    let x0 = 0.1;
    let x1 = 0.25;
    let x2 = 0.4;
    if (t < x0) {
        return x0 + (t - x0) * m0;
    }
    if (t > x2) {
        return t;
    }
    if (t < x1) {
        let tl = (t - x0) / (x1 - x0);
        return x0 * (1.0 - tl * tl) + y1 * tl * tl + m0 * (1.0 - tl) * tl * (x1 - x0);
    }
    let tr = (t - x1) / (x2 - x1);
    return y1 * (1.0 - tr) * (1.0 - tr) + x2 * (2.0 - tr) * tr + (tr - 1.0) * tr * (x2 - x1);
}

fn agx_sigmoid(x: vec3<f32>) -> vec3<f32> {
    let run = AGX_SLOPE * (x - p.agx.z);
    let tt = max(run / p.agx.w, vec3<f32>(0.0));
    let ts = max(run / p.white.w, vec3<f32>(0.0));
    // Both powers are 1.5: `t^1.5` as `t * sqrt(t)`, as the CPU has it.
    let toe = p.agx.w * (tt / pow(1.0 + tt * sqrt(tt), vec3<f32>(1.0 / AGX_TOE_POWER))) + AGX_PIVOT_Y;
    let shoulder = p.white.w * (ts / pow(1.0 + ts * sqrt(ts), vec3<f32>(1.0 / AGX_SHOULDER_POWER))) + AGX_PIVOT_Y;
    return max(select(shoulder, toe, x < vec3<f32>(p.agx.z)), vec3<f32>(0.0));
}

// The look in the inset space, as `Agx::look_inset`: in the 25-stop
// log, the shadows grade per channel (0.2) and as the master (0.35),
// then the power, the log clamped at zero before it as OCIO's CDL
// does; returns the graded color's log2 per channel.
fn agx_look_log2(scene: vec3<f32>) -> vec3<f32> {
    let c = agx_compensate(scene, AGX_LUMA);
    let inset = agx_mat(AGX_INSET_0, AGX_INSET_1, AGX_INSET_2, c);
    var x = (log2(max(inset, vec3<f32>(1e-30))) - AGX_LOOK_LOG_MIN) / AGX_LOOK_LOG_RANGE;
    x = vec3<f32>(agx_shadows(x.x, 0.2, 0.22), agx_shadows(x.y, 0.2, 0.22), agx_shadows(x.z, 0.2, 0.22));
    x = vec3<f32>(agx_shadows(x.x, 0.35, 0.225625), agx_shadows(x.y, 0.35, 0.225625), agx_shadows(x.z, 0.35, 0.225625));
    x = pow(max(x, vec3<f32>(0.0)), vec3<f32>(AGX_LOOK_POWER));
    return x * AGX_LOOK_LOG_RANGE + AGX_LOOK_LOG_MIN;
}

// The formation from the inset space, as `Agx::form_inset`: the inset
// color, linear, and its log2; display-linear Rec.2020 in the unit
// cube.
fn agx_form_inset(inset: vec3<f32>, l: vec3<f32>) -> vec3<f32> {
    let before = agx_hsv(inset);
    let x = max((l - AGX_LOG_MIN) / p.agx.y, vec3<f32>(0.0));
    let lin = pow(agx_sigmoid(x), vec3<f32>(AGX_GAMMA));
    let after = agx_hsv(lin);
    let mixed = agx_hsv_to_rgb(agx_lerp_hue(before.x, after.x, AGX_HUE_KEPT), after.y, after.z);
    return clamp(agx_mat(AGX_OUTSET_0, AGX_OUTSET_1, AGX_OUTSET_2, mixed), vec3<f32>(0.0), vec3<f32>(1.0));
}

// The formation on a Rec.2020 color, as `Agx::form`: the rail, the
// inset, then the above.
fn agx_form(scene: vec3<f32>) -> vec3<f32> {
    let c = agx_compensate(scene, AGX_LUMA);
    let inset = agx_mat(AGX_INSET_0, AGX_INSET_1, AGX_INSET_2, c);
    return agx_form_inset(inset, log2(max(inset, vec3<f32>(1e-30))));
}

// As `Agx::apply`: the gain, the look, and where the graded color
// taken out of the inset space has nothing under zero, the formation
// straight from the inset space; otherwise the long way.
fn tone_agx(scene: vec3<f32>) -> vec3<f32> {
    let bits = bitcast<vec3<u32>>(scene) & vec3<u32>(0x7fffffffu);
    if (any(bits >= vec3<u32>(0x7f800000u)) || any(scene >= vec3<f32>(AGX_WHITE_PAST))) {
        return vec3<f32>(1.0);
    }
    let l = agx_look_log2(scene * p.agx.x);
    let inset = exp2(l);
    let back = agx_mat(AGX_UNINSET_0, AGX_UNINSET_1, AGX_UNINSET_2, inset);
    if (all(back >= vec3<f32>(0.0))) {
        return agx_form_inset(inset, l);
    }
    return agx_form(back);
}

// The output's gamut op (`greycard_render::gamut`), the same arithmetic
// but for the edge's search, a secant there and halvings here:
// the rail under sRGB's top, the bound, and the roll at held Oklab hue,
// each the identity under its threshold. An output is its matrix from
// the working space, its inverse, and cone space (cubed) to it.
struct Gamut {
    to: mat3x3<f32>,
    back: mat3x3<f32>,
    lms: mat3x3<f32>,
    // On, knee, limit.
    rail: vec3<f32>,
    // On, onset, asymptote.
    bound: vec3<f32>,
    roll: vec2<f32>,
    onset: f32,
    early: f32,
    soft: f32,
};
const GAMUT_POWER: f32 = 1.2;
const GAMUT_SPRING: f32 = 0.1;
const GAMUT_BISECT: u32 = 20u;
const GAMUT_FLOOR: f32 = 0.0166;
const WORKING_LUMA: vec3<f32> = vec3<f32>(0.2627, 0.6780, 0.0593);
// Oklab with a cone response under zero held at zero (`Op::lab`).
fn gamut_lab(c: vec3<f32>) -> vec3<f32> {
    let lms = vec3<f32>(dot(p.ok_in0.xyz, c), dot(p.ok_in1.xyz, c), dot(p.ok_in2.xyz, c));
    return LMS_TO_LAB * pow(max(lms, vec3<f32>(0.0)), vec3<f32>(1.0 / 3.0));
}
fn rows3(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>) -> mat3x3<f32> {
    return transpose(mat3x3<f32>(a.xyz, b.xyz, c.xyz));
}
fn gamut_roll_at(r: f32, knee: f32, limit: f32) -> f32 {
    if (r <= knee) {
        return r;
    }
    if (knee >= 1.0 || limit <= 1.0 + 1e-6) {
        return min(r, 1.0);
    }
    if (r >= limit) {
        return 1.0;
    }
    let x = (r - knee) / (1.0 - knee);
    let xl = (limit - knee) / (1.0 - knee);
    let s = xl / pow(pow(xl, GAMUT_POWER) - 1.0, 1.0 / GAMUT_POWER);
    return min(knee + (1.0 - knee) * x / pow(1.0 + pow(x / s, GAMUT_POWER), 1.0 / GAMUT_POWER), 1.0);
}
fn gamut_bound_at(r: f32, a: f32, b: f32) -> f32 {
    if (r <= a) {
        return r;
    }
    let x = (r - a) / (b - a);
    return a + (b - a) * x / pow(1.0 + pow(x, GAMUT_POWER), 1.0 / GAMUT_POWER);
}
fn gamut_soft_max0(v: f32, w: f32) -> f32 {
    if (v <= -w) {
        return 0.0;
    }
    if (v >= w) {
        return v;
    }
    return (v + w) * (v + w) / (4.0 * w);
}
// Each output channel along a color's ray from grey, a cubic in the
// share of its chroma: its four terms (`Ray`).
struct Ray {
    p0: vec3<f32>,
    p1: vec3<f32>,
    p2: vec3<f32>,
    p3: vec3<f32>,
};
fn gamut_ray(g: Gamut, lab: vec3<f32>) -> Ray {
    let u = LAB_TO_LMS * vec3<f32>(lab.x, 0.0, 0.0);
    let v = LAB_TO_LMS * vec3<f32>(0.0, lab.y, lab.z);
    return Ray(g.lms * (u * u * u), g.lms * (3.0 * u * u * v), g.lms * (3.0 * u * v * v), g.lms * (v * v * v));
}
// The output's channels a share `t` of the way out.
fn ray_at(r: Ray, t: f32) -> vec3<f32> {
    return ((r.p3 * t + r.p2) * t + r.p1) * t + r.p0;
}
// A cubic, lowest power first, at u.
fn cubic_at(h: vec4<f32>, u: f32) -> f32 {
    return ((h.w * u + h.z) * u + h.y) * u + h.x;
}
// Where a cubic turns in (0, len), ascending: `first`, then `second`,
// the first `n` of them (`gamut::turns`, whose cuts are these between
// 0 and len). Plain fields and no index: with the cuts an array in
// this struct and the channels an array of these, read by index, an
// Apple M4 drew a variant apart from the full shader (issue 620), and
// these are what we suspect.
struct Turns {
    first: f32,
    second: f32,
    n: i32,
};
fn gamut_turns(h: vec4<f32>, len: f32) -> Turns {
    let qa = 3.0 * h.w;
    let qb = 2.0 * h.z;
    let qc = h.y;
    var r0 = -1.0;
    var r1 = -1.0;
    if (qa != 0.0) {
        let disc = qb * qb - 4.0 * qa * qc;
        if (disc > 0.0) {
            let q = -0.5 * (qb + select(-1.0, 1.0, qb >= 0.0) * sqrt(disc));
            let x0 = q / qa;
            let x1 = select(0.0, qc / q, q != 0.0);
            r0 = min(x0, x1);
            r1 = max(x0, x1);
        }
    } else if (qb != 0.0) {
        r0 = -qc / qb;
    }
    // Each written in its place rather than at an index: FXC cannot
    // index an array in a struct to write it (issue 600).
    let in0 = r0 > 0.0 && r0 < len;
    let in1 = r1 > 0.0 && r1 < len;
    let first = select(select(len, r1, in1), r0, in0);
    let second = select(len, r1, in0 && in1);
    return Turns(first, second, i32(in0) + i32(in1));
}
// The channels as cubics in the share of the way out, and where each
// turns to the span (`gamut::depth`).
struct Chans {
    h0: vec4<f32>,
    h1: vec4<f32>,
    h2: vec4<f32>,
    t0: Turns,
    t1: Turns,
    t2: Turns,
};
// One channel's least and most over [a, b], at its ends or where it
// turns, as the depth below takes it: its least negated past t0, its
// most short of it.
fn gamut_channel_depth(h: vec4<f32>, t: Turns, a: f32, b: f32, past: bool) -> f32 {
    let va = cubic_at(h, a);
    let vb = cubic_at(h, b);
    var low = min(va, vb);
    var high = max(va, vb);
    if (t.n > 0 && t.first > a && t.first < b) {
        let v = cubic_at(h, t.first);
        low = min(low, v);
        high = max(high, v);
    }
    if (t.n > 1 && t.second > a && t.second < b) {
        let v = cubic_at(h, t.second);
        low = min(low, v);
        high = max(high, v);
    }
    return select(-high, -low, past);
}
// How far the ray is out of the cube at e, counted from t0: past t0 the
// deepest any channel has been under zero since, short of it the least
// any one channel has been under zero all the way (`gamut::depth`).
fn gamut_depth(c: Chans, t0: f32, e: f32) -> f32 {
    let a = min(t0, e);
    let b = max(t0, e);
    let past = e >= t0;
    var d = -1e30;
    d = max(d, gamut_channel_depth(c.h0, c.t0, a, b, past));
    d = max(d, gamut_channel_depth(c.h1, c.t1, a, b, past));
    d = max(d, gamut_channel_depth(c.h2, c.t2, a, b, past));
    return d;
}
// A color's chroma over the edge's along its ray, the lower faces
// alone, read out to the op's onset: zero nearer the axis than that.
// The edge where the ray's depth past the faces meets a spring to the
// chord from grey through the color (`Op::reach_of`).
fn gamut_reach(g: Gamut, r: Ray, lab: vec3<f32>) -> f32 {
    if (!(lab.x > 0.0 && length(lab.yz) > 1e-7)) {
        return 0.0;
    }
    let span = 1.0 / g.onset;
    let grey = r.p0.x;
    if (!(grey > 0.0)) {
        return 0.0;
    }
    let o = ray_at(r, 1.0);
    var chord = 1e30;
    for (var k = 0; k < 3; k++) {
        if (o[k] < grey) {
            chord = min(chord, grey / (grey - o[k]));
        }
    }
    chord = min(chord, span);
    let t0 = min(chord, 1.0);
    let at = ray_at(r, t0);
    let n = max(max(at.x, max(at.y, at.z)), grey);
    // Made whole, not by channel in a loop: FXC cannot index an array in
    // a struct to write it (issue 600).
    let h0 = vec4<f32>(r.p0.x, r.p1.x, r.p2.x, r.p3.x);
    let h1 = vec4<f32>(r.p0.y, r.p1.y, r.p2.y, r.p3.y);
    let h2 = vec4<f32>(r.p0.z, r.p1.z, r.p2.z, r.p3.z);
    let c = Chans(h0, h1, h2, gamut_turns(h0, span), gamut_turns(h1, span), gamut_turns(h2, span));
    if (gamut_depth(c, t0, span) / n + GAMUT_SPRING * (span - chord) <= 0.0) {
        return 0.0;
    }
    var lo = 0.0;
    var hi = span;
    for (var i = 0u; i < GAMUT_BISECT; i++) {
        let mid = 0.5 * (lo + hi);
        if (gamut_depth(c, t0, mid) / n + GAMUT_SPRING * (mid - chord) > 0.0) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let edge = 0.5 * (lo + hi);
    if (edge >= span) {
        return 0.0;
    }
    return 1.0 / edge;
}
// The rail, its channels' rise over the luminance rolled in sRGB; the
// color, and in w whether it moved.
fn gamut_rail(g: Gamut, c: vec3<f32>) -> vec4<f32> {
    if (g.rail.x < 0.5) {
        return vec4<f32>(c, 0.0);
    }
    // The luminance held a hair under white (`Op::rail`).
    let y = clamp(dot(WORKING_LUMA, c), 0.0, 1.0 - 1e-4);
    let head = 1.0 - y;
    let to_srgb = rows3(p.g_srgb0, p.g_srgb1, p.g_srgb2);
    let r = to_srgb * c;
    var moved = false;
    var q = 1.0;
    var o = r;
    for (var k = 0; k < 3; k++) {
        let e = (r[k] - y) / head;
        if (e > g.rail.y) {
            o[k] = y + head * gamut_roll_at(e, g.rail.y, g.rail.z);
            if (r[k] > 0.0) {
                q = min(q, o[k] / r[k]);
            }
            moved = true;
        }
    }
    if (!moved) {
        return vec4<f32>(c, 0.0);
    }
    o = select(o, o * q, o < vec3<f32>(0.0));
    return vec4<f32>(rows3(p.g_unsrgb0, p.g_unsrgb1, p.g_unsrgb2) * o, 1.0);
}
// A working-space color into the output, linear, before the final
// clamp (`Op::unclamped`).
fn gamut_unclamped(g: Gamut, c0: vec3<f32>) -> vec3<f32> {
    let railed = gamut_rail(g, c0);
    var c = railed.xyz;
    let o = g.to * c;
    let lo = min(o.x, min(o.y, o.z));
    let hi = max(o.x, max(o.y, o.z));
    if (railed.w < 0.5 && lo >= g.early * hi && hi <= 1.0) {
        return o;
    }
    var lab = gamut_lab(c);
    // A color of no lightness with a hue, where one with a hair of it
    // goes (`Op::solve`): a reach without end, the bound's share none,
    // black with no bound.
    let dark = !(lab.x > 0.0) && length(lab.yz) > 1e-7;
    if (dark && g.bound.x < 0.5) {
        return vec3<f32>(0.0);
    }
    var ray = gamut_ray(g, lab);
    var rho = gamut_reach(g, ray, lab);
    if (g.bound.x > 0.5 && (dark || rho > g.bound.y)) {
        var q = 0.0;
        if (!dark) {
            q = (gamut_bound_at(rho, g.bound.y, g.bound.z) - 1.0) / (rho - 1.0);
        }
        var b = o;
        if (g.soft > 0.0) {
            let w = g.soft * max(hi, 1e-6);
            for (var k = 0; k < 3; k++) {
                b[k] = q * o[k] + (1.0 - q) * gamut_soft_max0(o[k], w);
            }
        } else {
            b = select(o, o * q, o < vec3<f32>(0.0));
        }
        c = g.back * b;
        lab = gamut_lab(c);
        ray = gamut_ray(g, lab);
        rho = gamut_reach(g, ray, lab);
    }
    if (rho > g.roll.x) {
        let pt = ray_at(ray, gamut_roll_at(rho, g.roll.x, g.roll.y) / rho);
        // What the spring leaves past a face, in to it along the line to
        // grey (`Op::unclamped`).
        let grey = ray.p0.x;
        var back = 1.0;
        for (var k = 0; k < 3; k++) {
            if (pt[k] < 0.0) {
                back = min(back, grey / (grey - pt[k]));
            }
        }
        if (back < 1.0) {
            return vec3<f32>(grey) + back * (pt - vec3<f32>(grey));
        }
        return pt;
    }
    return g.to * c;
}
// The output's op, as the CPU hands it over (`gamut::Op::shader`).
fn gamut_output() -> Gamut {
    return Gamut(
        rows3(p.m0, p.m1, p.m2),
        rows3(p.g_from0, p.g_from1, p.g_from2),
        rows3(p.g_lms0, p.g_lms1, p.g_lms2),
        p.g_rail.xyz,
        p.g_bound.xyz,
        p.g_roll.xy,
        p.g_roll.z,
        p.g_roll.w,
        p.g_rail.w,
    );
}
// Thresholds of one on the lower faces alone, into a cube whose cone
// space to it is `lms`: a look table's, or the working space's.
fn gamut_cube(to: mat3x3<f32>, lms: mat3x3<f32>) -> Gamut {
    return Gamut(to, to, lms, vec3<f32>(0.0), vec3<f32>(0.0), vec2<f32>(1.0, 1.0), 1.0, 0.0, 0.0);
}
// The working cube's lower faces at held hue, after a profile's curve
// (`gamut::into_working`).
fn gamut_into_working(c: vec3<f32>) -> vec3<f32> {
    if (all(c >= vec3<f32>(0.0))) {
        return c;
    }
    let id = mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0));
    let g = gamut_cube(id, rows3(p.ok_out0, p.ok_out1, p.ok_out2));
    return max(gamut_unclamped(g, c), vec3<f32>(0.0));
}
// The floor before the display curve per channel (`gamut::floor`):
// its mean on the channels over the largest, so a shaped scene near
// 1e19 does not overflow the cubes.
fn gamut_floor(s: vec3<f32>, white: f32) -> vec3<f32> {
    let sq = max(s, vec3<f32>(0.0));
    let top = max(sq.x, max(sq.y, sq.z));
    if (top <= 0.0) {
        return s;
    }
    let q = sq / top;
    let n = top * (dot(q * q, q) / dot(q, q));
    let kappa = GAMUT_FLOOR * smoothstep(-1.0, 2.0, log2(n / white));
    if (kappa <= 0.0) {
        return s;
    }
    let third = 1.0 / 3.0;
    let w0 = vec3<f32>(1.1 * third, third, 0.9 * third);
    let w1 = vec3<f32>(third, 0.9 * third, 1.1 * third);
    let w2 = vec3<f32>(third, third, third);
    return vec3<f32>(
        s.x + kappa * dot(w0, s - vec3<f32>(s.x)),
        s.y + kappa * dot(w1, s - vec3<f32>(s.y)),
        s.z + kappa * dot(w2, s - vec3<f32>(s.z)),
    );
}
// The look table as the finish reads it (`gamut::look_kept`): read at the
// color brought to its cube, its change added to the color as it came.
fn look_kept(c: vec3<f32>) -> vec3<f32> {
    let to = rows3(p.look_in0, p.look_in1, p.look_in2);
    let unlut = rows3(p.look_out0, p.look_out1, p.look_out2);
    let r = to * c;
    var g = r;
    if (any(r < vec3<f32>(0.0)) || any(r > vec3<f32>(1.0))) {
        let top = unlut * min(r, vec3<f32>(1.0));
        let cube = gamut_cube(to, rows3(p.g_cube0, p.g_cube1, p.g_cube2));
        g = clamp(gamut_unclamped(cube, top), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let o = look_decode(look_sample(look_encode(g)));
    let back = unlut * o;
    let base = unlut * g;
    if (p.look_min.w > 0.5) {
        // A grey table: what lies outside its cube keeps its lightness
        // and none of its color (`lut::Look::is_grey`).
        let y = dot(WORKING_LUMA, c - base);
        return c + p.look.x * (back + vec3<f32>(y) - c);
    }
    return c + p.look.x * (back - base);
}
