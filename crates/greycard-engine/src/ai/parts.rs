//! The People model's side: the people found on a picture, the one
//! a Part is of and how it is settled, the unturned view they are
//! found on, and the words for a Part left out.

use super::*;

/// The crops' encodings kept beside the preview's, each about 117 MB:
/// two faces and their four eyes, so Iris then Eyebrows then Lips on a
/// couple costs only decodes.
pub(super) const PART_CROPS: usize = 6;

/// Why a Part's raster is empty.
#[derive(Debug, Clone)]
pub enum Unresolved {
    /// Which person is it? The people on the picture to pick from, the
    /// one to highlight, and why it asks.
    Ask(Ask),
    /// No one is on this picture.
    Nobody,
}

impl Unresolved {
    /// What an export's log says of it: a part not sure of its person
    /// needs one picked; one whose person is not found, whoever else
    /// is on the picture, has no one here.
    pub fn left_out(&self) -> &'static str {
        match self {
            Unresolved::Ask(Ask {
                why: Asking::Unsure,
                ..
            }) => PART_ASKS,
            Unresolved::Ask(Ask {
                why: Asking::SomeoneElse,
                ..
            })
            | Unresolved::Nobody => PART_NOBODY,
        }
    }
}

/// The people a Part could be of on a picture, for the panel to pick
/// one from, the guess to highlight (never a pick), and why it asks.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub people: Vec<Candidate>,
    pub guess: Option<usize>,
    pub why: Asking,
}

/// Why a Part asks which person it is of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Asking {
    /// More than one could be the one, or the one here could be: the
    /// likeliest the guess, when there is one.
    #[default]
    Unsure,
    /// Its person is not on this picture, and whoever is here is
    /// someone else: never a guess, but one of them can be picked to
    /// have it.
    SomeoneElse,
}

impl Ask {
    /// The status line while it asks.
    pub fn words(&self) -> &'static str {
        match self.why {
            Asking::Unsure => "which person? click one, or All people",
            Asking::SomeoneElse => {
                "this mask was made for someone else: click a person to use it for them, \
                 or All people"
            }
        }
    }
}

/// What became of a person picked on one frame, looked for on another
/// frame a paste or a sync took the same People shape to ("use this
/// person on all").
#[derive(Debug, Clone, PartialEq)]
pub enum PersonOn {
    /// The shape's own person is decided alone here already: it is
    /// left as it is.
    Settled,
    /// The person picked is found here: this frame's own pick of them,
    /// as a click on their face here would store it.
    Found(greycard_edit::mask::Person),
    /// Not found here, nor told apart from the others: left asking.
    NotFound,
}

/// A person on a picture as the panel shows and picks them.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// The face's box, x0, y0, x1, y1, in the masks' units.
    pub face: [f32; 4],
    /// The face's center, in the masks' units.
    pub at: [f32; 2],
    pub signature: greycard_edit::mask::Signature,
    /// Their body, over the picture in its fractions; none for a face
    /// no body went with.
    pub body: Option<Arc<greycard_ai::Mask>>,
    /// The picture's content hash, for the shape to record.
    pub picture: Option<String>,
}

impl Candidate {
    /// A person the model found on the unturned view, on the picture
    /// as it stands: turned `turn` quarters clockwise, `aspect` its
    /// height over its width.
    fn of(p: &sam3::Person, turn: u8, aspect: f32, picture: &Option<String>) -> Self {
        let a = turn_frac(turn, [p.face[0], p.face[1]]);
        let b = turn_frac(turn, [p.face[2], p.face[3]]);
        let c = turn_frac(
            turn,
            [(p.face[0] + p.face[2]) / 2.0, (p.face[1] + p.face[3]) / 2.0],
        );
        Self {
            face: [
                a[0].min(b[0]),
                a[1].min(b[1]) * aspect,
                a[0].max(b[0]),
                a[1].max(b[1]) * aspect,
            ],
            at: [c[0], c[1] * aspect],
            signature: greycard_edit::mask::Signature {
                kind: p.signature.kind().name().to_string(),
                values: p.signature.values().to_vec(),
            },
            body: p.body.as_ref().map(|m| Arc::new(rotate_mask(m, turn))),
            picture: picture.clone(),
        }
    }

