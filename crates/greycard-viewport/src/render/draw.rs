use super::variants::Features;
use super::*;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    view: [f32; 2],
    image: [f32; 2],
    center: [f32; 2],
    frame_origin: [f32; 2],
    frame_size: [f32; 2],
    /// The plane's size, the rows of the plane-to-source matrix, the
    /// perspective's row in its xy (`Geometry::perspective`) with, in
    /// its z, whether the frame's empty pixels are black
    /// (`View::empty_black`), in its w whether the alpha is the
    /// picture's share of the pixel (`View::weigh_share`), and whether
    /// it resamples.
    plane: [f32; 2],
    turn0: [f32; 2],
    turn1: [f32; 2],
    persp: [f32; 4],
    /// Its x; y paints the sharpen's mask, from the source's alpha;
    /// z says the source is encoded sRGB already (the camera's JPEG
    /// in the culling loupe) and goes to the monitor's table and
    /// nowhere else; w says the picture goes through no table at all
    /// (`Through::Nothing`), or stops where the curves take it in
    /// (`Through::Tap`).
    cubic: [f32; 4],
    /// x: clipping warning bitmask (`Warn::bits`, 1 = shadows, 2 = highlights, 3 = both).
    /// y: Alt+drag clipping view (`View::clipping`, 0 = off, 1 = highlights, 2 = shadows).
    clip: [f32; 4],
    zoom: f32,
    exposure: f32,
    curve: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    mixer: f32,
    /// The color curves shift something.
    shaded: f32,
    /// How many local adjustments, and which one's mask to paint (its
    /// index plus one; nothing at zero).
    locals: f32,
    show_mask: f32,
    /// Global vibrance and saturation, in the same pass as the mixer.
    color: f32,
    saturation: f32,
    vibrance: f32,
    /// Quarter turns clockwise the source texture stands behind the
    /// source the view is in (`View::source_turn`). Also keeps `m0`
    /// 16-byte aligned.
    source_turn: f32,
    m0: [f32; 4],
    m1: [f32; 4],
    m2: [f32; 4],
    w0: [f32; 4],
    w1: [f32; 4],
    w2: [f32; 4],
    ok_in: [[f32; 4]; 3],
    ok_out: [[f32; 4]; 3],
    mix_hue: [[f32; 4]; 2],
    mix_sat: [[f32; 4]; 2],
    mix_lum: [[f32; 4]; 2],
    /// Amount (stops), midpoint, feather, roundness.
    vignette: [f32; 4],
    /// Amount, the lattice's level and how far through its octave the
    /// size is (`Grain::level`), then the kind's character
    /// (`grain.rs`): radius; spread, floor, tint, norm.
    grain0: [f32; 4],
    grain1: [f32; 4],
    /// The Roughness (`Grain::rough`, `Rough::shader`): nothing to do at
    /// its default.
    grain2: [f32; 4],
    grain3: [f32; 4],
    /// The canvas outside the frame, encoded: the panel's choice, not
    /// the picture's, so it skips the display table.
    canvas: [f32; 4],
    /// The black and white: its switch in x, then the eight bands'
    /// weights. Global only, so no local carries one.
    bw: [f32; 4],
    bw_w: [[f32; 4]; 2],
    /// The global look's tint as a vector, its amount in its hue's
    /// direction, in x and y (`tint.rs`); each local adds its own.
    tint: [f32; 4],
    /// The tone equalizer's guide plane: in xy the source pixels its
    /// texture covers (its size times the source pixels to a texel),
    /// which the shader's `guide_at` reads the source pixels to a texel
    /// from, as `Guide::at` does; in z whether there is one.
    guide: [f32; 4],
    /// The frame's own range, its median and top in scene stops over
    /// mid grey (`Guide::range`), in x and y: where the highlights ramp
    /// sits (`finish::highlights_span`). A typical frame's when there
    /// is no plane, as the CPU has it. In z a merge's headroom
    /// (`finish::Kept`). In w the stops a film took of the scene, which
    /// the regions are read at (`Source::region_stops`).
    frame_range: [f32; 4],
    /// The target pixel this view's top left corner sits at, for a
    /// view drawn into part of the target (the compare view's tiles);
    /// zero for the whole of it.
    tile: [f32; 4],
    /// The look table: its strength in x, its nodes an axis in y,
    /// which transfer function its input is in in z (`lut::Encoding`,
    /// in the shader's order) and a plain gamma's exponent in w.
    look: [f32; 4],
    /// What its first and last nodes stand for, per channel.
    look_min: [f32; 4],
    look_max: [f32; 4],
    /// The working space to the table's primaries and back, rows.
    look_in: [[f32; 4]; 3],
    look_out: [[f32; 4]; 3],
    /// The range masks: in x what of the picture a live shape reads,
    /// so the shader samples it once a pixel (`finish::sample`): 0
    /// nothing, 1 its lightness, 2 its color too, which is the mean
    /// about it. In y whether to draw the shown mask's weight alone,
    /// as grey, in place of the picture, for measuring it against the
    /// CPU's; in z the sample's exposure, the global one plus a merge's
    /// headroom, without the body's baseline.
    range: [f32; 4],
    /// The masks' Detail (`greycard_render::detail`): the airlight in xyz and in
    /// w whether there are planes to read; the gains and the dehaze's
    /// strength and floor; the develop's clip level in x (none under
    /// zero), the fade's start as a share of it in y, and Structure's
    /// gain in z.
    detail: [f32; 4],
    detail_k: [f32; 4],
    detail_clip: [f32; 4],
    /// The display curve's white where the frame's baseline puts the
    /// sensor's clip (`finish::White`): in scene light, in stops over
    /// mid grey, the shoulder's gain there, and AgX's shoulder scale.
    white: [f32; 4],
    /// AgX fitted to that white (`agx::shader_params`): its gain, its
    /// range, its pivot and its toe scale.
    agx: [f32; 4],
    /// In x whether the range masks read their own picture, the one
    /// from before the Detail section, rather than the source.
    range_sample: [f32; 4],
    /// In x the taps a side the shader averages over a pixel
    /// (`minify::taps`), in y the factor the texture is reduced by,
    /// in z a picture pixel's side in frame pixels, the grid the
    /// shader snaps to, where the view draws blocks, and 0 elsewhere,
    /// the bilinear (`magnify::blocked`); in w a picture pixel's side
    /// past 1:1 whether or not blocks are drawn, the grid the grain is
    /// read on, and 0 at 1:1 and below (`magnify::magnified`).
    minify: [f32; 4],
    /// In x the midtones (`Tone::midtones`): stops of shift by the
    /// guide plane's region, as the highlights and shadows are. In y
    /// the picture's acting grain Amount, which the masks' Amounts add
    /// to (`Grain::drawn`). Over a film's print, 1 in w and in z
    /// where the white point pivots (`Source::whites_pivot`).
    tone: [f32; 4],
    /// The output sharpen: the picture's amount in x, and the draw's
    /// part in it in w (0 none, 1 the luminance, 2 the sharpened
    /// picture); the taps' spacing, the blurs' count, the luminance's
    /// margin, and the terms' count; each blur's standard deviation in
    /// target pixels and taps a side, a layer a lane; and each term's
    /// threshold and the layer it reads, -1 for none (`osharp`).
    osharp: [f32; 4],
    osharp_taps: [f32; 4],
    osharp_sigma: [f32; 4],
    osharp_n: [f32; 4],
    osharp_threshold: [f32; 4],
    osharp_reads: [f32; 4],
    /// The camera profile's tone curve, when it renders (curve 3): the
    /// gain before it in x, and the working space to linear ProPhoto
    /// and back, rows (`profile_tone::ProfileTone`).
    profile: [f32; 4],
    pro_in: [[f32; 4]; 3],
    pro_out: [[f32; 4]; 3],
    /// In x 1 where the vignette acts on the picture as shown, after
    /// the look table, rather than in the exposure
    /// (`vignette::Place`); its center in y and z, as fractions of the
    /// frame.
    vignette_place: [f32; 4],
    /// The output's gamut op as `greycard_render::gamut::Op::shader`
    /// hands it over, with cone space to the look table's primaries for
    /// its cube.
    g_rail: [f32; 4],
    g_bound: [f32; 4],
    g_roll: [f32; 4],
    g_srgb: [[f32; 4]; 3],
    g_unsrgb: [[f32; 4]; 3],
    g_from: [[f32; 4]; 3],
    g_lms: [[f32; 4]; 3],
    g_cube: [[f32; 4]; 3],
    /// The texels the wide mean is read from its texture at
    /// ([`wide_mean::held_box`]).
    wide_box: [f32; 4],
    /// The picture pixels the grain past 1:1 was drawn ahead for
    /// ([`grain_field::area`]), or [`grain_field::NOWHERE`].
    grain_box: [f32; 4],
    /// What is read past the picture's edge ([`edges::Drawn`]).
    edge_size: [f32; 4],
    edge_reach: [f32; 4],
    edge_within: [f32; 4],
}

