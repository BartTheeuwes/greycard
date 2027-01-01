//! The Film section's grain: spektrafilm's particle model, as
//! `greycard-film` draws it on the film's density.

use crate::grain_quality::measure::{Case, FRAME, GREYS, Model, Window, luma};
use greycard_film::color::RgbSpace;
use greycard_film::exposure::{self, GreyMatch};
use greycard_film::frame::pixel_um;
use greycard_film::spatial::{Plane, Rect};
use greycard_film::{Film, Image, Pack, Params, Path, Profile, SpatialParams};
use rayon::prelude::*;

/// The film stage's settings, as `greycard-engine`'s `film` module has
/// them (this crate cannot depend on it): the format the passes'
/// microns are laid on, the grain's seed, and the path the print and
/// the scan take.
const FORMAT_MM: f64 = 35.0;
const SEED: u64 = 0x6772_6579_6361_7264;
const PATH: Path = Path::Folded;

/// Mid grey, linear: the scene the grey match lands.
const MID_GREY: f64 = 0.18;

/// The scene's stops about mid grey the tones are looked for in: the
/// range `greycard-film`'s `tests/grain_tone.rs` walks a curve over.
const STOPS: (f64, f64) = (-12.0, 8.0);

/// How finely [`FilmGrain::bias`] walks the scene: an eighth of a stop.
const BIAS_STEP: f64 = 0.125;

/// The grain's bias at one exposure ([`FilmGrain::bias`]).
#[derive(Debug, Clone, Copy)]
pub struct Bias {
    /// The scene's stops about mid grey, neutral.
    pub stops: f64,
    /// The luma of its print without the grain, encoded.
    pub tone: f64,
    /// The print of the grained density's mean less the print of the
    /// density without the grain, each channel, encoded.
    pub shift: [f64; 3],
    /// Its standard error from patch to patch.
    pub se: [f64; 3],
}

/// A film, printed on a paper or scanned, through the Film section with
/// its Grain on, as the develop renders it (`greycard-engine`'s
/// `film_for`): upstream's spatial passes for the stock, at the pitch of
/// a frame the window's size on a 35 mm film, the print exposure at
/// greycard's grey match, on the folded path. Out in sRGB, encoded,
/// where the develop hands linear Rec. 2020 to the finish to encode:
/// the same for a grey.
///
/// The grain is what the Grain adds, at its Amount: each patch
/// rendered with it and without, and the difference laid on the tone.
/// Every other pass is in both, so the viewing glare's random veil,
/// which is not the grain's, cancels; the scanner's unsharp mask, which
/// sharpens the grain, stays. The halation and the couplers' diffusion
/// leave a flat field as it is (the first is renormalized, the second
/// spreads a flat inhibition), so they are left out of both, and their
/// reach (the couplers' a fifth of the frame) with them.
///
/// The film draws its grain on its density, so a tone's patch is the
/// scene that prints to it: the neutral grey whose print has the tone's
/// luma, then the scene color whose print is the tone, within
/// [`STOPS`]. Past what the print reaches (its paper's black and white,
/// near 0.05 and 0.85 on a paper) it is the scene that comes nearest,
/// and the grain is the print's there, laid on the tone asked for
/// ([`FilmGrain::reached`] says where).
///
/// A window of a smaller frame (the harness's Scale) is printed at
/// that frame's coarser pitch, as the window's quick round and the
/// binned pictures print; an export prints the frame's own size and
/// makes it smaller after. Upstream gives the grain's last blur and the
/// scanner's unsharp mask in pixels, which act at the print's own
/// resolution.
///
/// Each patch is a frame of its own, a margin of every pass's reach
/// around it so no edge reaches the patch, the edit's seed changed by
/// the window's place: a whole frame at 6000 pixels would be 288 MB a
/// tone. The film's grain is a hash of the seed and the pixel's place,
/// so the patches are independent, as the harness's windows of one
/// frame are.
///
/// The grain's Amount is the Film section's, a share of the stock's own
/// grain, 0 to 2, applied as the develop applies it
/// ([`greycard_film::grain::GrainParams::at`]): 1, the default, the stock's own
/// to the bit, 0 none.
#[derive(Clone)]
pub struct FilmGrain {
    film: String,
    /// The paper, none for a film scanned.
    paper: Option<String>,
    profile: Profile,
    params: Params,
    model: greycard_film::Model,
    amount: f64,
}

impl FilmGrain {
    /// `film` printed on `paper`, or scanned when it is a slide (the
    /// paper then stands down, as in the Film section), from `pack`.
    pub fn new(pack: &Pack, film: &str, paper: &str) -> Result<Self, String> {
        let profile = pack
            .profile(film)
            .ok_or_else(|| format!("{film}: not in the pack"))?
            .clone();
        let scan = profile.is_slide();
        let base = Params {
            output: RgbSpace::Srgb,
            output_encode: true,
            scan_film: scan,
            ..Params::new()
        };
        let fit = exposure::match_grey(
            pack,
            film,
            paper,
            &base,
            PATH,
            GreyMatch {
                scene: MID_GREY,
                display: exposure::GREYCARD_GREY_DISPLAY,
            },
        )
        .map_err(|e| format!("{film} on {paper}: no grey match: {e}"))?;
        let params = fit.apply(&base);
        let model = greycard_film::Model::new(pack, film, paper, &params)
            .map_err(|e| format!("{film} on {paper}: {e}"))?;
        Ok(Self {
            film: film.to_string(),
            paper: (!scan).then(|| paper.to_string()),
            profile,
            params,
            model,
            amount: 1.0,
        })
    }