    /// The shape's person, as picked here.
    pub fn person(&self) -> greycard_edit::mask::Person {
        greycard_edit::mask::Person {
            signature: self.signature.clone(),
            at: self.at,
            picture: self.picture.clone(),
        }
    }
}

/// Which of `people` is the face at `at` on the picture a person was
/// picked on: the nearest within about its own face's width, all in
/// the masks' units. A turn moves `at` with the shape, and nothing done
/// to the picture's colors moves it at all.
pub fn at_face(people: &[Candidate], at: [f32; 2]) -> Option<usize> {
    let gap = |p: &Candidate| (p.at[0] - at[0]).hypot(p.at[1] - at[1]);
    people
        .iter()
        .enumerate()
        .filter(|(_, p)| gap(p) <= (p.face[2] - p.face[0]).max(0.01))
        .min_by(|a, b| gap(a.1).total_cmp(&gap(b.1)))
        .map(|(i, _)| i)
}

/// A point in fractions of the camera's own picture, on the picture
/// turned `turn` quarters clockwise.
pub fn turn_frac(turn: u8, [x, y]: [f32; 2]) -> [f32; 2] {
    match turn % 4 {
        1 => [1.0 - y, x],
        2 => [1.0 - x, 1.0 - y],
        3 => [y, 1.0 - x],
        _ => [x, y],
    }
}

/// `data`, `w` by `h` of `ch` values a pixel, turned `turn` quarters
/// clockwise, and its size after.
pub(super) fn rotate<T: Copy>(
    data: &[T],
    w: usize,
    h: usize,
    ch: usize,
    turn: u8,
) -> (Vec<T>, usize, usize) {
    let turn = turn % 4;
    if turn == 0 {
        return (data.to_vec(), w, h);
    }
    let (nw, nh) = if turn % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = data.to_vec();
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match turn {
                1 => (h - 1 - y, x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let (from, to) = ((y * w + x) * ch, (ny * nw + nx) * ch);
            out[to..to + ch].copy_from_slice(&data[from..from + ch]);
        }
    }
    (out, nw, nh)
}

fn rotate_rgb(img: &Rgb8, turn: u8) -> Rgb8 {
    let (data, w, h) = rotate(&img.data, img.width, img.height, 3, turn);
    Rgb8::new(w, h, data)
}

fn rotate_mask(m: &greycard_ai::Mask, turn: u8) -> greycard_ai::Mask {
    let (data, w, h) = rotate(&m.data, m.width, m.height, 1, turn);
    greycard_ai::Mask::new(w, h, data)
}

/// A rectangle of the camera's own picture, `size` its pixels, as the
/// same pixels on the picture turned `turn` quarters clockwise.
fn turn_rect(turn: u8, (w, h): (usize, usize), r: sam3::Rect) -> sam3::Rect {
    let (x0, y0, x1, y1) = (r.x0, r.y0, r.x1, r.y1);
    let (x0, y0, x1, y1) = match turn % 4 {
        1 => (h - y1, x0, h - y0, x1),
        2 => (w - x1, h - y1, w - x0, h - y0),
        3 => (y0, w - x1, y1, w - x0),
        _ => (x0, y0, x1, y1),
    };
    sam3::Rect { x0, y0, x1, y1 }
}

/// What the People model sees of a base: see `Ai::parts_view`.
pub(super) struct PartsView {
    stamp: u64,
    turn: u8,
    preview: Rgb8,
    luma: Vec<f32>,
}

/// The edit the People model's pictures are rendered under: none, so
/// the exposure, the curves and the look a picture is given are not in
/// what a person is known by.
fn neutral() -> Edit {
    Edit::default()
}

/// Which of `people` a click at `at` (the masks' units, `aspect` the
/// picture's height over its width) picks: the one whose face box is
/// under it, else the one whose body is (the highest there, the
/// smaller body on a tie, so a child held up is the child), else none.
pub fn picked(people: &[Candidate], at: (f32, f32), aspect: f32) -> Option<usize> {
    let inside = |b: [f32; 4]| at.0 >= b[0] && at.0 <= b[2] && at.1 >= b[1] && at.1 <= b[3];
    if let Some(i) = people.iter().position(|p| inside(p.face)) {
        return Some(i);
    }
    let (fx, fy) = (at.0, at.1 / aspect.max(1e-6));
    if !(0.0..=1.0).contains(&fx) || !(0.0..=1.0).contains(&fy) {
        return None;
    }
    let area = |m: &greycard_ai::Mask| m.data.iter().filter(|&&v| v > sam3::CUT).count();
    people
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let m = p.body.as_ref()?;
            let x = ((fx * m.width as f32) as usize).min(m.width - 1);
            let y = ((fy * m.height as f32) as usize).min(m.height - 1);
            let v = m.at(x, y);
            (v > sam3::CUT).then_some((i, v, area(m)))
        })
        .min_by(|a, b| {
            if (a.1 - b.1).abs() < 0.01 {
                a.2.cmp(&b.2)
            } else {
                b.1.total_cmp(&a.1)
            }
        })
        .map(|(i, _, _)| i)
}