impl Params {
    /// The parts of the shader a draw of these may run: each part's
    /// bit set wherever the shader's own test of these values could
    /// enter it (`variants`), so a part left out is one it skips.
    fn features(&self) -> Features {
        let masks = self.locals != 0.0 || self.range[0] > 0.5;
        let agx = self.curve > 1.5 && self.curve <= 2.5;
        // The pass acts for the mixer and the color only where a band or
        // an amount is off zero, as the shader's `mixer_acts` and
        // `color_acts` read them: a switch alone runs nothing.
        let bands = [self.mix_hue, self.mix_sat, self.mix_lum];
        let mixer = self.mixer > 0.5 && bands.iter().flatten().flatten().any(|v| *v != 0.0);
        let color = self.color > 0.5 && (self.saturation != 0.0 || self.vibrance != 0.0);
        Features::NONE
            .with(Features::MASKS, masks)
            .with(
                Features::OKLAB,
                masks
                    || mixer
                    || color
                    || self.bw[0] > 0.5
                    || self.tint[0] != 0.0
                    || self.tint[1] != 0.0,
            )
            .with(Features::BW, self.bw[0] > 0.5)
            .with(Features::SHADE, masks || self.shaded > 0.5)
            .with(Features::LOOK, self.look[0] > 0.0)
            .with(Features::AGX, agx)
            .with(Features::PROFILE, self.curve > 2.5)
            .with(Features::GAMUT, !(self.curve > 1.5 && self.curve < 2.5))
            .with(Features::OSHARP, self.osharp[3] > 0.5)
            .with(Features::GRAIN, self.grain0[0] > 0.0)
            .with(Features::EDGE, self.edge_size[3] > 0.5)
    }
}

/// What of the picture and its overlays (the clipping paint, the
/// mask's and the sharpen's red, the proof's gamut grey) a draw writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layer {
    Both,
    /// The picture with no overlay: what focus peaking measures and
    /// paints on.
    Bare,
    /// The overlays alone, every other pixel of the target left as it
    /// is: drawn over the peaking's paint.
    Overlays,
}

/// Where a draw goes in its target and what of it: into `rect` (x, y,
/// width, height) with the rest left as it is, or the whole target.
#[derive(Debug, Clone, Copy)]
struct Part {
    rect: Option<(u32, u32, u32, u32)>,
    layer: Layer,
}

impl Part {
    const WHOLE: Part = Part {
        rect: None,
        layer: Layer::Both,
    };
}

/// Which table a draw ends in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Through {
    /// The developed picture, to the monitor through the display
    /// table: the viewport and the navigator.
    Monitor,
    /// The developed picture's encoded values in the export space,
    /// what the file will hold, through no table: what the scopes bin
    /// and the readout under the pointer reads.
    Nothing,
    /// An encoded sRGB picture through its own table.
    Encoded,
    /// The developed picture stopped where the curves take it in: the
    /// encoded working-space values `tap` names, through no table.
    Tap(Tap),
}

/// The part of `rect` (x, y, width, height) inside a target of `size`;
/// none where that is empty.
pub(super) fn cut_to(rect: (u32, u32, u32, u32), size: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let (x, y, w, h) = rect;
    let (w, h) = (
        w.min(size.0.saturating_sub(x)),
        h.min(size.1.saturating_sub(y)),
    );
    (w > 0 && h > 0).then_some((x, y, w, h))
}

impl Renderer {
    /// The parameters the wide mean's pass reads (`fs_wide`): the
    /// preview's `white`, the Oklab matrices, and the factor `k` the
    /// source went up reduced by, as a draw of it sets them.
    pub(super) fn wide_params(&self, white: &[[f32; 3]; 3], k: u32) -> impl bytemuck::Pod {
        let mut params = <Params as bytemuck::Zeroable>::zeroed();
        let row = |r: [f32; 3]| [r[0], r[1], r[2], 0.0];
        params.w0 = row(white[0]);
        params.w1 = row(white[1]);
        params.w2 = row(white[2]);
        params.ok_in = self.oklab.to_lms.map(row);
        params.minify[1] = k as f32;
        params
    }

    /// The pipeline a draw of `params` goes through: the shader's
    /// variant for what it runs where that is built, else the full one;
    /// and whether it is the variant.
    fn pipeline_for(&self, params: &Params) -> (gpu::RenderPipeline, bool) {
        let mut variants = self.variants.lock().unwrap_or_else(|e| e.into_inner());
        variants.pipeline(&self.device, params.features(), &self.pipeline)
    }

    /// Whether each draw through a variant is checked against the full
    /// shader's ([`VariantBuild::Checked`]).
    #[cfg(test)]
    fn checking(&self) -> bool {
        self.variants.lock().unwrap().build == VariantBuild::Checked
    }