    /// The grain's share of the stock's own.
    pub fn amount(&self) -> f64 {
        self.amount
    }

    /// The same film with its grain at `amount` of the stock's own.
    pub fn at(&self, amount: f64) -> Self {
        Self {
            amount,
            ..self.clone()
        }
    }

    /// Whether the film is black and white: one emulsion, so one grain
    /// for the three channels, and a black and white picture.
    pub fn is_bw(&self) -> bool {
        self.profile.is_bw()
    }

    /// The case the film's own picture asks for: a black and white
    /// film's grain in a black and white picture, a color film's in a
    /// color one, partly shared as its dye layers are.
    pub fn case(&self) -> Case {
        if self.is_bw() {
            Case::MONO_IMAGE_MONO_GRAIN
        } else {
            Case::COLOR_IMAGE_COLOR_GRAIN
        }
    }

    /// The print without the grain at each of `tones`: the tone itself
    /// where the print reaches it.
    pub fn reached(&self, tones: &[[f32; 3]]) -> Vec<[f64; 3]> {
        tones
            .iter()
            .map(|t| self.print(self.scene_for(*t)))
            .collect()
    }

    /// Whether the grain keeps the density's mean, at every eighth of a
    /// stop whose print without the grain is within the harness's greys:
    /// the film's density with the grain, averaged over `patches` flat
    /// frames `side` across (each its own seed, its margin of the
    /// grain's reach left out), printed, against the density without
    /// it, printed. Black box as the harness is, the Mean cannot tell a
    /// grain whose mean is off from an even grain the print's curve
    /// bends; this is the first alone, read in the print so its unit is
    /// the Mean's, and at many more tones than the harness's patches.
    /// At the full frame's pitch.
    pub fn bias(&self, patches: usize, side: usize) -> Vec<Bias> {
        let films: Vec<Film> = (0..patches)
            .map(|p| self.film(FRAME, SEED ^ ((p as u64 + 1) << 52), true))
            .collect();
        let margin = films[0].reaches()[2];
        let n = side + 2 * margin;
        let r = Rect::new(0, 0, n, n);
        let steps = ((STOPS.1 - STOPS.0) / BIAS_STEP).round() as usize;
        (0..=steps)
            .into_par_iter()
            .filter_map(|i| {
                let stops = STOPS.0 + BIAS_STEP * i as f64;
                let tone = luma(self.print([stops; 3]));
                if !(GREYS[0] as f64..=GREYS[GREYS.len() - 1] as f64).contains(&tone) {
                    return None;
                }
                let m = &self.model;
                let log_e = m.expose([MID_GREY * stops.exp2(); 3]);
                let plain = self.output(m.develop(log_e));
                let planes: [Plane; 3] = std::array::from_fn(|c| Plane {
                    rect: r,
                    data: vec![log_e[c] as f32; r.len()],
                });
                let each: Vec<[f64; 3]> = films
                    .iter()
                    .map(|f| {
                        let d = f.develop(&planes, n, n, r, 1);
                        let mean: [f64; 3] = std::array::from_fn(|c| {
                            let mut sum = 0.0;
                            for y in margin..n - margin {
                                for x in margin..n - margin {
                                    sum += d[c].at(x, y) as f64;
                                }
                            }
                            sum / (side * side) as f64
                        });
                        let o = self.output(mean);
                        std::array::from_fn(|c| o[c] - plain[c])
                    })
                    .collect();
                let k = each.len() as f64;
                let shift: [f64; 3] =
                    std::array::from_fn(|c| each.iter().map(|e| e[c]).sum::<f64>() / k);
                let se = std::array::from_fn(|c| {
                    let ss: f64 = each.iter().map(|e| (e[c] - shift[c]).powi(2)).sum();
                    (ss / (k - 1.0) / k).sqrt()
                });
                Some(Bias {
                    stops,
                    tone,
                    shift,
                    se,
                })
            })
            .collect()
    }

    /// The output, encoded, of a film's density: printed and scanned,
    /// or scanned, as [`greycard_film::Model::taps`] has it.
    fn output(&self, d: [f64; 3]) -> [f64; 3] {
        let m = &self.model;
        if m.is_printed() {
            m.scan(m.develop_print(m.enlarge(d, PATH)), PATH)
        } else {
            m.scan(d, PATH)
        }
    }

    /// The print, encoded, of a flat scene at `stops` about mid grey,
    /// each channel, without the spatial passes.
    fn print(&self, stops: [f64; 3]) -> [f64; 3] {
        self.model.render(stops.map(|s| MID_GREY * s.exp2()), PATH)
    }