/// What an export's log says of a Part asking which person it is of.
pub const PART_ASKS: &str = "a People mask needs a person picked";
/// And of a Part whose person is not on the picture.
pub const PART_NOBODY: &str = "a People mask's person isn't in this picture";

/// Which of a frame's left-out items (an export's) are
/// People shapes written empty: (asking, nobody).
pub fn parts_left_out(items: &[String]) -> (usize, usize) {
    let n = |what: &str| items.iter().filter(|i| i.contains(what)).count();
    (n(PART_ASKS), n(PART_NOBODY))
}

/// What a result line adds for a frame, or (`per_frame`) a set's frames, written
/// with a People mask empty: asking which person, or with nobody, as
/// `parts_left_out` counted them over the set; nothing for none.
pub fn parts_words(per_frame: bool, (asks, nobody): (usize, usize)) -> String {
    let lead = |n: usize| {
        if per_frame {
            format!(", {}: ", crate::queue::frames(n))
        } else {
            ", ".to_string()
        }
    };
    let mut s = String::new();
    if asks > 0 {
        s.push_str(&lead(asks));
        s.push_str(PART_ASKS);
    }
    if nobody > 0 {
        s.push_str(&lead(nobody));
        s.push_str(PART_NOBODY);
    }
    s
}

/// The status line while a part is made on the CPU, before the run:
/// a part takes seconds there, an eye's or a mouth's about thirty (an
/// Iris took 29.8 s and Lips 8.7 s in a release build).
pub fn part_on_cpu(route: &greycard_edit::mask::Route) -> &'static str {
    match route {
        greycard_edit::mask::Route::Eye | greycard_edit::mask::Route::Mouth => {
            "finding it on the CPU: an eye or mouth part takes about thirty seconds"
        }
        _ => "finding it on the CPU: this takes several seconds",
    }
}

/// Whether the People model will run on the CPU on this machine: no
/// WebGPU offered.
pub fn parts_on_cpu() -> bool {
    !providers().contains(&Provider::WebGpu)
}

fn route_of(route: &greycard_edit::mask::Route) -> Result<sam3::Route, String> {
    match route {
        greycard_edit::mask::Route::Whole => Ok(sam3::Route::Whole),
        greycard_edit::mask::Route::Eye => Ok(sam3::Route::Eye),
        greycard_edit::mask::Route::Mouth => Ok(sam3::Route::Mouth),
        greycard_edit::mask::Route::Other(name) => {
            Err(format!("the route \"{name}\" is not one this build knows"))
        }
    }
}

impl Ai {
    /// No Part is live on the open picture: the People model, its
    /// encodings and its people go, about 2 GB with a picture's crops;
    /// the next Part loads them again.
    pub fn release_parts(&mut self) {
        if self.sam3.is_some() {
            tracing::debug!("the People model let go: no People shape on the picture");
        }
        self.sam3 = None;
        self.cpu_chosen.sam3 = false;
        self.presets = None;
        self.encodings.clear();
        self.people = None;
        self.parts_view = None;
        self.other_side.people = None;
        self.other_side.parts_view = None;
    }

    /// The People model lent to `other`, or back from it: the export of
    /// a set's other frames runs its own `Ai` on the same thread, and
    /// has the editor's model rather than a second copy of it.
    pub fn lend_parts(&mut self, other: &mut Ai) {
        if self.sam3.is_some() {
            other.sam3 = self.sam3.take();
            other.presets = self.presets.take();
            other.cpu_chosen.sam3 = std::mem::take(&mut self.cpu_chosen.sam3);
        }
        // And the Subject model a Whole person's edge runs.
        if self.subject.is_some() {
            other.subject = self.subject.take();
            other.cpu_chosen.subject = std::mem::take(&mut self.cpu_chosen.subject);
        }
    }