    /// A copy of `texture` as it stands at this point of `encoder`: the
    /// target a checked draw goes into twice.
    #[cfg(test)]
    fn copy_of(&self, encoder: &mut gpu::CommandEncoder, texture: &gpu::Texture) -> gpu::Texture {
        let copy = self.device.create_texture(&gpu::TextureDescriptor {
            label: Some("variant check"),
            size: texture.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: texture.format(),
            usage: gpu::TextureUsages::RENDER_ATTACHMENT
                | gpu::TextureUsages::COPY_DST
                | gpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        encoder.copy_texture_to_texture(
            texture.as_image_copy(),
            copy.as_image_copy(),
            texture.size(),
        );
        copy
    }

    pub(super) fn make_target(&self, label: &str, width: u32, height: u32) -> gpu::Texture {
        self.device.create_texture(&gpu::TextureDescriptor {
            label: Some(label),
            size: gpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: gpu::TextureUsages::RENDER_ATTACHMENT
                | gpu::TextureUsages::TEXTURE_BINDING
                | gpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// Draw the view into `target` through the viewport shader: to
    /// the monitor with `table`, or as the export space's encoded
    /// values without it.
    pub(super) fn draw(
        &self,
        encoder: &mut gpu::CommandEncoder,
        target: &gpu::Texture,
        v: &View,
        table: bool,
    ) {
        self.draw_layer(encoder, target, v, table, Layer::Both);
    }

    /// Draw the view into `target` stopped where `tap` says the curves
    /// take it in; an encoded source as [`Self::draw`] draws it.
    pub(super) fn draw_tap(
        &self,
        encoder: &mut gpu::CommandEncoder,
        target: &gpu::Texture,
        v: &View,
        tap: Tap,
    ) {
        let through = if self.encoded {
            Through::Encoded
        } else {
            Through::Tap(tap)
        };
        self.draw_source(encoder, target, v, self.shown(), through, Part::WHOLE);
    }

    /// [`Self::draw`], of `layer` alone.
    pub(super) fn draw_layer(
        &self,
        encoder: &mut gpu::CommandEncoder,
        target: &gpu::Texture,
        v: &View,
        table: bool,
        layer: Layer,
    ) {
        let through = match (self.encoded, table) {
            (true, _) => Through::Encoded,
            (false, true) => Through::Monitor,
            (false, false) => Through::Nothing,
        };
        self.draw_source(
            encoder,
            target,
            v,
            self.shown(),
            through,
            Part { rect: None, layer },
        );
    }

    /// The source with the size the view takes it at: its own full
    /// size, whatever the texture holds.
    fn shown(&self) -> Option<(&gpu::Texture, (u32, u32))> {
        self.source.as_ref().map(|s| (s, self.full))
    }

    /// The whole factor `texture` holds a picture of `full` reduced
    /// by: 1 where it holds it whole, else the one [`Self::upload`]
    /// and [`Self::encoded_texture`] reduce by on this device.
    pub(super) fn factor_of(&self, texture: &gpu::Texture, full: (u32, u32)) -> u32 {
        self.factor_between((texture.width(), texture.height()), full)
    }

    /// The whole factor a texture of `size` holds a picture of `full`
    /// reduced by ([`Self::factor_of`]).
    pub(super) fn factor_between(&self, size: (u32, u32), full: (u32, u32)) -> u32 {
        if size == full {
            return 1;
        }
        // Found from the two sizes, so a stand-in reduced further for a
        // lend ([`Self::lend`]) is read as it was made.
        let mut k = full.0.div_ceil(size.0.max(1)).max(1);
        while k <= full.0.max(full.1) {
            if reduce::reduced_size(full.0, full.1, k) == size {
                return k;
            }
            k += 1;
        }
        reduce::factor(full.0, full.1, self.most_side)
    }

    /// Draw the view of `source` into `target`, or into the part of it
    /// `part` says. An encoded source is sRGB bytes already and skips
    /// the look. The source comes with its full size, which the view's
    /// geometry is in; the shader reads the texture, reduced or not,
    /// where those pixels land in it.
    fn draw_source(
        &self,
        encoder: &mut gpu::CommandEncoder,
        target: &gpu::Texture,
        v: &View,
        source: Option<(&gpu::Texture, (u32, u32))>,
        through: Through,
        part: Part,
    ) {
        let Part { rect, layer } = part;
        let encoded = through == Through::Encoded;
        // The wide mean, where it was drawn for this source, of this
        // full size, and white.
        let (wide_texture, wide_held) = self.wide_mean.for_draw(
            source.filter(|_| !encoded),
            self.source.as_ref().filter(|_| !self.encoded),
            &v.white,
        );
        // The source the view is in: its full size, stood on end by
        // an odd turn the texture has not caught up with.
        let k = source.map_or(1, |(s, full)| self.factor_of(s, full));
        let image = source
            .map(|(_, (w, h))| {
                let (w, h) = (w as f32, h as f32);
                if v.source_turn % 2 == 1 {
                    [h, w]
                } else {
                    [w, h]
                }
            })
            .unwrap_or([1.0, 1.0]);
        // What is past its edge, of this renderer's own picture alone.
        let own = source.map(|(s, _)| s) == self.source.as_ref() && !encoded && !self.encoded;
        let past = self.edges.for_draw(v, own);
        let (ox, oy, tw, th) = rect.unwrap_or((0, 0, target.width(), target.height()));
        let m = self.output;
        let rail = greycard_render::agx::rail_weights_for(&m);
        let w = v.white;
        // The profile's curve renders a scene in the display curve's
        // place, and its white is the one the Whites aim at.
        let placed = v
            .profile_tone
            .as_ref()
            .filter(|_| v.source.is_scene())
            .map(|p| p.placed(v.source, &v.light));
        let profile = placed.as_ref();
        let display = greycard_render::finish::White::of(v.source, &v.light).under(profile);
        let (pro_in, pro_out) = greycard_render::profile_tone::ProfileTone::matrices();
        let agx = greycard_render::agx::shader_params(display.agx);
        // The output's gamut op at the source's thresholds, as the export
        // takes it (`finish_pixel_output`), and the look table's cube.
        let wide = |m: [[f32; 3]; 3]| m.map(|r| [r[0], r[1], r[2], 0.0]);
        let op = greycard_render::gamut::Op::for_output(
            &m,
            greycard_render::finish::gamut_params(v.source),
        );
        let (g_lanes, g_mats) = op.map_or(([[0.0; 4]; 3], [[[0.0; 3]; 3]; 4]), |op| op.shader());
        let to_lut = self.look.to_lut.map(|r| [r[0], r[1], r[2]]);
        let g_cube =
            greycard_render::gamut::Op::for_output(&to_lut, greycard_render::gamut::Params::CUBE)
                .map_or([[0.0; 3]; 3], |op| op.cone_to_output());
        // The grain's field and the picture's share of it, as the
        // export draws them; the shader takes a zero amount as none.
        let locals_shown = &v.locals[..v.locals.len().min(MAX_LOCALS)];
        let (grain, grain_amount, grain_base) =
            match greycard_render::finish::grain_drawn(&v.picture_grain(), locals_shown) {
                Some((g, base)) => (g, g.amount, base),
                None => (v.grain, 0.0, 0.0),
            };
        let params = Params {
            view: [tw as f32, th as f32],
            image,
            center: {
                let c = magnify::aligned_center(v, (ox, oy, tw, th));
                [c.0, c.1]
            },
            frame_origin: [v.frame_origin.0, v.frame_origin.1],
            frame_size: [v.frame_size.0, v.frame_size.1],
            plane: [v.plane.0, v.plane.1],
            turn0: v.matrix[0],
            turn1: v.matrix[1],
            persp: [
                v.persp[0],
                v.persp[1],
                if v.empty_black && !past.shown() {
                    1.0
                } else {
                    0.0
                },
                if v.weigh_share { 1.0 } else { 0.0 },
            ],
            cubic: [
                if v.cubic { 1.0 } else { 0.0 },
                if v.show_sharpen { 1.0 } else { 0.0 },
                if encoded { 1.0 } else { 0.0 },
                match through {
                    Through::Nothing => 1.0,
                    Through::Tap(Tap::BeforeCurves) => 2.0,
                    Through::Tap(Tap::BeforeGlobalCurves) => 3.0,
                    Through::Tap(Tap::AfterCurves) => 4.0,
                    Through::Monitor | Through::Encoded => 0.0,
                },
            ],
            clip: [
                v.warn.bits() as f32,
                match v.clipping {
                    None => 0.0,
                    Some(ClipEnd::Highlights) => 1.0,
                    Some(ClipEnd::Shadows) => 2.0,
                },
                0.0,
                0.0,
            ],
            zoom: v.zoom,
            exposure: v.source.baseline(&v.light) + v.light.exposure,
            // The shape, then 0 the display curve per channel, 1 a
            // clip, for a picture that has had its curve, 2 AgX.
            // 3 the camera profile's own curve, for a scene.
            curve: match (v.source, v.display_curve) {
                (Source::Scene(_), _) if profile.is_some() => 3.0,
                (Source::Scene(_), greycard_edit::DisplayCurve::Channels) => 0.0,
                (Source::Display | Source::Film(_), _) => 1.0,
                (Source::Scene(_), greycard_edit::DisplayCurve::Agx) => 2.0,
            },
            contrast: v.light.tone.contrast,
            highlights: v.light.tone.highlights,
            shadows: v.light.tone.shadows,
            whites: v.light.tone.whites,
            blacks: v.light.tone.blacks,
            mixer: if v.mixer.enabled { 1.0 } else { 0.0 },
            shaded: if v.curves.shaded { 1.0 } else { 0.0 },
            locals: v.locals.len().min(MAX_LOCALS) as f32,
            show_mask: v.show_mask.map(|i| i as f32 + 1.0).unwrap_or(0.0),
            color: if v.color.enabled { 1.0 } else { 0.0 },
            saturation: v.color.saturation,
            vibrance: v.color.vibrance,
            source_turn: f32::from(v.source_turn % 4),
            // The fourth lane carries the AgX output rail's luminance
            // weights for this output space (`agx::rail_weights_for`).
            m0: [m[0][0], m[0][1], m[0][2], rail[0]],
            m1: [m[1][0], m[1][1], m[1][2], rail[1]],
            m2: [m[2][0], m[2][1], m[2][2], rail[2]],
            w0: [w[0][0], w[0][1], w[0][2], 0.0],
            w1: [w[1][0], w[1][1], w[1][2], 0.0],
            w2: [w[2][0], w[2][1], w[2][2], 0.0],
            ok_in: self.oklab.to_lms.map(|r| [r[0], r[1], r[2], 0.0]),
            ok_out: self.oklab.from_lms.map(|r| [r[0], r[1], r[2], 0.0]),
            mix_hue: halves(&v.mixer.hue),
            mix_sat: halves(&v.mixer.saturation),
            mix_lum: halves(&v.mixer.luminance),
            // The amounts through the off-tests, as the export reads
            // them: the shader takes a zero amount as nothing to do.
            vignette: [
                if v.vignette.is_off() {
                    0.0
                } else {
                    v.vignette.amount
                },
                v.vignette.midpoint,
                v.vignette.feather,
                v.vignette.roundness,
            ],
            // The one field the export draws, the picture's or the
            // masks' alone (`finish::grain_drawn`), which the masks'
            // Amounts make stronger or weaker by the pixel.
            grain0: {
                let c = grain.kind.character();
                let (level, f) = grain.level();
                [grain_amount, level as f32, f, c.radius]
            },
            grain1: {
                let c = grain.kind.character();
                [c.spread, c.floor, c.tint, c.norm]
            },
            grain2: grain.rough().shader()[0],
            grain3: grain.rough().shader()[1],
            canvas: [v.canvas[0], v.canvas[1], v.canvas[2], 1.0],
            bw: [
                if v.bw.enabled { 1.0 } else { 0.0 },
                v.bw.strength,
                0.0,
                0.0,
            ],
            bw_w: halves(&v.bw.weights),
            tint: {
                let t = v.tint.vector();
                [t[0], t[1], 0.0, 0.0]
            },
            guide: self.guide_cover,
            frame_range: [
                self.frame_range[0],
                self.frame_range[1],
                v.source.headroom(),
                v.source.region_stops(),
            ],
            tile: [
                ox as f32,
                oy as f32,
                if layer == Layer::Bare { 1.0 } else { 0.0 },
                if layer == Layer::Overlays { 1.0 } else { 0.0 },
            ],
            look: self.look.params,
            look_min: self.look.min,
            look_max: self.look.max,
            look_in: self.look.to_lut,
            look_out: self.look.from_lut,
            range: [
                range_reads(&v.locals),
                if v.mask_alone { 1.0 } else { 0.0 },
                v.light.exposure + v.source.headroom(),
                v.weigh_by.map(|k| k as f32 + 1.0).unwrap_or(0.0),
            ],
            detail: self.detail_meta,
            detail_k: [
                greycard_core::develop::local_contrast::TEXTURE_GAIN,
                greycard_core::develop::local_contrast::CLARITY_GAIN,
                greycard_core::develop::dehaze::FULL_STRENGTH,
                greycard_core::develop::dehaze::MIN_TRANSMISSION,
            ],
            detail_clip: [
                self.detail_clip[0],
                self.detail_clip[1],
                greycard_core::develop::local_contrast::STRUCTURE_GAIN,
                self.detail_clip[3],
            ],
            white: [display.white, display.stops, display.gain, agx[4]],
            agx: [agx[0], agx[1], agx[2], agx[3]],
            range_sample: [if self.has_sample() { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
            minify: [
                minify::taps_at_most(v.zoom, self.most_taps) as f32,
                k as f32,
                if magnify::blocked(v.zoom, v.pixel, v.blocks) {
                    v.pixel
                } else {
                    0.0
                },
                if magnify::magnified(v.zoom, v.pixel) {
                    v.pixel
                } else {
                    0.0
                },
            ],
            // The whites' pivot, on a film's print where the print has it.
            tone: {
                let exposure = v.source.baseline(&v.light) + v.light.exposure;
                let span = greycard_render::finish::highlights_span(
                    [self.frame_range[0], self.frame_range[1]],
                    exposure + v.source.region_stops(),
                    v.light.tone.contrast,
                );
                let pivot = v.source.whites_pivot(span, v.light.tone.contrast);
                [
                    v.light.tone.midtones,
                    grain_base,
                    pivot,
                    f32::from(v.source.is_film()),
                ]
            },
            osharp: [0.0; 4],
            osharp_taps: [0.0; 4],
            osharp_sigma: [0.0; 4],
            osharp_n: [0.0; 4],
            osharp_threshold: [0.0; 4],
            osharp_reads: [-1.0; 4],
            profile: [profile.map_or(1.0, |p| p.gain()), 0.0, 0.0, 0.0],
            pro_in: pro_in.map(|r| [r[0], r[1], r[2], 0.0]),
            pro_out: pro_out.map(|r| [r[0], r[1], r[2], 0.0]),
            vignette_place: [
                if v.vignette.on_display() { 1.0 } else { 0.0 },
                v.vignette.center[0],
                v.vignette.center[1],
                0.0,
            ],
            g_rail: g_lanes[0],
            g_bound: g_lanes[1],
            g_roll: g_lanes[2],
            g_srgb: wide(g_mats[0]),
            g_unsrgb: wide(g_mats[1]),
            g_from: wide(g_mats[2]),
            g_lms: wide(g_mats[3]),
            g_cube: wide(g_cube),
            wide_box: if wide_held {
                wide_mean::held_box(
                    v,
                    image,
                    k,
                    source.map_or((1, 1), |(s, _)| (s.width(), s.height())),
                )
            } else {
                wide_mean::NOWHERE
            },
            grain_box: grain_field::NOWHERE,
            edge_size: past.size,
            edge_reach: past.reach,
            edge_within: past.within,
        };
        // The output sharpen on the developed picture drawn whole: not
        // on the camera's JPEG, nor a compare view's tile.
        let source = source.map(|(s, _)| s);
        let taps = source
            .filter(|_| !encoded && rect.is_none())
            .and_then(|_| osharp::Taps::of(v));
        // Off, its targets are let go of; not by a tapped analysis,
        // whose view has it off only because it stops before it.
        if osharp::Taps::of(v).is_none() && !matches!(through, Through::Tap(_)) {
            self.osharp.release();
        }
        // The overlays alone keep what they paint and discard every
        // other pixel, but the warnings they paint read the picture's
        // levels: with the output sharpen on, they are read on the
        // sharpened picture, as the picture beside them is. The output
        // sharpen's own mask is worked out in its last draw.
        let taps = taps.filter(|_| {
            layer != Layer::Overlays
                || v.warn != Warn::default()
                || v.clipping.is_some()
                || self.gamut_marks
                || v.show_output_sharpen
        });
        // Past 1:1 the grain drawn ahead once a picture pixel of what
        // the draw shows, the output sharpen's margin among it, for
        // the draw to load ([`grain_field`]).
        let ahead = source.is_some() && !encoded && params.grain0[0] > 0.0;
        let area = (ahead && params.minify[3] > 0.0)
            .then(|| {
                grain_field::area(
                    (tw as f32, th as f32),
                    taps.as_ref().map_or(0, |t| t.margin) as f32,
                    (params.center[0], params.center[1]),
                    params.zoom,
                    params.minify[3],
                    (params.frame_size[0], params.frame_size[1]),
                )
            })
            .flatten();
        let (grain_texture, grain_box) = match area {
            Some(area) => {
                let ahead = Params {
                    grain_box: area.map(|v| v as f32),
                    ..params
                };
                self.grain_field
                    .draw(&self.device, &self.queue, encoder, &ahead, area)
            }
            None => (self.grain_field.none.clone(), grain_field::NOWHERE),
        };
        let params = Params {
            grain_box,
            ..params
        };
        // The tables as the shader has them: the tone table, then the
        // color shifts padded to vec4s.
        let mut tables = [[0.0f32; 4]; 2 * LUT_SIZE];
        tables[..LUT_SIZE].copy_from_slice(&v.curves.tone);
        for (t, c) in tables[LUT_SIZE..].iter_mut().zip(&v.curves.color) {
            *t = [c[0], c[1], 0.0, 0.0];
        }
        let curves_buffer = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("viewport curves"),
            size: std::mem::size_of_val(&tables) as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&curves_buffer, 0, bytemuck::cast_slice(&tables));
        let LocalsGpu {
            params: local_params,
            tables: local_tables,
            shapes,
            ..
        } = locals_gpu(&v.locals, self.most_side, taps.as_ref().map(|t| &t.plan));
        let storage = |label: &str, bytes: &[u8]| {
            let buffer = self.device.create_buffer(&gpu::BufferDescriptor {
                label: Some(label),
                size: bytes.len() as u64,
                usage: gpu::BufferUsages::STORAGE | gpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buffer, 0, bytes);
            buffer
        };
        let locals_buffer = storage("viewport locals", bytemuck::cast_slice(&local_params));
        let local_tables_buffer =
            storage("viewport local tables", bytemuck::cast_slice(&local_tables));
        let shapes_buffer = storage("viewport shapes", bytemuck::cast_slice(&shapes));
        // The profile's curve, or one value where there is none, since
        // a binding is never empty.
        let profile_buffer = storage(
            "viewport profile curve",
            bytemuck::cast_slice(profile.map_or(&[0.0f32][..], |p| p.table())),
        );
        // One draw of the shader with `params` through `pipeline` into
        // `into`, the output sharpen's blur across read from `across`.
        let shade = |encoder: &mut gpu::CommandEncoder,
                     params: &Params,
                     pipeline: &gpu::RenderPipeline,
                     into: &gpu::Texture,
                     load: gpu::LoadOp<gpu::Color>,
                     across: &gpu::Texture| {
            // Each draw has its own uniform buffer, since two draws
            // share a submission.
            let params_buffer = self.device.create_buffer(&gpu::BufferDescriptor {
                label: Some("viewport params"),
                size: std::mem::size_of::<Params>() as u64,
                usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue
                .write_buffer(&params_buffer, 0, bytemuck::bytes_of(params));
            let view = into.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                label: Some("viewport"),
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: gpu::Operations {
                        load,
                        store: gpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            if rect.is_some() {
                pass.set_viewport(ox as f32, oy as f32, tw as f32, th as f32, 0.0, 1.0);
                pass.set_scissor_rect(ox, oy, tw, th);
            }
            let Some(source) = source else {
                return;
            };
            let source_view = source.create_view(&Default::default());
            let lut = if encoded {
                &self.lut_encoded
            } else {
                &self.lut
            };
            let lut_view = lut.create_view(&Default::default());
            let brushes_view = self.brushes.view();
            let wide_view = self.wide.view();
            let guide_view = self.guide.create_view(&Default::default());
            let detail_view = self.detail.create_view(&Default::default());
            let sharpen_view = self.sharpen.create_view(&Default::default());
            let sample_view = self.sample.create_view(&Default::default());
            let look_view = self.look.texture.create_view(&Default::default());
            let across_view = osharp::OutputSharpen::layers_view(across);
            let wide_mean_view = wide_texture.create_view(&Default::default());
            let grain_view = grain_texture.create_view(&Default::default());
            let edge_view = past.strips.create_view(&Default::default());
            let texture = |binding: u32, view| gpu::BindGroupEntry {
                binding,
                resource: gpu::BindingResource::TextureView(view),
            };
            let bind_group = self.device.create_bind_group(&gpu::BindGroupDescriptor {
                label: Some("viewport"),
                layout: &self.layout,
                entries: &[
                    gpu::BindGroupEntry {
                        binding: 0,
                        resource: params_buffer.as_entire_binding(),
                    },
                    texture(1, &source_view),
                    gpu::BindGroupEntry {
                        binding: 2,
                        resource: gpu::BindingResource::Sampler(&self.sampler),
                    },
                    texture(3, &lut_view),
                    gpu::BindGroupEntry {
                        binding: 4,
                        resource: gpu::BindingResource::Sampler(&self.lut_sampler),
                    },
                    gpu::BindGroupEntry {
                        binding: 5,
                        resource: curves_buffer.as_entire_binding(),
                    },
                    gpu::BindGroupEntry {
                        binding: 6,
                        resource: locals_buffer.as_entire_binding(),
                    },
                    gpu::BindGroupEntry {
                        binding: 7,
                        resource: local_tables_buffer.as_entire_binding(),
                    },
                    gpu::BindGroupEntry {
                        binding: 8,
                        resource: shapes_buffer.as_entire_binding(),
                    },
                    texture(9, &brushes_view),
                    texture(10, &guide_view),
                    texture(11, &look_view),
                    texture(12, &detail_view),
                    texture(13, &wide_view),
                    texture(14, &sharpen_view),
                    texture(15, &sample_view),
                    texture(16, &across_view),
                    gpu::BindGroupEntry {
                        binding: 17,
                        resource: profile_buffer.as_entire_binding(),
                    },
                    texture(18, &wide_mean_view),
                    texture(19, &grain_view),
                    texture(20, &edge_view),
                ],
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        };
        // A tile is drawn over what the target holds, and so are the
        // overlays alone; the whole target starts from a clear.
        let load = if rect.is_some() || layer == Layer::Overlays {
            gpu::LoadOp::Load
        } else {
            gpu::LoadOp::Clear(gpu::Color {
                r: 0.004,
                g: 0.004,
                b: 0.004,
                a: 1.0,
            })
        };
        // A draw into the display texture, through the variant for what
        // it runs where that is built; under `Checked` the same draw
        // through the full shader too, into a copy of the target as it
        // stood, both kept to compare (`check_variants`).
        let shade_viewport = |encoder: &mut gpu::CommandEncoder,
                              params: &Params,
                              into: &gpu::Texture,
                              load: gpu::LoadOp<gpu::Color>,
                              across: &gpu::Texture| {
            let (pipeline, variant) = self.pipeline_for(params);
            #[cfg(test)]
            if variant
                && self.checking()
                && into.format() == TARGET_FORMAT
                && into.usage().contains(gpu::TextureUsages::COPY_SRC)
            {
                let full = self.copy_of(encoder, into);
                shade(encoder, params, &self.pipeline, &full, load, across);
                shade(encoder, params, &pipeline, into, load, across);
                let drawn = self.copy_of(encoder, into);
                self.checks.lock().unwrap().push((drawn, full));
                return;
            }
            #[cfg(not(test))]
            let _ = variant;
            shade(encoder, params, &pipeline, into, load, across);
        };
        match taps {
            None => shade_viewport(encoder, &params, target, load, &self.osharp.none),
            // The luminance, its blur across, then the picture with
            // the blur down read from that.
            Some(t) => {
                // The luminance with a margin of the blur's reach past
                // each side of the target: drawn as the target's own
                // pixels are, moved in by the margin.
                let m = t.margin;
                let (lum, across) =
                    self.osharp
                        .targets(&self.device, tw + 2 * m, th + 2 * m, t.blurs.len() as u32);
                let ((sigma, n), (threshold, reads)) = (t.blur_lanes(), t.term_lanes());
                let first = Params {
                    osharp: [t.amount, 0.0, 0.0, 1.0],
                    osharp_taps: [t.step, t.blurs.len() as f32, m as f32, t.terms.len() as f32],
                    osharp_sigma: sigma,
                    osharp_n: n,
                    osharp_threshold: threshold,
                    osharp_reads: reads,
                    tile: [m as f32, m as f32, params.tile[2], params.tile[3]],
                    ..params
                };
                // Cleared to the mark past the picture's edge, as the
                // shader writes on the canvas (`OSHARP_PAST`).
                shade(
                    encoder,
                    &first,
                    &self.osharp.lum_pipeline,
                    &lum,
                    gpu::LoadOp::Clear(gpu::Color {
                        r: -1.0,
                        ..gpu::Color::BLACK
                    }),
                    &self.osharp.none,
                );
                self.osharp
                    .across(&self.device, &self.queue, encoder, (&lum, &across), &t);
                let last = Params {
                    osharp: [
                        t.amount,
                        if v.show_output_sharpen { 1.0 } else { 0.0 },
                        0.0,
                        2.0,
                    ],
                    tile: params.tile,
                    ..first
                };
                shade_viewport(encoder, &last, target, load, &across);
            }
        }
    }

    /// The developed picture on show, as uploaded or set: none while
    /// an encoded one (the camera's JPEG) stands in, or while it is
    /// lent and a stand-in is drawn ([`Self::lend`]). Handed back to
    /// [`Renderer::set_source`] later, it shows again without another
    /// upload.
    pub fn developed(&self) -> Option<&gpu::Texture> {
        self.source
            .as_ref()
            .filter(|_| !self.encoded && self.lent.is_none())
    }

    /// Show a developed picture that is on the GPU already: an
    /// engine op's texture, the sharpen's mask in its alpha, at the
    /// texture's own size.
    pub fn set_source(&mut self, texture: gpu::Texture) {
        let full = (texture.width(), texture.height());
        self.set_source_sized(texture, full);
    }

    /// The developed picture's own size as its texture stands, which
    /// the view's geometry is in: the texture's, or more for a picture
    /// that went up reduced. Handed back with the texture to
    /// [`Self::set_source_sized`], the two show as they did.
    pub fn developed_size(&self) -> Option<(u32, u32)> {
        self.developed().map(|_| self.full)
    }

    /// [`Self::set_source`] of a texture that stands for a picture of
    /// `full`: one [`Self::developed`] gave back, reduced from it.
    pub fn set_source_sized(&mut self, texture: gpu::Texture, full: (u32, u32)) {
        self.full = full;
        if (texture.width(), texture.height()) == full {
            self.reduced_said = None;
        }
        // Landing while lent: into memory in the lent one's place, drawn
        // through its stand-in.
        if self.lent.is_some() {
            if self.lend_texture(&texture) {
                return;
            }
            self.take_back_replaced();
        }
        self.source = Some(texture);
        self.encoded = false;
        self.wide_mean.forget();
        // A new picture, perhaps of another shape: the readout under
        // the pointer reads nothing until its own analysis is back,
        // and no analysis taken of the last one is shown.
        self.scopes.pixels = None;
        self.scopes.new_source();
        self.changed();
    }

    /// A picture of encoded sRGB bytes, RGBA, on the GPU: the camera's
    /// JPEG for the culling loupe. Shown through the monitor's table
    /// and nothing else of the shader. One past the device's textures
    /// goes up reduced to fit ([`reduce`]); its [`Tile`] names the
    /// size it was before, and the view stays in that.
    pub fn encoded_texture(&self, width: u32, height: u32, rgba: &[u8]) -> gpu::Texture {
        let k = reduce::factor(width, height, self.most_side);
        if k > 1 {
            let (rw, rh) = reduce::reduced_size(width, height, k);
            tracing::info!(
                "viewport: a {width}x{height} preview is past the device's {} a side; shown {k} times smaller, {rw}x{rh}",
                self.most_side
            );
            let reduced = reduce::bytes::<4>(rgba, width as usize, height as usize, k as usize);
            return self.encoded_texture(rw, rh, &reduced);
        }
        let texture = self.device.create_texture(&gpu::TextureDescriptor {
            label: Some("camera preview"),
            size: gpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: gpu::TextureFormat::Rgba8Unorm,
            usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            gpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: gpu::Origin3d::ZERO,
                aspect: gpu::TextureAspect::All,
            },
            rgba,
            gpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            gpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        texture
    }

    /// Draw `tiles` of encoded pictures, each its own view into its
    /// own rectangle of a `width` by `height` target: the culling
    /// loupe, and its compare view. The scopes read nothing of it.
    /// With `peaking`, the tiles' sharpest parts are painted in it,
    /// each tile measured on its own.
    pub fn render_encoded(
        &mut self,
        width: u32,
        height: u32,
        canvas: [f32; 3],
        tiles: &[Tile],
        peaking: Option<[f32; 3]>,
    ) -> gpu::Texture {
        let (width, height) = self.held(width, height);
        let target = match &self.target {
            Some(t) if t.width() == width && t.height() == height => t.clone(),
            _ => {
                let t = self.make_target("viewport target", width, height);
                self.target = Some(t.clone());
                t
            }
        };
        let mut encoder = self
            .device
            .create_command_encoder(&gpu::CommandEncoderDescriptor {
                label: Some("viewport"),
            });
        // The clear with nothing drawn, so a tile still waiting for
        // its picture shows the canvas.
        let blank = View {
            canvas,
            ..View::blank()
        };
        self.draw_source(
            &mut encoder,
            &target,
            &blank,
            None,
            Through::Encoded,
            Part::WHOLE,
        );
        // A tile laid out for a view past the target (`held`) is cut to
        // it, and one wholly past it not drawn: wgpu refuses a viewport
        // outside its target.
        let tiles: Vec<_> = tiles
            .iter()
            .filter_map(|t| cut_to(t.rect, (width, height)).map(|rect| (t, rect)))
            .collect();
        for &(tile, rect) in &tiles {
            self.draw_source(
                &mut encoder,
                &target,
                &tile.view,
                Some((tile.texture, tile.full)),
                Through::Encoded,
                Part {
                    rect: Some(rect),
                    layer: Layer::Both,
                },
            );
        }
        if let Some(color) = peaking {
            // Each tile's floor by the display pixels a texel covers: a
            // texture made smaller to fit the device spreads each of its
            // texels over its factor times the zoom.
            let planes: Vec<_> = tiles
                .iter()
                .filter_map(|&(t, rect)| {
                    let zoom = t.view.zoom * self.factor_of(t.texture, t.full) as f32;
                    let blocks = magnify::blocked(t.view.zoom, t.view.pixel, t.view.blocks);
                    shown_rect(&t.view, rect).map(|r| (r, zoom, blocks))
                })
                .take(MOST_RECTS)
                .collect();
            self.peak(&mut encoder, &target, &planes, color);
        }
        self.queue.submit(Some(encoder.finish()));
        target
    }

    /// The peaking passes over what `target` holds, made the first
    /// time they are wanted.
    fn peak(
        &mut self,
        encoder: &mut gpu::CommandEncoder,
        target: &gpu::Texture,
        planes: &[(crate::peaking::Rect, f32, bool)],
        color: [f32; 3],
    ) {
        let device = self.device.clone();
        let peaking = self
            .peaking
            .get_or_insert_with(|| peaking::Peaking::new(&device));
        peaking.encode(&device, &self.queue, encoder, target, planes, color);
    }

    /// Put a developed image on the GPU: as it is, or, past the
    /// device's textures, reduced by the smallest whole factor that
    /// fits ([`reduce`]). The view stays in the picture's own pixels;
    /// 1:1 then shows the reduced picture magnified. False where the
    /// card had no room for it even at [`FLOOR_SIDE`]: nothing is up
    /// then, and the caller hands it no guide or planes.
    pub fn upload(&mut self, image: &Halves) -> bool {
        self.put_up(image, None)
    }

    /// [`Self::upload`] of a developed picture the caller shares: one
    /// landing while lent is kept by its handle rather than copied.
    pub fn upload_shared(&mut self, image: &Arc<Halves>) -> bool {
        self.put_up(image, Some(image))
    }

    /// Put `image` up, reduced past the device's side as [`Self::upload`]
    /// says, and further where the card has no room for it
    /// ([`Self::step_up`]). Past the floor nothing is up: the picture
    /// before is taken down too, since the window's geometry is the new
    /// picture's from here.
    fn put_up(&mut self, image: &Halves, shared: Option<&Arc<Halves>>) -> bool {
        self.changed();
        let full = (image.width, image.height);
        let fits = reduce::factor(full.0, full.1, self.most_side);
        if self.lent.is_some() {
            let more = self.start_more(full, fits);
            let k = fits * more;
            let reduced = (k > 1).then(|| {
                reduce::halves::<4>(&image.pixels, full.0 as usize, full.1 as usize, k as usize)
            });
            self.put_up_at(image, shared, full, (fits, more), reduced);
            return true;
        }
        match self.step_up(full, fits, (&image.pixels, full, 1), false) {
            Some((texture, more)) => {
                self.put_up_at(image, shared, full, (fits, more), None);
                self.show_developed(Some(texture), full);
                true
            }
            None => {
                self.put_up_at(image, shared, full, (fits, 1), None);
                self.show_developed(None, full);
                false
            }
        }
    }

    /// How many times further than `fits` a picture of `full` starts
    /// reduced: while the card's shortage holds
    /// ([`greycard_gpu::Shortage`]) for one as large, no larger than the
    /// last one that fit, whatever its own size, short of the floor;
    /// else not.
    pub(super) fn start_more(&self, full: (u32, u32), fits: u32) -> u32 {
        let pixels = u64::from(full.0) * u64::from(full.1);
        let mut more = 1;
        if self.shortage.left(pixels).is_some() {
            while texels_at(full, fits * more) > self.short_fit
                && above_floor(full, fits * more * 2)
            {
                more *= 2;
            }
        }
        more
    }

    /// The developed picture of `full` on the card, reduced by `fits`
    /// and further, by twice the factor at a time, where the card has no
    /// room for it (issue 195), down to [`FLOOR_SIDE`] on the long side:
    /// the texture and how many times further than `fits` it went up,
    /// or none past the floor. `base` is the picture's texels at `size`,
    /// reduced from `full` by `by`, 1 or a factor it went up by before (a
    /// lend's), which every factor tried is a multiple of; `banded` sends
    /// it up a band of rows at a time. The shortage is
    /// noted and said in the log.
    pub(super) fn step_up(
        &mut self,
        full: (u32, u32),
        fits: u32,
        (base, size, by): (&[half::f16], (u32, u32), u32),
        banded: bool,
    ) -> Option<(gpu::Texture, u32)> {
        let pixels = u64::from(full.0) * u64::from(full.1);
        // A base already reduced past `fits` goes up no larger.
        let mut more = self.start_more(full, fits).max(by / fits.max(1));
        let mut short = None;
        loop {
            let k = fits * more;
            let (w, h) = reduce::reduced_size(full.0, full.1, k);
            let extra = (k / by.max(1)) as usize;
            let reduced = (extra > 1)
                .then(|| reduce::halves::<4>(base, size.0 as usize, size.1 as usize, extra));
            let halves = reduced.as_deref().unwrap_or(base);
            match self.developed_texture("developed", (w, h), halves, banded) {
                Ok(texture) => {
                    if let Some(error) = short {
                        let wait = self.shortage.note(pixels);
                        self.short_fit = texels_at(full, k);
                        tracing::warn!(
                            "viewport: no room on the card for the {}x{} picture ({error}); shown \
                             {k} times smaller, {w}x{h}, and a picture as large so for {} s",
                            full.0,
                            full.1,
                            wait.as_secs()
                        );
                    }
                    return Some((texture, more));
                }
                Err(error) if above_floor(full, k * 2) => {
                    more *= 2;
                    short = Some(error);
                }
                Err(error) => {
                    let wait = self.shortage.note(pixels);
                    self.short_fit = texels_at(full, k).saturating_sub(1);
                    tracing::warn!(
                        "viewport: no room on the card for the {}x{} picture even {k} times \
                         smaller, {w}x{h} ({error}); nothing shown, and a picture as large \
                         tried again in {} s",
                        full.0,
                        full.1,
                        wait.as_secs()
                    );
                    return None;
                }
            }
        }
    }

    /// The factor bookkeeping of a picture going up at `fits` times
    /// `more`, and, while lent, its landing in memory (`reduced` its
    /// texels where reduced).
    fn put_up_at(
        &mut self,
        image: &Halves,
        shared: Option<&Arc<Halves>>,
        full: (u32, u32),
        (fits, more): (u32, u32),
        reduced: Option<Vec<half::f16>>,
    ) {
        let k = fits * more;
        self.set_stepped(full, k, more);
        if more == 1 && fits > 1 {
            if self.reduced_said != Some((full, k)) {
                let (w, h) = reduce::reduced_size(full.0, full.1, k);
                tracing::info!(
                    "viewport: the {}x{} picture is past the device's {} a side; shown {k} times smaller, {w}x{h}, its geometry in its own pixels",
                    full.0,
                    full.1,
                    self.most_side
                );
                self.reduced_said = Some((full, k));
            }
        } else if more == 1 {
            self.reduced_said = None;
        }
        // Landing while lent: into memory in the lent one's place, as it
        // would have gone up, and drawn through its stand-in.
        if self.lent.is_some() {
            self.full = full;
            let texels = match (reduced, shared) {
                (Some(r), _) => lend::Texels::Made(r),
                (None, Some(s)) => lend::Texels::Shared(s.clone()),
                (None, None) => lend::Texels::Made(image.pixels.clone()),
            };
            self.lend_landed(texels, reduce::reduced_size(full.0, full.1, k));
        }
    }

    /// The texture of a developed picture (or its stand-in, `label`
    /// says), `w` by `h`, holding `halves`. Made under scopes for
    /// validation and out of memory, and written only once made, the
    /// write under one for out of memory: a card with no room for it
    /// says so here rather than through the device's uncaptured
    /// handler, which ends the process, and a texture that was not made
    /// is never written to. `banded` sends it up a band of rows at a
    /// time, each band's staging done with before the next.
    pub(super) fn developed_texture(
        &self,
        label: &str,
        (w, h): (u32, u32),
        halves: &[half::f16],
        banded: bool,
    ) -> std::result::Result<gpu::Texture, String> {
        // A test's card refuses a texture this large: asked past the
        // device's side, so wgpu itself raises the error in the scope.
        #[cfg(any(test, feature = "testing"))]
        let (w, h) = if self.refuse_upload_from > 0
            && u64::from(w) * u64::from(h) >= self.refuse_upload_from
        {
            (self.device.limits().max_texture_dimension_2d + 1, h)
        } else {
            (w, h)
        };
        let validation = self.device.push_error_scope(gpu::ErrorFilter::Validation);
        let memory = self.device.push_error_scope(gpu::ErrorFilter::OutOfMemory);
        let texture = self.device.create_texture(&gpu::TextureDescriptor {
            label: Some(label),
            size: gpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: gpu::TextureFormat::Rgba16Float,
            usage: gpu::TextureUsages::TEXTURE_BINDING
                | gpu::TextureUsages::COPY_DST
                | gpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Scopes pop in the reverse of their pushes.
        let made = [
            pollster::block_on(memory.pop()),
            pollster::block_on(validation.pop()),
        ];
        if let Some(error) = made.into_iter().flatten().next() {
            return Err(error.to_string());
        }
        let bytes: &[u8] = bytemuck::cast_slice(halves);
        let row = w * 8;
        let band = if banded {
            (lend::BAND_BYTES / row).max(1)
        } else {
            h.max(1)
        };
        for y in (0..h).step_by(band as usize) {
            let rows = band.min(h - y);
            let at = (y * row) as usize;
            let memory = self.device.push_error_scope(gpu::ErrorFilter::OutOfMemory);
            self.queue.write_texture(
                gpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: gpu::Origin3d { x: 0, y, z: 0 },
                    aspect: gpu::TextureAspect::All,
                },
                &bytes[at..at + (rows * row) as usize],
                gpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(rows),
                },
                gpu::Extent3d {
                    width: w,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            if let Some(error) = pollster::block_on(memory.pop()) {
                return Err(error.to_string());
            }
            if banded {
                self.queue.submit([]);
                // One band's staging alive at a time.
                if let Err(e) = crate::lost::poll(&self.device, gpu::PollType::wait_indefinitely())
                {
                    tracing::warn!("viewport: sending a picture up: {e}");
                    break;
                }
            }
        }
        Ok(texture)
    }

    /// Whether the picture of `full` goes up reduced `k` times, `more`
    /// of them for want of the card's room: the planes beside it go up
    /// reduced alike, from those the window hands again.
    pub(super) fn set_stepped(&mut self, full: (u32, u32), k: u32, more: u32) {
        let stepped = (more > 1).then_some((full, k));
        if stepped != self.stepped {
            self.stepped = stepped;
            self.detail = Self::detail_texture(&self.device, 1, 1);
            self.sharpen = Self::sharpen_texture(&self.device, 1, 1);
            self.detail_of = None;
            if self.sample_of.is_some() {
                self.drop_sample();
            }
        }
    }

    /// `texture` up as the source, a picture of `full`; none takes the
    /// source down, and the planes and the range masks' picture beside
    /// it with it.
    pub(super) fn show_developed(&mut self, texture: Option<gpu::Texture>, full: (u32, u32)) {
        if texture.is_none() {
            self.detail = Self::detail_texture(&self.device, 1, 1);
            self.sharpen = Self::sharpen_texture(&self.device, 1, 1);
            self.detail_of = None;
            self.detail_meta = [1.0, 1.0, 1.0, 0.0];
            self.detail_clip = [-1.0, 0.0, 0.0, 0.0];
            self.sample_held = None;
            if self.sample_of.is_some() {
                self.drop_sample();
            }
        }
        self.source = texture;
        self.full = full;
        self.encoded = false;
        self.wide_mean.forget();
        // A new picture, perhaps of another shape: the readout under
        // the pointer reads nothing until its own analysis is back,
        // and no analysis taken of the last one is shown.
        self.scopes.pixels = None;
        self.scopes.new_source();
        self.changed();
    }

    /// Make the card refuse an upload of `texels` or more, its texture
    /// asked past the device's side (none: as the card does): for the
    /// tests of a card with no room for the picture.
    #[cfg(any(test, feature = "testing"))]
    pub fn refuse_uploads_from(&mut self, texels: Option<u64>) {
        self.refuse_upload_from = texels.unwrap_or(0);
    }

    /// The whole factor the source went up reduced by: 1 for one that
    /// fit the device as it is.
    pub fn reduced_by(&self) -> u32 {
        match &self.source {
            Some(s) if !self.encoded => self.factor_of(s, self.full),
            _ => 1,
        }
    }

    /// A view's size held to the device's largest texture: a window
    /// past it (a runaway size on Windows, issue 839) would have us ask
    /// for a target the device refuses, which ends the process. The
    /// view is then drawn short and stretched over its place.
    fn held(&self, width: u32, height: u32) -> (u32, u32) {
        (width.min(self.most_target), height.min(self.most_target))
    }

    /// Draw the view: `width` by `height` display pixels, `zoom` display
    /// pixels per image pixel, the image pixel `center` in the middle.
    pub fn render(&mut self, width: u32, height: u32, v: &View) -> (gpu::Texture, bool) {
        let (width, height) = self.held(width, height);
        self.sync_edges(v);
        self.sync_sample(v);
        self.sync_wide(v);
        let v = &*v.as_drawn();
        let same = !self.redraw
            && self
                .drawn
                .as_ref()
                .is_some_and(|(w, h, d)| *w == width && *h == height && d == v);
        if same && let Some(t) = &self.target {
            return (t.clone(), false);
        }
        if std::env::var_os("GREYCARD_UI_TIMING").is_some() {
            let why = if self.redraw {
                "flag".to_string()
            } else if let Some((w, h, d)) = &self.drawn {
                if *w != width || *h != height {
                    "size".to_string()
                } else {
                    let mut f = Vec::new();
                    macro_rules! diff { ($($n:ident),*) => { $( if d.$n != v.$n { f.push(stringify!($n)); } )* } }
                    diff!(
                        zoom,
                        pixel,
                        blocks,
                        center,
                        on_grid,
                        light,
                        mixer,
                        color,
                        bw,
                        tint,
                        matrix,
                        persp,
                        plane,
                        cubic,
                        frame_origin,
                        frame_size,
                        curves,
                        white,
                        locals,
                        show_mask,
                        show_sharpen,
                        show_output_sharpen,
                        mask_alone,
                        weigh_by,
                        vignette,
                        grain,
                        output_sharpen,
                        warn,
                        clipping,
                        peaking,
                        canvas,
                        source,
                        display_curve,
                        source_turn
                    );
                    format!("{f:?}")
                }
            } else {
                "first".to_string()
            };
            tracing::info!("viewport drawn: {why}");
        }
        self.redraw = false;
        self.drawn = Some((width, height, v.clone()));
        // The grain drawn ahead let go of where this view reads none.
        let shown = &v.locals[..v.locals.len().min(MAX_LOCALS)];
        let grain = greycard_render::finish::grain_drawn(&v.picture_grain(), shown)
            .map_or(0.0, |(g, _)| g.amount);
        if !grain_field::wanted(v, grain) {
            self.grain_field.release();
        }
        // For their rasters alone: no sharpen's terms.
        let locals = locals_gpu(&v.locals, self.most_side, None);
        self.brushes
            .sync(&self.device, &self.queue, &locals.rasters);
        self.wide.sync(&self.device, &self.queue, &locals.wide);
        let target = match &self.target {
            Some(t) if t.width() == width && t.height() == height => t.clone(),
            _ => {
                let t = self.make_target("viewport target", width, height);
                self.target = Some(t.clone());
                t
            }
        };
        let mut encoder = self
            .device
            .create_command_encoder(&gpu::CommandEncoderDescriptor {
                label: Some("viewport"),
            });
        if let Some(color) = v.peaking {
            // The picture bare, the peaks painted on it, and the
            // overlays over the paint, so neither the clipping paint
            // nor a mask's red is taken for detail, and both still
            // show.
            self.draw_layer(&mut encoder, &target, v, true, Layer::Bare);
            // The floor by the display pixels a texel covers: a source
            // gone up reduced spreads each texel over its factor times
            // the zoom.
            let k = self.shown().map_or(1, |(s, full)| self.factor_of(s, full));
            let blocks = magnify::blocked(v.zoom, v.pixel, v.blocks);
            let planes: Vec<_> = shown_rect(v, (0, 0, width, height))
                .map(|r| (r, v.zoom * k as f32, blocks))
                .into_iter()
                .collect();
            self.peak(&mut encoder, &target, &planes, color);
            // A frame let past the picture's edge is drawn bare with
            // the picture run on over its empty part, which this draw
            // then writes black.
            let overlays = v.warn != Warn::default()
                || v.clipping.is_some()
                || v.show_mask.is_some()
                || v.show_sharpen
                || v.show_output_sharpen
                || self.gamut_marks
                || v.empty_black;
            if overlays {
                self.draw_layer(&mut encoder, &target, v, true, Layer::Overlays);
            }
        } else {
            self.draw(&mut encoder, &target, v, true);
        }
        self.queue.submit(Some(encoder.finish()));
        (target, true)
    }

    /// Call `done` once the card has run everything submitted to the
    /// queue so far, the last frame drawn among it, and whatever the
    /// worker submitted to the same queue ahead of it: for how long a
    /// frame waited to be on screen. Called from whichever thread polls
    /// the device next.
    pub fn when_done(&self, done: impl FnOnce() + Send + 'static) {
        self.queue.on_submitted_work_done(done);
    }

    /// Have the device say what it has finished ([`Self::when_done`]),
    /// without waiting.
    pub fn poll_done(&self) {
        let _ = crate::lost::poll(&self.device, gpu::PollType::Poll);
    }

    /// The target as an 8-bit sRGB image, for a screenshot.
    pub fn read_back(&self, texture: &gpu::Texture) -> Result<image::RgbaImage> {
        #[cfg(test)]
        self.check_variants();
        self.read_texture(texture)
    }

    /// [`Self::read_back`], the variants' checks aside.
    pub(super) fn read_texture(&self, texture: &gpu::Texture) -> Result<image::RgbaImage> {
        let (w, h) = (texture.width(), texture.height());
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&gpu::BufferDescriptor {
            label: Some("read back"),
            size: (row * h) as u64,
            usage: gpu::BufferUsages::COPY_DST | gpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&gpu::CommandEncoderDescriptor {
                label: Some("read back"),
            });
        encoder.copy_texture_to_buffer(
            gpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: gpu::Origin3d::ZERO,
                aspect: gpu::TextureAspect::All,
            },
            gpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: gpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            gpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(gpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        crate::lost::poll(&self.device, gpu::PollType::wait_indefinitely())
            .map_err(anyhow::Error::msg)
            .context("waiting for the read back")?;
        rx.recv()
            .context("map callback")?
            .context("mapping the read back buffer")?;
        let data = slice
            .get_mapped_range()
            .context("reading the read back buffer")?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            out.extend_from_slice(&data[(y * row) as usize..(y * row + w * 4) as usize]);
        }
        drop(data);
        buffer.unmap();
        image::RgbaImage::from_raw(w, h, out).context("read back size")
    }
}

/// The texels of a picture of `full` reduced `k` times each way.
fn texels_at(full: (u32, u32), k: u32) -> u64 {
    let (w, h) = reduce::reduced_size(full.0, full.1, k);
    u64::from(w) * u64::from(h)
}

/// Whether a picture of `full` reduced `k` times each way is at
/// [`FLOOR_SIDE`] on its long side or past it.
fn above_floor(full: (u32, u32), k: u32) -> bool {
    let (w, h) = reduce::reduced_size(full.0, full.1, k);
    w.max(h) >= FLOOR_SIDE
}

#[cfg(test)]
mod tests {
    use super::Params;
    use std::collections::HashMap;
    use std::mem::offset_of;

    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        let module = naga::front::wgsl::parse_str(include_str!("../viewport.wgsl"))
            .expect("viewport.wgsl parses");
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("viewport.wgsl has Params");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Params is not a struct");
        };
        assert_eq!(*span as usize, std::mem::size_of::<Params>());

        let mut expected: HashMap<String, usize> = HashMap::new();
        for (name, offset) in [
            ("view", offset_of!(Params, view)),
            ("image", offset_of!(Params, image)),
            ("center", offset_of!(Params, center)),
            ("frame_origin", offset_of!(Params, frame_origin)),
            ("frame_size", offset_of!(Params, frame_size)),
            ("plane", offset_of!(Params, plane)),
            ("turn0", offset_of!(Params, turn0)),
            ("turn1", offset_of!(Params, turn1)),
            ("persp", offset_of!(Params, persp)),
            ("cubic", offset_of!(Params, cubic)),
            ("clip", offset_of!(Params, clip)),
            ("zoom", offset_of!(Params, zoom)),
            ("exposure", offset_of!(Params, exposure)),
            ("curve", offset_of!(Params, curve)),
            ("contrast", offset_of!(Params, contrast)),
            ("highlights", offset_of!(Params, highlights)),
            ("shadows", offset_of!(Params, shadows)),
            ("whites", offset_of!(Params, whites)),
            ("blacks", offset_of!(Params, blacks)),
            ("mixer", offset_of!(Params, mixer)),
            ("shaded", offset_of!(Params, shaded)),
            ("locals", offset_of!(Params, locals)),
            ("show_mask", offset_of!(Params, show_mask)),
            ("color", offset_of!(Params, color)),
            ("saturation", offset_of!(Params, saturation)),
            ("vibrance", offset_of!(Params, vibrance)),
            ("source_turn", offset_of!(Params, source_turn)),
            ("m0", offset_of!(Params, m0)),
            ("m1", offset_of!(Params, m1)),
            ("m2", offset_of!(Params, m2)),
            ("w0", offset_of!(Params, w0)),
            ("w1", offset_of!(Params, w1)),
            ("w2", offset_of!(Params, w2)),
            ("vignette", offset_of!(Params, vignette)),
            ("grain0", offset_of!(Params, grain0)),
            ("grain1", offset_of!(Params, grain1)),
            ("grain2", offset_of!(Params, grain2)),
            ("grain3", offset_of!(Params, grain3)),
            ("canvas", offset_of!(Params, canvas)),
            ("bw", offset_of!(Params, bw)),
            ("tint", offset_of!(Params, tint)),
            ("guide", offset_of!(Params, guide)),
            ("frame_range", offset_of!(Params, frame_range)),
            ("tile", offset_of!(Params, tile)),
            ("look", offset_of!(Params, look)),
            ("look_min", offset_of!(Params, look_min)),
            ("look_max", offset_of!(Params, look_max)),
            ("range", offset_of!(Params, range)),
            ("detail", offset_of!(Params, detail)),
            ("detail_k", offset_of!(Params, detail_k)),
            ("detail_clip", offset_of!(Params, detail_clip)),
            ("white", offset_of!(Params, white)),
            ("agx", offset_of!(Params, agx)),
            ("range_sample", offset_of!(Params, range_sample)),
            ("minify", offset_of!(Params, minify)),
            ("tone", offset_of!(Params, tone)),
            ("osharp", offset_of!(Params, osharp)),
            ("osharp_taps", offset_of!(Params, osharp_taps)),
            ("osharp_sigma", offset_of!(Params, osharp_sigma)),
            ("osharp_n", offset_of!(Params, osharp_n)),
            ("osharp_threshold", offset_of!(Params, osharp_threshold)),
            ("osharp_reads", offset_of!(Params, osharp_reads)),
            ("profile", offset_of!(Params, profile)),
            ("vignette_place", offset_of!(Params, vignette_place)),
            ("g_rail", offset_of!(Params, g_rail)),
            ("g_bound", offset_of!(Params, g_bound)),
            ("g_roll", offset_of!(Params, g_roll)),
            ("wide_box", offset_of!(Params, wide_box)),
            ("grain_box", offset_of!(Params, grain_box)),
            ("edge_size", offset_of!(Params, edge_size)),
            ("edge_reach", offset_of!(Params, edge_reach)),
            ("edge_within", offset_of!(Params, edge_within)),
        ] {
            assert!(expected.insert(name.into(), offset).is_none(), "{name}");
        }
        for (name, offset, count) in [
            ("ok_in", offset_of!(Params, ok_in), 3),
            ("ok_out", offset_of!(Params, ok_out), 3),
            ("mix_hue", offset_of!(Params, mix_hue), 2),
            ("mix_sat", offset_of!(Params, mix_sat), 2),
            ("mix_lum", offset_of!(Params, mix_lum), 2),
            ("bw_w", offset_of!(Params, bw_w), 2),
            ("look_in", offset_of!(Params, look_in), 3),
            ("look_out", offset_of!(Params, look_out), 3),
            ("pro_in", offset_of!(Params, pro_in), 3),
            ("pro_out", offset_of!(Params, pro_out), 3),
            ("g_srgb", offset_of!(Params, g_srgb), 3),
            ("g_unsrgb", offset_of!(Params, g_unsrgb), 3),
            ("g_from", offset_of!(Params, g_from), 3),
            ("g_lms", offset_of!(Params, g_lms), 3),
            ("g_cube", offset_of!(Params, g_cube), 3),
        ] {
            for k in 0..count {
                let member_name = format!("{name}{k}");
                assert!(
                    expected
                        .insert(member_name.clone(), offset + 16 * k)
                        .is_none(),
                    "{member_name}"
                );
            }
        }

        for member in members {
            let name = member.name.as_deref().expect("named Params member");
            let offset = expected
                .remove(name)
                .unwrap_or_else(|| panic!("unexpected shader member Params.{name}"));
            assert_eq!(member.offset as usize, offset, "Params.{name}");
        }
        assert!(
            expected.is_empty(),
            "Rust Params fields missing from shader: {:?}",
            expected.keys().collect::<Vec<_>>()
        );
    }
}