    /// The scene's stops, each channel, whose print is `tone`, or comes
    /// nearest it ([`FilmGrain`]).
    fn scene_for(&self, tone: [f32; 3]) -> [f64; 3] {
        let t = tone.map(f64::from);
        let held = |s: f64| s.clamp(STOPS.0, STOPS.1);
        // The neutral grey first, by halves: a print brightens as its
        // scene does, scanned or printed.
        let want = luma(t);
        let (mut lo, mut hi) = STOPS;
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            if luma(self.print([mid; 3])) < want {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let mut u = [0.5 * (lo + hi); 3];
        // Then the color, by damped Gauss-Newton on the three stops: a
        // black and white film's print is grey whatever the color, and
        // the damping keeps its step to the grey's.
        let err = |o: [f64; 3]| (0..3).map(|c| (t[c] - o[c]).powi(2)).sum::<f64>();
        let mut o = self.print(u);
        const H: f64 = 1e-3;
        for _ in 0..32 {
            let r: [f64; 3] = std::array::from_fn(|c| t[c] - o[c]);
            if r.iter().all(|v| v.abs() < 1e-6) {
                break;
            }
            // j[i][k]: output i's change with input k's stops.
            let mut j = [[0.0; 3]; 3];
            for k in 0..3 {
                let mut up = u;
                up[k] += H;
                let ou = self.print(up);
                for i in 0..3 {
                    j[i][k] = (ou[i] - o[i]) / H;
                }
            }
            let mut a = [[0.0; 3]; 3];
            let mut b = [0.0; 3];
            for k in 0..3 {
                for l in 0..3 {
                    a[k][l] = (0..3).map(|i| j[i][k] * j[i][l]).sum();
                }
                b[k] = (0..3).map(|i| j[i][k] * r[i]).sum();
            }
            let damp = 1e-6 * (a[0][0] + a[1][1] + a[2][2]).max(1e-12);
            for (k, row) in a.iter_mut().enumerate() {
                row[k] += damp;
            }
            let Some(step) = solve3(a, b) else { break };
            // Halved until it helps; none that does ends the search.
            let mut scale = 1.0;
            let mut better = None;
            for _ in 0..12 {
                let v: [f64; 3] = std::array::from_fn(|k| held(u[k] + scale * step[k]));
                let ov = self.print(v);
                if err(ov) < err(o) {
                    better = Some((v, ov));
                    break;
                }
                scale *= 0.5;
            }
            match better {
                Some((v, ov)) => (u, o) = (v, ov),
                None => break,
            }
        }
        u
    }

    /// The film with the passes this patch is rendered with, at a
    /// frame `frame` across and the seed `seed`, its grain on or off.
    fn film(&self, frame: (u32, u32), seed: u64, grain: bool) -> Film {
        let px = pixel_um(FORMAT_MM, frame.0 as usize, frame.1 as usize);
        let mut sp = SpatialParams::for_film(&self.profile, px, seed);
        sp.halation = None;
        sp.coupler_diffusion = None;
        // As the develop has it: at 1 the stock's own, at 0 none.
        let amount = (grain && self.amount > 0.0).then_some(self.amount);
        sp.grain = sp.grain.and_then(|g| amount.map(|a| g.at(a)));
        Film::with_model(self.model.clone(), &self.profile, &self.params, &sp)
            .unwrap_or_else(|e| panic!("{}: {e}", self.film))
    }
}

/// `a x = b` for a 3 by 3 `a`, by Cramer's rule; none when `a` is
/// singular.
fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(a);
    if !d.is_normal() {
        return None;
    }
    Some(std::array::from_fn(|k| {
        let mut m = a;
        for (row, v) in m.iter_mut().zip(b) {
            row[k] = v;
        }
        det(m) / d
    }))
}

impl Model for FilmGrain {
    fn name(&self) -> String {
        let print = match &self.paper {
            Some(p) => format!("{} on {p}", self.film),
            None => format!("{}, scanned", self.film),
        };
        format!("greycard-film: {print}, amount {}", self.amount)
    }

    fn render(&self, w: &Window, tones: &[[f32; 3]], _: Case) -> Vec<Vec<[f32; 3]>> {
        let seed = SEED ^ (u64::from(w.frame.0) << 40) ^ (u64::from(w.x0) << 20) ^ u64::from(w.y0);
        let on = self.film(w.frame, seed, true);
        let off = self.film(w.frame, seed, false);
        let margin: usize = on.reaches().iter().sum();
        let s = w.side;
        let n = s + 2 * margin;
        let rect = Rect::new(margin, margin, s, s);
        tones
            .iter()
            .map(|tone| {
                let scene = self.scene_for(*tone).map(|v| (MID_GREY * v.exp2()) as f32);
                let img = Image {
                    w: n,
                    h: n,
                    data: scene.repeat(n * n),
                };
                let a = on.render_rect(&img, rect, PATH, 1);
                let b = off.render_rect(&img, rect, PATH, 1);
                assert_eq!((a.w, a.h), (s, s));
                (0..s * s)
                    .map(|i| {
                        std::array::from_fn(|c| tone[c] + a.data[i * 3 + c] - b.data[i * 3 + c])
                    })
                    .collect()
            })
            .collect()
    }
}