    /// The open file's content hash, read once.
    fn picture_hash(&mut self) -> Option<String> {
        let file = self.file.clone()?;
        if self.picture.as_ref().is_none_or(|(f, _)| *f != file) {
            let hash = greycard_library::hash_file(&file).ok();
            self.picture = Some((file, hash));
        }
        self.picture.as_ref().and_then(|(_, h)| h.clone())
    }

    /// The People model and its table, loaded the first time.
    fn parts_model(&mut self, store: &Store) -> Result<(), String> {
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        if self.presets.is_none() {
            self.presets = Some(Presets::of(store).map_err(|e| e.to_string())?);
        }
        if self.sam3.is_none() {
            self.mask_room(MaskModel::People)?;
            self.sam3 = Some(Sam3::load(store, &self.mask_providers()).map_err(|e| e.to_string())?);
            self.cpu_chosen.sam3 = self.mask_cpu;
        }
        Ok(())
    }

    /// The people on the unturned, look-neutral view of base develop
    /// `stamp` of `image`, as the panel picks among them, the provider
    /// the model ran on and the seconds it took: for a Part chosen from
    /// the menu, which is of the person picked among them, or of the
    /// one person when there is one.
    pub fn people(
        &mut self,
        stamp: u64,
        image: &WorkingImage,
        kind: greycard_render::finish::Source,
        turn: u8,
    ) -> Result<(Vec<Candidate>, Provider, f64), String> {
        greycard_ai::runtime::status().map_err(|why| why.to_string())?;
        let store = self
            .store
            .clone()
            .ok_or("no cache directory for the models")?;
        let start = Instant::now();
        // The People model's encoder runs when the people of this
        // develop are not kept.
        if self.people.as_ref().is_none_or(|(s, _)| *s != stamp) {
            self.mask_room(MaskModel::People)?;
        }
        self.parts_model(&store)?;
        self.parts_view_of(stamp, turn, image, kind);
        let hash = self.picture_hash();
        let Ai {
            sam3,
            presets,
            encodings,
            parts_view,
            people,
            ..
        } = self;
        let sam = sam3.as_mut().expect("the People model was just loaded");
        let presets = presets.as_ref().expect("the table was just read");
        let view = parts_view.as_ref().expect("the view was just made");
        let size = unturned_size(image, turn);
        let mut region = |r: sam3::Rect| parts_region(image, kind, turn, size, r);
        let mut picture = Picture {
            preview: &view.preview,
            luma: &view.luma,
            size,
            key: stamp,
            region: &mut region,
            encodings,
            matte: None,
        };
        let found = people_of(sam, presets, &mut picture, people)?;
        let aspect = image.height as f32 / image.width as f32;
        let out = found
            .iter()
            .map(|p| Candidate::of(p, turn, aspect, &hash))
            .collect();
        Ok((out, sam.providers().0, start.elapsed().as_secs_f64()))
    }

    /// `wanted`, a person picked on another frame, on the look-neutral
    /// view of `image` (a frame's reduced develop, at `turn`), for a
    /// People shape that came here of `carried`: left as it is when
    /// `carried` is decided alone here, else this frame's own pick of
    /// `wanted` when they are found ([`same_person`]), else not found.
    pub fn person_on(
        &mut self,
        image: &WorkingImage,
        kind: greycard_render::finish::Source,
        turn: u8,
        carried: Option<&greycard_edit::mask::Person>,
        wanted: &Picked,
    ) -> Result<PersonOn, String> {
        greycard_ai::runtime::status().map_err(|why| why.to_string())?;
        let store = self
            .store
            .clone()
            .ok_or("no cache directory for the models")?;
        // Another frame: the People model's encoder runs on it.
        self.mask_room(MaskModel::People)?;
        self.parts_model(&store)?;
        // One frame's develop a call: the stamp says nothing more.
        let stamp = 1;
        self.parts_view_of(stamp, turn, image, kind);
        let hash = self.picture_hash();
        let Ai {
            sam3,
            presets,
            encodings,
            parts_view,
            people,
            ..
        } = self;
        let sam = sam3.as_mut().expect("the People model was just loaded");
        let presets = presets.as_ref().expect("the table was just read");
        let view = parts_view.as_ref().expect("the view was just made");
        let size = unturned_size(image, turn);
        let mut region = |r: sam3::Rect| parts_region(image, kind, turn, size, r);
        let mut picture = Picture {
            preview: &view.preview,
            luma: &view.luma,
            size,
            key: stamp,
            region: &mut region,
            encodings,
            matte: None,
        };
        let found = people_of(sam, presets, &mut picture, people)?;
        let aspect = image.height as f32 / image.width as f32;
        let vaspect = view.preview.height as f32 / view.preview.width as f32;
        let candidates: Vec<Candidate> = found
            .iter()
            .map(|q| Candidate::of(q, turn, aspect, &hash))
            .collect();
        if let Some(p) = carried {
            let own = hash.is_some() && p.picture == hash;
            if let Choice::Person(..) = settle(p, found, &candidates, own, turn, (aspect, vaspect))
            {
                return Ok(PersonOn::Settled);
            }
        }
        Ok(
            match same_person(wanted, found, &candidates, turn, (aspect, vaspect)) {
                Some(i) => PersonOn::Found(candidates[i].person()),
                None => PersonOn::NotFound,
            },
        )
    }

    /// The People model's view of base develop `stamp`, made at `turn`
    /// (`parts_view`), made if it is not the one kept; the encodings
    /// and the people made on the one before go with it.
    fn parts_view_of(
        &mut self,
        stamp: u64,
        turn: u8,
        image: &WorkingImage,
        kind: greycard_render::finish::Source,
    ) {
        if self
            .parts_view
            .as_ref()
            .is_none_or(|v| v.stamp != stamp || v.turn != turn)
        {
            let shown = preview(image, &neutral(), kind);
            let rgb = rotate_rgb(&shown, (4 - turn % 4) % 4);
            let luma = rgb.luma();
            self.parts_view = Some(PartsView {
                stamp,
                turn,
                preview: rgb,
                luma,
            });
            self.encodings.clear();
            self.people = None;
        }
    }

    /// A Part's raster at `raster` (width, height), on the preview of
    /// base develop `stamp`, and the provider: of the person the
    /// shape names, found again on this picture (`sam3::choose`), or
    /// of everyone. Empty, and why, where the person is not settled.
    /// A Whole person takes Subject's edge (`person_edge`), run only
    /// once the person is settled; where it cannot, why.
    pub(super) fn part(
        &mut self,
        (stamp, turn): (u64, u8),
        image: &WorkingImage,
        kind: greycard_render::finish::Source,
        (phrase, route, person): PartAsked,
        raster: (usize, usize),
        store: &Store,
    ) -> Result<PartMade, String> {
        let route = route_of(route)?;
        // The People model's encoder runs on a picture it has not
        // encoded; a second Part on one it has decodes alone. Asked
        // before the model loads, since a give-back would drop it.
        if self.encodings.key() != Some(stamp) || !self.encodings.has_preview() {
            self.mask_room(MaskModel::People)?;
        }
        self.parts_model(store)?;
        self.parts_view_of(stamp, turn, image, kind);
        let hash = self.picture_hash();
        let who = match self.settled((stamp, turn), image, kind, phrase, person, &hash)? {
            Ok(who) => who,
            Err(why) => {
                return Ok(PartMade {
                    data: vec![0u8; raster.0 * raster.1],
                    provider: self.sam3.as_ref().expect("loaded").providers().0,
                    part: Some(why),
                    edgeless: None,
                });
            }
        };
        let (matte, edgeless) = if route == sam3::Route::Whole && phrase == sam3::PERSON {
            match self.person_edge(stamp, turn, raster, store) {
                Ok(m) => (Some(m), None),
                Err(e) => (None, Some(e)),
            }
        } else {
            (None, None)
        };
        // Subject's run may have given the card back, the People model
        // with it: loaded again, its encodings kept.
        self.parts_model(store)?;
        let Ai {
            sam3,
            presets,
            encodings,
            parts_view,
            ..
        } = self;
        let sam = sam3.as_mut().expect("the People model was just loaded");
        let presets = presets.as_ref().expect("the table was just read");
        let provider = sam.providers().0;
        let view = parts_view.as_ref().expect("the view was just made");
        let size = unturned_size(image, turn);
        let mut region = |r: sam3::Rect| parts_region(image, kind, turn, size, r);
        let mut picture = Picture {
            preview: &view.preview,
            luma: &view.luma,
            size,
            key: stamp,
            region: &mut region,
            encodings,
            matte: matte.as_ref(),
        };
        let pieces = sam3::find(sam, presets, &mut picture, route, phrase, who.as_ref())
            .map_err(|e| e.to_string())?;
        // Drawn on the unturned picture, then turned as the picture is.
        let unturned = if turn % 2 == 1 {
            (raster.1, raster.0)
        } else {
            raster
        };
        let drawn = sam3::draw(&pieces, picture.size, unturned);
        let data: Vec<u8> = drawn
            .iter()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        let (data, _, _) = rotate(&data, unturned.0, unturned.1, 1, turn);
        Ok(PartMade {
            data,
            provider,
            part: None,
            edgeless,
        })
    }

    /// Which person on the People view of base develop `stamp` a
    /// part asked of `person` is of: `None` for everyone, or why it is
    /// not settled here.
    fn settled(
        &mut self,
        (stamp, turn): (u64, u8),
        image: &WorkingImage,
        kind: greycard_render::finish::Source,
        phrase: &str,
        person: Option<&greycard_edit::mask::Person>,
        hash: &Option<String>,
    ) -> Result<Result<Option<sam3::Person>, Unresolved>, String> {
        let Ai {
            sam3,
            presets,
            encodings,
            parts_view,
            people,
            ..
        } = self;
        let sam = sam3.as_mut().expect("the People model was just loaded");
        let presets = presets.as_ref().expect("the table was just read");
        // Said before any model runs: a phrase not in the table is
        // never asked of a text encoder.
        if presets.phrase(phrase).is_none() {
            return Err(format!("\"{phrase}\" is not in the People model's table"));
        }
        let Some(p) = person else {
            return Ok(Ok(None));
        };
        let view = parts_view.as_ref().expect("the view was just made");
        let size = unturned_size(image, turn);
        let mut region = |r: sam3::Rect| parts_region(image, kind, turn, size, r);
        let mut picture = Picture {
            preview: &view.preview,
            luma: &view.luma,
            size,
            key: stamp,
            region: &mut region,
            encodings,
            matte: None,
        };
        // The picture as it stands: its height over its width, the
        // masks' units' aspect.
        let aspect = image.height as f32 / image.width as f32;
        let found = people_of(sam, presets, &mut picture, people)?;
        let candidates: Vec<Candidate> = found
            .iter()
            .map(|q| Candidate::of(q, turn, aspect, hash))
            .collect();
        let own = hash.is_some() && p.picture == *hash;
        let vaspect = view.preview.height as f32 / view.preview.width as f32;
        let choice = settle(p, found, &candidates, own, turn, (aspect, vaspect));
        Ok(decided(choice, candidates).map(|i| Some(found[i].clone())))
    }
}

/// A Part's raster as `Ai::part` made it.
pub(super) struct PartMade {
    pub(super) data: Vec<u8>,
    pub(super) provider: Provider,
    /// Why it is empty: its person is not settled here.
    pub(super) part: Option<Unresolved>,
    /// Why a Whole person kept SAM's edge.
    pub(super) edgeless: Option<Edgeless>,
}

/// Why a Whole person or an Object kept SAM's edge rather than taking
/// Subject's.
#[derive(Debug)]
pub(super) struct Edgeless {
    pub(super) why: String,
    /// The Subject model was in the store and did not run: the raster
    /// is not kept on disk, whose key says Subject was there.
    pub(super) failed: bool,
}

/// Whether `shape` is a Whole person, whose edge is Subject's matte
/// inside the person's region (`sam3::find`), or an Object with fine
/// edges, which are its matte of the part of the picture the object is in
/// (greycard-ai's `object::edge`), so whose raster changes when a
/// Subject model arrives.
pub fn takes_subject_edge(shape: &Shape) -> bool {
    match shape {
        Shape::Part { phrase, route, .. } => {
            *route == greycard_edit::mask::Route::Whole && phrase == sam3::PERSON
        }
        Shape::Object { fine, .. } => *fine,
        _ => false,
    }
}

/// Whether `shape` is a Subject or a Background with fine edges.
pub fn has_fine_subject(shape: &Shape) -> bool {
    matches!(
        shape,
        Shape::Subject { fine: true } | Shape::Background { fine: true }
    )
}

/// A Part as `Ai::part` takes it: the phrase, its route and the person.
type PartAsked<'a> = (
    &'a str,
    &'a greycard_edit::mask::Route,
    Option<&'a greycard_edit::mask::Person>,
);

/// The base's size turned back to the camera's own orientation.
fn unturned_size(image: &WorkingImage, turn: u8) -> (usize, usize) {
    if turn % 2 == 1 {
        (image.height, image.width)
    } else {
        (image.width, image.height)
    }
}

/// A rectangle of the unturned picture, `size` its pixels, rendered as
/// the People model's view is: under no edit, at its own pixels, turned
/// back to the camera's orientation.
fn parts_region(
    image: &WorkingImage,
    kind: greycard_render::finish::Source,
    turn: u8,
    size: (usize, usize),
    rect: sam3::Rect,
) -> Rgb8 {
    let shown = region(image, &neutral(), kind, turn_rect(turn, size, rect));
    rotate_rgb(&shown, (4 - turn % 4) % 4)
}

/// Who a Part's `person` is among `found`, the people on a picture's
/// unturned view (`candidates`, the same people on the picture as it
/// stands, turned `turn`), `own` when it is the picture they were
/// picked on (by its hash), `aspect` the picture's height over its
/// width as it stands and `vaspect` the view's. On their own picture,
/// the face at `at`, whatever the picture's colors or turn have become
/// since and however many faces are found there now, as long as it is
/// still near their signature (look-neutral, so steady): a turn the
/// shape did not follow, or two files that hash alike, fall through to
/// the rule for other pictures, `sam3::choose`. A face at `at` that is
/// no longer near their signature (its base changed: white balance,
/// profile, lens, noise or demosaic) is not taken alone, but where the
/// rule would not decide either, it asks with that face the guess
/// rather than finding nobody. A person picked on a group and the one
/// person of a portrait are settled alike.
fn settle(
    p: &greycard_edit::mask::Person,
    found: &[sam3::Person],
    candidates: &[Candidate],
    own: bool,
    turn: u8,
    (aspect, vaspect): (f32, f32),
) -> Choice {
    let wanted = sam3::Signature::new(
        sam3::SignatureKind::from_name(&p.signature.kind),
        p.signature.values.clone(),
    );
    let near = |i: usize| {
        wanted.as_ref().is_some_and(|w| {
            let s = &found[i].signature;
            sam3::same_render(w, s) || sam3::distance(w, s).is_some_and(|d| d <= sam3::BOUND)
        })
    };
    let own_face = own.then(|| at_face(candidates, p.at)).flatten();
    if let Some(i) = own_face.filter(|&i| near(i)) {
        return Choice::Person(i, 0.0);
    }
    let there: Vec<(sam3::Signature, [f32; 2])> =
        found.iter().map(|q| (q.signature.clone(), q.at)).collect();
    // `at` in the unturned view's units, as the people's are.
    let f = turn_frac((4 - turn % 4) % 4, [p.at[0], p.at[1] / aspect]);
    let at = [f[0], f[1] * vaspect];
    let choice = match &wanted {
        Some(w) => sam3::choose(w, at, &there),
        // A signature of a known kind that does not read (a value too
        // many or too few) is anyone's.
        None if found.is_empty() => Choice::Nobody,
        None => Choice::Ask { guess: None },
    };
    match (choice, own_face) {
        // On their own picture with a face where theirs was, but read
        // apart from them now (a white balance, profile, lens or
        // demosaic changed since moves the render the signatures are
        // read from): asked, that face the guess, never nobody.
        (Choice::Ask { .. } | Choice::Nobody, Some(i)) => Choice::Ask { guess: Some(i) },
        (choice, _) => choice,
    }
}

/// What `Ai::part` makes of a `choice` among `people`: the person
/// at an index, or why the raster is empty. A person not found
/// (`Choice::Nobody`) on a picture with people on it asks as an unsure
/// choice does, with no guess and words of its own, so one of them can
/// be picked to have the part; on a picture with no one, nobody.
fn decided(choice: Choice, people: Vec<Candidate>) -> Result<usize, Unresolved> {
    let (guess, why) = match choice {
        Choice::Person(i, _) => return Ok(i),
        Choice::Nobody if people.is_empty() => return Err(Unresolved::Nobody),
        Choice::Ask { guess } => (guess, Asking::Unsure),
        Choice::Nobody => (None, Asking::SomeoneElse),
    };
    Err(Unresolved::Ask(Ask { people, guess, why }))
}

/// Which face on another frame of the set a person picked on one frame
/// is, for "use this person on all": the face the match decides alone
/// (`choice`, `sam3::choose` of their signature: the one person of a
/// portrait within BOUND), else on a group the match's guess (within
/// BOUND and clearly the nearest) when it is also the face where theirs
/// was on the frame picked on (`placed`, `at_face` of the pick's
/// place). On a group colors alone never decide, and neither does the
/// place alone, which is whoever stands there; the two together are
/// the people of one sequence. A frame where they part, reframed or
/// its people moved, finds no one and is left asking.
///
/// A person picked out of a group (`group`) is one of several who were
/// near in colors there, so on a frame where the match decides alone,
/// one face found, the place must agree too: a groupmate standing on
/// her own is not taken for them. A person of a portrait is decided by
/// their colors alone, as a pasted mask's is.
fn taken(choice: Choice, placed: Option<usize>, group: bool) -> Option<usize> {
    match choice {
        Choice::Person(i, _) if !group || placed == Some(i) => Some(i),
        Choice::Ask { guess: Some(g) } if placed == Some(g) => Some(g),
        Choice::Person(..) | Choice::Ask { .. } | Choice::Nobody => None,
    }
}

/// A person picked for a People shape, as "use this person on all"
/// looks for them on the other frames.
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    /// As the pick stored them.
    pub person: greycard_edit::mask::Person,
    /// Picked out of an ask of two or more people.
    pub group: bool,
    /// The frame picked on, its quarter turns and its height over its
    /// width as it stood: the place is compared only on a frame that
    /// stands the same way.
    pub turn: u8,
    pub aspect: f32,
}

/// [`taken`] of `wanted` among `found` (and `candidates`, the same as
/// the panel has them), on a picture turned `turn`, `aspect` its
/// height over its width and `vaspect` the People view's. A frame
/// turned another way than the one picked on, or of another shape,
/// has no place to compare: there the place is unknown, which on a
/// group takes no one.
fn same_person(
    wanted: &Picked,
    found: &[sam3::Person],
    candidates: &[Candidate],
    turn: u8,
    (aspect, vaspect): (f32, f32),
) -> Option<usize> {
    let p = &wanted.person;
    let w = sam3::Signature::new(
        sam3::SignatureKind::from_name(&p.signature.kind),
        p.signature.values.clone(),
    )?;
    let there: Vec<(sam3::Signature, [f32; 2])> =
        found.iter().map(|q| (q.signature.clone(), q.at)).collect();
    let f = turn_frac((4 - turn % 4) % 4, [p.at[0], p.at[1] / aspect]);
    let choice = sam3::choose(&w, [f[0], f[1] * vaspect], &there);
    let alike = wanted.turn % 4 == turn % 4 && (wanted.aspect - aspect).abs() <= 0.01;
    let placed = alike.then(|| at_face(candidates, p.at)).flatten();
    taken(choice, placed, wanted.group)
}

/// The people on the preview `picture` shows, found once for its key.
fn people_of<'p>(
    sam: &mut Sam3,
    presets: &Presets,
    picture: &mut Picture,
    kept: &'p mut Option<(u64, Vec<sam3::Person>)>,
) -> Result<&'p [sam3::Person], String> {
    if kept.as_ref().is_none_or(|k| k.0 != picture.key) {
        let found = sam3::people(sam, presets, picture).map_err(|e| e.to_string())?;
        *kept = Some((picture.key, found));
    }
    Ok(&kept.as_ref().expect("just found").1)
}

/// The status line for a Part whose person is not settled.
pub(super) fn part_note(part: &Unresolved, file: Option<&Path>) -> String {
    match part {
        Unresolved::Ask(ask) => ask.words().to_string(),
        Unresolved::Nobody => {
            let name = file
                .and_then(|f| f.file_name())
                .map_or("this picture".to_string(), |n| {
                    n.to_string_lossy().into_owned()
                });
            format!("no one is in {name}")
        }
    }
}

#[cfg(test)]
mod tests;
