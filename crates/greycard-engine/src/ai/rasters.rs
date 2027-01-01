//! The learned rasters: made, kept in memory and on disk, read
//! back, made again on the retouched picture, and asked for again;
//! the preview the models see and the raster files.

use super::*;

/// A base's picture with its retouch applied: the retouch as the
/// develop applied it (sources chosen), the picture, and the Fill
/// patches in it left as they were (a model missing, failed, or wanting
/// a GPU), by id.
#[derive(Clone, Copy)]
pub struct Retouched<'a> {
    pub retouch: &'a Retouch,
    pub image: &'a WorkingImage,
    pub unmade: &'a [u64],
}

/// How much of a learned raster counts as the shape where a patch
/// meets it: an eighth, above the faint haze a matte leaves around.
const MEETS: u8 = 32;

impl Retouched<'_> {
    /// The print of the Fill patches that meet `raster` and how many
    /// there are; none when none do, or when one of them is not made
    /// (the picture there is still the base's).
    pub fn print_over(&self, raster: &Raster) -> Option<(u64, usize)> {
        let under = overlapping(self.retouch, raster);
        if under.is_empty() || under.iter().any(|p| self.unmade.contains(&p.id)) {
            return None;
        }
        Some((print_of(&under), under.len()))
    }

    /// A print of the whole picture: every patch as applied and the
    /// fills left unmade, for the stamp the models' kept work on it
    /// goes by.
    fn picture_print(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let all: Vec<&Patch> = self.retouch.patches.iter().collect();
        (self.retouch.enabled, print_of(&all), self.unmade).hash(&mut h);
        h.finish()
    }
}

/// The Fill patches of `retouch` whose hole meets `raster`'s shape. A
/// Heal or a Clone keeps what is under it (a spot, a hair, a blemish
/// gone), so the shape stands; a Fill takes it out. A patch's points
/// are in units of the picture's width, as the raster's texels are, so
/// its region is found on the raster's own grid.
pub fn overlapping<'a>(retouch: &'a Retouch, raster: &Raster) -> Vec<&'a Patch> {
    if retouch.is_empty() {
        return Vec::new();
    }
    let data = raster.data();
    let w = raster.width;
    retouch
        .patches
        .iter()
        .filter(|p| p.method == greycard_edit::retouch::Method::Fill)
        .filter(|p| {
            let Some(r) = p.region(w, raster.height) else {
                return false;
            };
            (0..r.height).any(|y| {
                (0..r.width).any(|x| {
                    r.cover[y * r.width + x] > 0.0
                        && data
                            .get((r.y + y) * w + r.x + x)
                            .is_some_and(|&v| v >= MEETS)
                })
            })
        })
        .collect()
}

/// A hash of `patches` in every field: their places, sizes, sources,
/// methods, and fill choices and seeds.
pub fn print_of(patches: &[&Patch]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in patches {
        serde_json::to_string(p).unwrap_or_default().hash(&mut h);
    }
    h.finish()
}

/// Whether a learned mask's raster can be had ([`Ai::raster_ready`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    /// In the disk cache.
    Cached,
    /// Not made yet; its model is in the store.
    ToMake,
    /// Not made, and its model, named, is not in the store.
    NoModel(&'static str),
}

impl Ai {
    /// Which Subject file to use: the one already loaded, once there
    /// is one, since the store may have gained the other file since
    /// and the raster in hand is the loaded one's; else `model` — the
    /// choice [`step`] already made for the window, with the session's
    /// declines and the providers record folded in; else, with
    /// neither, the same chooser with no declines and nobody to offer
    /// a fetch to ([`unattended`]), as the export path asks it.
    fn subject_model(&self, model: Option<&'static Model>) -> Option<&'static Model> {
        self.subject
            .as_ref()
            .map(|s| s.model())
            .or(model)
            .or_else(|| unattended(&Shape::Subject { fine: false }, self.store.as_ref(), &[]))
    }

    /// Where a made raster for `shape` on the open file lives on disk:
    /// under the models' cache, in a slot named by a hash of the file,
    /// the model's id and the shape, and in it the raster of the base
    /// of print `self.print`, the print in its name: a raster of
    /// another base is not read, and the slot keeps the last base's
    /// alone ([`write_raster`]). `model` is `raster`'s own, so the
    /// cache is keyed on the exact file it is about to load or has
    /// loaded, not a second, independent guess that can name a
    /// different file (notes, the Subject rewrite offer).
    pub(super) fn cached_path(
        &self,
        shape: &Shape,
        model: Option<&'static Model>,
        turn: u8,
    ) -> Option<PathBuf> {
        self.cached_path_at(shape, model, turn, RASTER_WIDTH)
    }

    /// [`Ai::cached_path`] for a raster `width` texels wide
    /// (`brush::raster_width`): a raster of another width than
    /// `RASTER_WIDTH`, a Sky's on a frame past the rule, has a slot of
    /// its own, so a frame the rule moved to the wide raster makes it
    /// again rather than read the narrow one, and every narrow raster
    /// keeps the slot it had.
    fn cached_path_at(
        &self,
        shape: &Shape,
        model: Option<&'static Model>,
        turn: u8,
        width: usize,
    ) -> Option<PathBuf> {
        if !self.disk {
            return None;
        }
        let file = crate::mask_base::canonical(self.file.as_ref()?);
        let model = match shape {
            Shape::Subject { .. } | Shape::Background { .. } => self.subject_model(model)?,
            Shape::Sky { .. } | Shape::Landscape { .. } => &SKY,
            _ => model_for(shape, self.store.as_ref(), &[])?,
        };
        let prompt = serde_json::to_string(shape).ok()?;
        let store = self.store.as_ref()?;
        let root = self.masks_root.clone()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        file.hash(&mut h);
        model.id.hash(&mut h);
        prompt.hash(&mut h);
        if matches!(shape, Shape::Sky { .. }) {
            SKY_PIPELINE.hash(&mut h);
            store.have(&SAM).hash(&mut h);
        }
        if matches!(shape, Shape::Part { .. }) {
            PART_PIPELINE.hash(&mut h);
        }
        if matches!(shape, Shape::Landscape { .. }) {
            LANDSCAPE_PIPELINE.hash(&mut h);
        }
        // The plain one keeps the slot it had.
        if has_fine_subject(shape) {
            greycard_ai::subject::fine::numbers().hash(&mut h);
        }
        let object = matches!(shape, Shape::Object { .. });
        if object {
            OBJECT_PIPELINE.hash(&mut h);
            object::object_numbers().hash(&mut h);
            // Fine edges asked for before the model was here: made again
            // with them, as a Whole person is.
            if takes_subject_edge(shape) {
                object::edge_number().hash(&mut h);
                self.subject_in_store().is_some().hash(&mut h);
            }
        }
        // Foliage is cut by the sky, whose outline is SAM's once SAM
        // is in, made by the sky's stages: made again when either
        // changes, as a sky is.
        if matches!(
            shape,
            Shape::Landscape {
                group: greycard_edit::mask::LandscapeGroup::Foliage
            }
        ) {
            SKY_PIPELINE.hash(&mut h);
            store.have(&SAM).hash(&mut h);
        }
        // Made again with Subject's edge once a Subject model is in.
        if !object && takes_subject_edge(shape) {
            PERSON_EDGE.hash(&mut h);
            self.subject_in_store().is_some().hash(&mut h);
        }
        // A turned base is another picture to a raster: a half turn
        // keeps the height a cached one is checked by. Only hashed when
        // turned, so every raster made unturned keeps its slot.
        if !turn.is_multiple_of(4) {
            (turn % 4).hash(&mut h);
        }
        // Only hashed when not the narrow width, for the same reason.
        if width != RASTER_WIDTH {
            ("raster width", width).hash(&mut h);
        }
        // Made again on the retouched picture: a slot of its own for
        // the patches it was made under.
        if let Some(print) = self.salt {
            ("retouched", print).hash(&mut h);
        }
        // A proxy's raster, the reduced develop's, beside the full
        // develop's. Only hashed for the proxy, so the full develop's
        // slot is the name the cache gave it before rasters were kept
        // by their base, which the first write in it removes.
        if self.print.size == crate::mask_base::Size::Reduced {
            "reduced".hash(&mut h);
        }
        Some(root.join(format!("{:016x}-{:016x}.png", h.finish(), self.print.hash)))
    }

    /// Whether the raster for `shape` of the frame at `file` at `turn`
    /// can be had, asked before anything of the frame is decoded: from
    /// the disk cache (a file in its slot; its aspect is checked when it
    /// is read), or made by a model in the store, or not at all until a
    /// model is fetched. Nothing is loaded. `frame` is the frame's size
    /// as its file says it stands, turned (`decode::stance_path`): the
    /// raster in the slot of the width the frame takes
    /// (`brush::raster_width`) is the one that counts, so a frame past
    /// the rule with only its old narrow raster is not ready and its
    /// masks are made before a develop is spent on it. Where the file
    /// will not say, a Sky's raster in either width's slot counts, and
    /// one of the width the frame does not take is not read after the
    /// develop ([`Ai::cached_raster`]). `print` is the print of the
    /// base the raster would be read for ([`crate::mask_base::print`]).
    pub fn raster_ready(
        &mut self,
        file: &Path,
        shape: &Shape,
        turn: u8,
        frame: Option<(usize, usize)>,
        print: Print,
    ) -> Ready {
        if self.file.as_deref() != Some(file) {
            self.forget(Some(file.to_path_buf()));
        }
        self.print = print;
        let rule;
        let widths: &[usize] = match (shape, frame) {
            (_, Some(frame)) => {
                rule = [raster_width(shape, frame)];
                &rule
            }
            (Shape::Sky { .. }, None) => &[RASTER_WIDTH, WIDE_RASTER_WIDTH],
            _ => &[RASTER_WIDTH],
        };
        if widths.iter().any(|&w| {
            self.cached_path_at(shape, None, turn, w)
                .is_some_and(|p| p.is_file())
        }) {
            return Ready::Cached;
        }
        // A Sky is the prior's to make, SAM only sharpening its outline;
        // a Landscape shape the prior's alone.
        let model = match shape {
            Shape::Sky { .. } | Shape::Landscape { .. } => Some(&SKY),
            _ => model_for(shape, self.store.as_ref(), &[]),
        };
        match model {
            Some(m) if !self.store.as_ref().is_some_and(|s| s.have(m)) => Ready::NoModel(m.name),
            _ => Ready::ToMake,
        }
    }

    /// Where the raster for `shape` of `file` at `turn` is kept on disk:
    /// for a test that puts one there as the worker would.
    #[cfg(any(test, feature = "testing"))]
    pub fn cached_path_of(
        &mut self,
        file: &Path,
        shape: &Shape,
        turn: u8,
        print: Print,
    ) -> Option<PathBuf> {
        if self.file.as_deref() != Some(file) {
            self.forget(Some(file.to_path_buf()));
        }
        self.print = print;
        self.cached_path(shape, None, turn)
    }

    /// The raster for `shape` of the frame at `file` from the disk cache
    /// alone, for a develop of the frame whose full develop is `full`
    /// (width, height) at `turn`, of the base `print` names: nothing is
    /// loaded and no model runs. The reduced develop's, which keeps no
    /// picture of a frame whose masks are not made yet. The raster's
    /// width is the frame's (`brush::raster_width`).
    pub fn cached_raster(
        &mut self,
        file: &Path,
        shape: &Shape,
        turn: u8,
        full: (u32, u32),
        print: Print,
    ) -> Option<Arc<Raster>> {
        if self.file.as_deref() != Some(file) {
            self.forget(Some(file.to_path_buf()));
        }
        self.print = print;
        let aspect = full.1 as f32 / full.0 as f32;
        let width = raster_width(shape, (full.0 as usize, full.1 as usize));
        let height = raster_height(width, aspect);
        let path = self.cached_path_at(shape, None, turn, width)?;
        // A row either way is the same aspect rounded at another size:
        // the open frame's develop and the reduced one's halved mosaic.
        let data = read_raster_near(&path, width, height)?;
        Some(Arc::new(Raster::from_data(aspect, width, data)))
    }

    /// The raster for `shape`, from the cache when it was made for this
    /// shape on a base of the same print, else from the model on the
    /// preview of `base` (`image`) under `edit`, finished as `kind` is. `model`
    /// is the file to load for a Subject shape when one is not loaded
    /// already — `panel::mask::step`'s own choice, passed down through
    /// `Job::Mask` so the worker never has to re-derive it (and
    /// possibly land on a different file than the one the panel
    /// offered or asked for); `None` from a caller with no session to
    /// ask, which falls back to the plain store-and-providers guess.
    ///
    /// What is made or kept already (a raster cached, a scene kept) is
    /// had without ONNX Runtime; what cannot be had where the runtime
    /// is off says so, rather than the store's or a load's own word
    /// for a model it could not have run anyway.
    // `base` to `turn` are `worker::masks::On`'s picture; moving it is its own change.
    #[allow(clippy::too_many_arguments)]
    pub fn raster(
        &mut self,
        base: Base,
        image: &WorkingImage,
        edit: &Edit,
        kind: greycard_render::finish::Source,
        turn: u8,
        key: Key,
        shape: &Shape,
        model: Option<&'static Model>,
    ) -> Result<Made, String> {
        let frame = (image.width, image.height);
        self.raster_for(frame, base, image, edit, kind, turn, key, shape, model)
    }

    /// [`Ai::raster`] on a picture of a frame whose full develop is
    /// `frame` (width, height): a reduced develop's, whose picture is
    /// smaller than the frame. The raster's width (`brush::raster_width`),
    /// its height and its aspect all follow the frame, not the picture,
    /// whose binning rounds its height: so the reduced develop, the
    /// index's masks and the open frame make the same raster, row for
    /// row, and keep it in the same slot.
    // `base` to `turn` are `worker::masks::On`'s picture; moving it is its own change.
    #[allow(clippy::too_many_arguments)]
    pub fn raster_for(
        &mut self,
        frame: (usize, usize),
        base: Base,
        image: &WorkingImage,
        edit: &Edit,
        kind: greycard_render::finish::Source,
        turn: u8,
        key: Key,
        shape: &Shape,
        model: Option<&'static Model>,
    ) -> Result<Made, String> {
        self.raster_of(frame, base, image, edit, kind, turn, key, shape, model)
            .map_err(|e| match greycard_ai::runtime::status() {
                Err(why) => why.to_string(),
                Ok(_) => e,
            })
    }

    /// [`Ai::raster`] on the base, and made again on the retouched
    /// picture when a Fill patch of `retouched` meets that raster: the
    /// base's raster is the one overlap is measured against, so a fill
    /// that takes a person out does not turn the question back. Beside
    /// the raster, the print of the Fill patches over it
    /// ([`Retouched::print_over`]), none when none is; a shape that
    /// could not be made again keeps the base's raster under that print,
    /// so it is not tried again until the patches change. A fill over it
    /// still unmade leaves the base's raster: the picture there is the
    /// base's.
    // `base` to `turn` are `worker::masks::On`'s picture; moving it is its own change.
    #[allow(clippy::too_many_arguments)]
    pub fn raster_retouched(
        &mut self,
        base: Base,
        image: &WorkingImage,
        retouched: Option<Retouched<'_>>,
        edit: &Edit,
        kind: greycard_render::finish::Source,
        turn: u8,
        key: Key,
        shape: &Shape,
        model: Option<&'static Model>,
    ) -> Result<(Made, Option<u64>), String> {
        let made = self.raster(base, image, edit, kind, turn, key, shape, model)?;
        if made.part.is_some() {
            return Ok((made, None));
        }
        let Some((r, (print, under))) =
            retouched.and_then(|r| Some((r, r.print_over(&made.raster)?)))
        else {
            return Ok((made, None));
        };
        if let Some((s, p, b, raster)) = self.retouched.get(&(key, turn))
            && s == shape
            && *p == print
            && *b == base.print
        {
            let raster = raster.clone();
            return Ok((
                Made {
                    note: self.empty_note(shape, &raster),
                    raster,
                    provider: None,
                    seconds: 0.0,
                    part: None,
                },
                Some(print),
            ));
        }
        // Made as the base's is, on the retouched picture under a stamp
        // of the whole picture's own, with its kept work, into a disk
        // slot of the print's own; the base's raster and kept work stay
        // where they were.
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (base.stamp, r.picture_print(), "retouched").hash(&mut h);
        let kept = self.cache.remove(&(key, turn));
        self.salt = Some(print);
        self.swap_side();
        // A panic in the making goes on to the worker, which keeps us: the
        // slot and the kept work are put back first, or the next ask
        // would read and write the retouched picture's.
        let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.raster(
                Base {
                    stamp: h.finish(),
                    print: base.print,
                },
                r.image,
                edit,
                kind,
                turn,
                key,
                shape,
                model,
            )
        }));
        self.swap_side();
        self.salt = None;
        self.cache.remove(&(key, turn));
        if let Some(k) = kept {
            self.cache.insert((key, turn), k);
        }
        let again = again.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        let name = self
            .file
            .as_deref()
            .and_then(|f| f.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shape_name = shape.name();
        // A failure may pass (a model fetched, a device back): the base's
        // raster stands, given under the print so a develop does not ask
        // again, and is tried again when a model arrives.
        let mut again = match again {
            Ok(m) => m,
            Err(why) => {
                tracing::info!(
                    "the masks of {name}: {shape_name} not made again under its fills ({why}); the base's kept"
                );
                self.fell_back.insert(key);
                return Ok((made, Some(print)));
            }
        };
        self.fell_back.remove(&key);
        match again.part.take() {
            None => {}
            // The person is not on the retouched picture: taken out.
            // Kept in the print's slot, so a reopen does not run the
            // People model again for the same answer.
            Some(Unresolved::Nobody) => {
                let blank = vec![0u8; made.raster.width * made.raster.height];
                self.salt = Some(print);
                self.print = base.print;
                let slot = self.cached_path_at(shape, model, turn, made.raster.width);
                self.salt = None;
                if let Some(path) = &slot {
                    write_raster(path, made.raster.height, &blank);
                }
                again.raster = Arc::new(Raster::from_data(
                    made.raster.aspect,
                    made.raster.width,
                    blank,
                ));
                again.note = None;
            }
            Some(Unresolved::Ask(_)) => {
                tracing::info!(
                    "the masks of {name}: {shape_name} not settled on the retouched picture; the base's kept"
                );
                // Kept under the print: asking again would ask the same.
                self.retouched.insert(
                    (key, turn),
                    (shape.clone(), print, base.print, made.raster.clone()),
                );
                return Ok((made, Some(print)));
            }
        }
        if again.provider.is_some() {
            tracing::info!(
                "the masks of {name}: {shape_name} made again on the retouched picture, under {under} fill{}, in {:.2} s",
                if under == 1 { "" } else { "s" },
                again.seconds
            );
        }
        self.retouched.insert(
            (key, turn),
            (shape.clone(), print, base.print, again.raster.clone()),
        );
        Ok((again, Some(print)))
    }

    /// The open frame's panel was given the raster of `shape` at `key`,
    /// asked with `model`, under the Fill patches of `print`, made from
    /// the base of print `base`.
    pub fn given(
        &mut self,
        key: Key,
        shape: &Shape,
        model: Option<&'static Model>,
        print: Option<u64>,
        base: Print,
    ) {
        self.given.insert(key, (shape.clone(), model, print, base));
    }

    /// The open frame's panel was given `made`, at `turn`: the ask
    /// ([`Ai::given`]) and the raster, whatever came of it. A Part's
    /// whose person is not settled is empty, and is the answer: the
    /// panel draws it, and without it a film's light would hold the
    /// mask back.
    #[allow(clippy::too_many_arguments)]
    pub fn answered(
        &mut self,
        key: Key,
        turn: u8,
        shape: &Shape,
        model: Option<&'static Model>,
        print: Option<u64>,
        base: Print,
        made: &Made,
    ) {
        self.given(key, shape, model, print, base);
        self.gave_raster(key, turn, shape, &made.raster);
    }

    /// The raster [`Ai::given`] was said of, at `turn`.
    pub fn gave_raster(&mut self, key: Key, turn: u8, shape: &Shape, raster: &Arc<Raster>) {
        self.given_rasters
            .insert(key, (turn, shape.clone(), raster.clone()));
    }

    /// The raster of `shape` at `key` for a film's light in the window,
    /// with no model run, and whether it is the one an ask would answer:
    /// that one from the cache, as [`Ai::raster_retouched`] would have
    /// it, else the last given to the panel of the same kind of shape,
    /// which it draws with until the ask is answered.
    #[allow(clippy::too_many_arguments)]
    pub fn film_raster(
        &mut self,
        frame: (usize, usize),
        base: Base,
        retouched: Option<Retouched<'_>>,
        turn: u8,
        key: Key,
        shape: &Shape,
    ) -> (Option<Arc<Raster>>, bool) {
        let model = self
            .given
            .get(&key)
            .filter(|(s, ..)| s == shape)
            .and_then(|(_, model, ..)| *model);
        if let Some(made) = self.raster_cached(frame, base, turn, key, shape, model) {
            match retouched.and_then(|r| r.print_over(&made.raster)) {
                None => return (Some(made.raster), true),
                Some((under, _)) => {
                    let again = self.remade_cached(frame, base, turn, key, shape, model, under);
                    if let Some(again) = again {
                        return (Some(again.raster), true);
                    }
                }
            }
        }
        let last = self.given_rasters.get(&key).filter(|(t, s, _)| {
            *t == turn && std::mem::discriminant(s) == std::mem::discriminant(shape)
        });
        (last.map(|(_, _, r)| r.clone()), false)
    }

    /// `raster` kept in memory as made for `shape` at `key` on a base of
    /// `base`: for a test.
    #[cfg(test)]
    pub(crate) fn made_by_test(
        &mut self,
        key: Key,
        turn: u8,
        shape: &Shape,
        base: Print,
        raster: Arc<Raster>,
    ) {
        self.cache
            .insert((key, turn), (shape.clone(), base, raster));
    }

    /// The model the component at `key` was recorded as given with:
    /// for a test.
    #[cfg(test)]
    pub(crate) fn given_model_by_test(&self, key: Key) -> Option<Option<&'static Model>> {
        self.given.get(&key).map(|(_, model, _, _)| *model)
    }

    /// A model arrived: the components given the base's raster for a
    /// failed second run, each with its shape and model, to be asked for
    /// again.
    pub fn retry_fallbacks(&mut self) -> Vec<(Key, Shape, Option<&'static Model>)> {
        let mut again: Vec<_> = self
            .fell_back
            .drain()
            .filter_map(|key| {
                let (shape, model, _, _) = self.given.get(&key)?;
                Some((key, shape.clone(), *model))
            })
            .collect();
        again.sort_by_key(|(k, _, _)| *k);
        again
    }

    /// The components given to the panel whose raster a develop of the
    /// base of print `base_print` under `retouched` at `turn` changed
    /// the patches of, still `live` with the same shape: each to be
    /// asked for again, with its model. One given from another base is
    /// [`Ai::of_another_base`]'s.
    pub fn to_ask_again(
        &self,
        retouched: Option<Retouched<'_>>,
        base_print: Print,
        turn: u8,
        live: impl Fn(Key, &Shape) -> bool,
    ) -> Vec<(Key, Shape, Option<&'static Model>)> {
        let mut again: Vec<_> = self
            .given
            .iter()
            .filter(|(key, (shape, _, _, made_from))| {
                *made_from == base_print && live(**key, shape)
            })
            .filter_map(|(key, (shape, model, print, _))| {
                let (s, _, base) = self.cache.get(&(*key, turn))?;
                if s != shape {
                    return None;
                }
                let now = retouched.and_then(|r| r.print_over(base)).map(|p| p.0);
                (now != *print).then(|| (*key, shape.clone(), *model))
            })
            .collect();
        again.sort_by_key(|(k, _, _)| *k);
        again
    }

    /// The components given to the panel from a base other than the one
    /// of print `base_print`, still `live` with the same shape: each to
    /// be made again from this one, with its model.
    pub fn of_another_base(
        &self,
        base_print: Print,
        live: impl Fn(Key, &Shape) -> bool,
    ) -> Vec<(Key, Shape, Option<&'static Model>)> {
        let mut again: Vec<_> = self
            .given
            .iter()
            .filter(|(key, (shape, _, _, made_from))| {
                *made_from != base_print && live(**key, shape)
            })
            .map(|(key, (shape, model, _, _))| (*key, shape.clone(), *model))
            .collect();
        again.sort_by_key(|(k, _, _)| *k);
        again
    }

    /// The raster for `shape` at `key` on a frame whose full develop is
    /// `frame` (width, height), from the cache alone: in memory when it
    /// was made for this shape on a base of `base`'s print, else read
    /// from its slot on disk (and kept in memory); None when neither
    /// has it, or nothing is picked yet. No model loads or runs: what
    /// the open frame's first develop is drawn with, before any ask.
    pub fn raster_cached(
        &mut self,
        frame: (usize, usize),
        base: Base,
        turn: u8,
        key: Key,
        shape: &Shape,
        model: Option<&'static Model>,
    ) -> Option<Made> {
        self.print = base.print;
        if let Some((s, p, r)) = self.cache.get(&(key, turn))
            && s == shape
            && *p == base.print
        {
            return Some(Made {
                note: self.empty_note(shape, r),
                raster: r.clone(),
                provider: None,
                seconds: 0.0,
                part: None,
            });
        }
        if !prompted(shape) {
            return None;
        }
        let width = raster_width(shape, frame);
        let aspect = frame.1 as f32 / frame.0.max(1) as f32;
        let height = raster_height(width, aspect);
        let path = self.cached_path_at(shape, model, turn, width)?;
        let data = read_raster(&path, width, height)?;
        let raster = Arc::new(Raster::from_data(aspect, width, data));
        self.cache
            .insert((key, turn), (shape.clone(), self.print, raster.clone()));
        Some(Made {
            note: self.empty_note(shape, &raster),
            raster,
            provider: None,
            seconds: 0.0,
            part: None,
        })
    }

    /// [`Ai::raster_cached`] for the raster made again on the retouched
    /// picture under the Fill patches of print `under`
    /// ([`Retouched::print_over`]): in memory when it was made for this
    /// shape under these patches on a base of `base`'s print, else read
    /// from the print's own slot on disk (and kept in memory), as
    /// [`Ai::raster_retouched`] would read it. No model loads or runs.
    // `under` is the patches' print beside `raster_cached`'s own.
    #[allow(clippy::too_many_arguments)]
    pub fn remade_cached(
        &mut self,
        frame: (usize, usize),
        base: Base,
        turn: u8,
        key: Key,
        shape: &Shape,
        model: Option<&'static Model>,
        under: u64,
    ) -> Option<Made> {
        let made = |ai: &Self, raster: Arc<Raster>| Made {
            note: ai.empty_note(shape, &raster),
            raster,
            provider: None,
            seconds: 0.0,
            part: None,
        };
        if let Some((s, p, b, r)) = self.retouched.get(&(key, turn))
            && s == shape
            && *p == under
            && *b == base.print
        {
            return Some(made(self, r.clone()));
        }
        if !prompted(shape) {
            return None;
        }
        let width = raster_width(shape, frame);
        let aspect = frame.1 as f32 / frame.0.max(1) as f32;
        let height = raster_height(width, aspect);
        self.print = base.print;
        self.salt = Some(under);
        let path = self.cached_path_at(shape, model, turn, width);
        self.salt = None;
        let raster = Arc::new(Raster::from_data(
            aspect,
            width,
            read_raster(&path?, width, height)?,
        ));
        self.retouched.insert(
            (key, turn),
            (shape.clone(), under, base.print, raster.clone()),
        );
        Some(made(self, raster))
    }

    /// Where the raster for `shape` of `file` at `turn`, asked with
    /// `model` on a frame of `frame` (width, height), is kept on disk:
    /// made on the base of `print`, or made again on the retouched
    /// picture under the Fill patches of print `under`. For a test that
    /// puts one there as the worker would.
    #[cfg(test)]
    pub(crate) fn cached_path_under(
        &mut self,
        file: &Path,
        (shape, model): (&Shape, Option<&'static Model>),
        frame: (usize, usize),
        print: Print,
        under: Option<u64>,
    ) -> Option<PathBuf> {
        if self.file.as_deref() != Some(file) {
            self.forget(Some(file.to_path_buf()));
        }
        self.print = print;
        self.salt = under;
        let path = self.cached_path_at(shape, model, 0, raster_width(shape, frame));
        self.salt = None;
        path
    }

    // `base` to `turn` are `worker::masks::On`'s picture; moving it is its own change.
    #[allow(clippy::too_many_arguments)]
    fn raster_of(
        &mut self,
        frame: (usize, usize),
        base: Base,
        image: &WorkingImage,
        edit: &Edit,
        kind: greycard_render::finish::Source,
        turn: u8,
        key: Key,
        shape: &Shape,
        model: Option<&'static Model>,
    ) -> Result<Made, String> {
        let stamp = base.stamp;
        if let Some(made) = self.raster_cached(frame, base, turn, key, shape, model) {
            return Ok(made);
        }
        if !prompted(shape) {
            return Err("nothing picked yet".into());
        }
        let width = raster_width(shape, frame);
        let aspect = frame.1 as f32 / frame.0.max(1) as f32;
        let height = raster_height(width, aspect);
        let cached = self.cached_path_at(shape, model, turn, width);
        // A Background reads the Subject matte, the model run once
        // for whichever of the two asks for it first; a hit here
        // needs no store and loads nothing. The provider that made
        // the shared matte is still returned, so the status line and
        // Show mask react as they do to an actual run rather than
        // going quiet the way a plain cache hit does.
        let fine = has_fine_subject(shape);
        let kept = if fine {
            &self.subject_fine
        } else {
            &self.subject_matte
        };
        if matches!(shape, Shape::Subject { .. } | Shape::Background { .. })
            && let Some((s, base, provider)) = kept
            && *s == stamp
        {
            let data = background_or_not(shape, base);
            if let Some(path) = &cached {
                write_raster(path, height, &data);
            }
            let raster = Arc::new(Raster::from_data(aspect, width, data));
            self.cache
                .insert((key, turn), (shape.clone(), self.print, raster.clone()));
            return Ok(Made {
                note: self.empty_note(shape, &raster),
                raster,
                provider: Some(*provider),
                seconds: 0.0,
                part: None,
            });
        }
        let store = self
            .store
            .clone()
            .ok_or("no cache directory for the models")?;
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        self.preview_of(stamp, image, edit, kind);
        if let Shape::Part {
            phrase,
            route,
            person,
        } = shape
        {
            let start = Instant::now();
            let PartMade {
                data,
                provider,
                part,
                edgeless,
            } = self.part(
                (stamp, turn),
                image,
                kind,
                (phrase, route, person.as_ref()),
                (width, height),
                &store,
            )?;
            let raster = Arc::new(Raster::from_data(aspect, width, data));
            let seconds = start.elapsed().as_secs_f64();
            // Only a settled person's part is kept: an ask is asked
            // again, so the panel can show it and an export can say it.
            // A Whole person whose Subject failed to run is kept only
            // here, its disk key being the one with Subject's edge.
            if part.is_none() {
                if let Some(path) = &cached
                    && !edgeless.as_ref().is_some_and(|e| e.failed)
                {
                    write_raster(path, height, raster.data());
                }
                self.cache
                    .insert((key, turn), (shape.clone(), self.print, raster.clone()));
            }
            let note = match (&part, &edgeless) {
                (Some(p), _) => Some(part_note(p, self.file.as_deref())),
                (None, edgeless) => self.empty_note(shape, &raster).or_else(|| {
                    let e = edgeless.as_ref()?;
                    tracing::info!("Whole person keeps SAM's edge: {}", e.why);
                    Some(format!(
                        "whole person found on {} in {seconds:.2} s, with a coarser edge: {}",
                        provider.label(),
                        e.why
                    ))
                }),
            };
            return Ok(Made {
                raster,
                provider: Some(provider),
                seconds,
                note,
                part,
            });
        }
        if let Shape::Sky { picks } = shape {
            let start = Instant::now();
            let size = (width, height);
            // With no picks, the sky a Foliage was cut by on this
            // develop, when one was: the same sky, made once.
            let kept = match (&self.sky_cut, &self.scene) {
                (Some((k, matte, note)), Some((s, _, provider)))
                    if picks.is_empty() && *k == (stamp, size) && *s == stamp =>
                {
                    Some((matte.clone(), *provider, note.clone()))
                }
                _ => None,
            };
            let (matte, provider, note) = match kept {
                Some(k) => k,
                None => self.sky_matte(stamp, image, picks, aspect, size, &store)?,
            };
            let t = Instant::now();
            let data = match &matte {
                // The matte is made at the raster's size: no resample,
                // which at the same size would only copy it.
                Some(m) if (m.width, m.height) == size => m.to_u8(),
                Some(m) => m.resampled(width, height).to_u8(),
                None => vec![0u8; width * height],
            };
            if let Some(report) = &mut self.last_sky {
                report.raster = t.elapsed().as_secs_f64();
            }
            if let Some(path) = &cached {
                write_raster(path, height, &data);
            }
            let raster = Arc::new(Raster::from_data(aspect, width, data));
            self.cache
                .insert((key, turn), (shape.clone(), self.print, raster.clone()));
            return Ok(Made {
                note,
                raster,
                provider: Some(provider),
                seconds: start.elapsed().as_secs_f64(),
                part: None,
            });
        }
        if let Shape::Landscape { group } = shape {
            let start = Instant::now();
            let (matte, provider, note) =
                self.landscape_matte(stamp, image, group, (width, height), &store)?;
            let data = match &matte {
                Some(m) => m.to_u8(),
                None => vec![0u8; width * height],
            };
            if let Some(path) = &cached {
                write_raster(path, height, &data);
            }
            let raster = Arc::new(Raster::from_data(aspect, width, data));
            self.cache
                .insert((key, turn), (shape.clone(), self.print, raster.clone()));
            return Ok(Made {
                note,
                raster,
                provider: Some(provider),
                seconds: start.elapsed().as_secs_f64(),
                part: None,
            });
        }
        let start = Instant::now();
        if matches!(shape, Shape::Subject { .. } | Shape::Background { .. }) {
            let chosen = self
                .subject_model(model)
                .ok_or("no Subject model to load")?;
            let size = (width, height);
            let (base, provider, whole) = if fine {
                let on = object::Seen {
                    stamp,
                    frame,
                    image,
                    edit,
                    kind,
                };
                self.subject_finely(on, size, chosen, &store)?
            } else {
                let (base, provider) = self.subject_base(stamp, size, chosen, &store)?;
                (base, provider, true)
            };
            let data = background_or_not(shape, &base);
            if let Some(path) = cached.as_ref().filter(|_| whole) {
                write_raster(path, height, &data);
            }
            let raster = Arc::new(Raster::from_data(aspect, width, data));
            self.cache
                .insert((key, turn), (shape.clone(), self.print, raster.clone()));
            return Ok(Made {
                note: self.empty_note(shape, &raster),
                raster,
                provider: Some(provider),
                seconds: start.elapsed().as_secs_f64(),
                part: None,
            });
        }
        let Shape::Object { picks, boxes, fine } = shape else {
            return Err("not a learned shape".into());
        };
        let asked = object::Asked {
            picks,
            boxes,
            fine: *fine,
        };
        let on = object::Seen {
            stamp,
            frame,
            image,
            edit,
            kind,
        };
        let (data, provider, edgeless) = self.object(on, asked, (width, height), &store)?;
        let seconds = start.elapsed().as_secs_f64();
        // One whose Subject failed to run is kept only here, as a Whole
        // person's is.
        if let Some(path) = &cached
            && !edgeless.as_ref().is_some_and(|e| e.failed)
        {
            write_raster(path, height, &data);
        }
        let raster = Arc::new(Raster::from_data(aspect, width, data));
        self.cache
            .insert((key, turn), (shape.clone(), self.print, raster.clone()));
        let note = edgeless.map(|e| {
            tracing::info!("the Object keeps SAM's edge: {}", e.why);
            format!(
                "object found on {} in {seconds:.2} s, with a coarser edge: {}",
                provider.label(),
                e.why
            )
        });
        Ok(Made {
            raster,
            provider: Some(provider),
            seconds,
            part: None,
            note,
        })
    }

    /// The preview of base develop `stamp`, made if it is not the one
    /// kept; everything made on the one before goes with it.
    pub(super) fn preview_of(
        &mut self,
        stamp: u64,
        image: &WorkingImage,
        edit: &Edit,
        kind: greycard_render::finish::Source,
    ) {
        if self.preview.as_ref().is_none_or(|p| p.0 != stamp) {
            let loader = greycard_edit::ForFrame {
                stores: &greycard_edit_io::Stores::user(),
                own_curve: self.own_curve.clone(),
            };
            let rgb = display(image, edit, &loader, kind, Some(PREVIEW));
            let luma = rgb.luma();
            self.preview = Some((stamp, rgb, luma));
            self.embedding = None;
            self.object_views.clear();
            self.encodings.clear();
            self.people = None;
        }
    }
}

/// What a model sees: the picture under the global look alone, no
/// geometry, no vignette, grain, or output sharpen, in sRGB, no more
/// than `PREVIEW` on its long side.
pub fn preview(image: &WorkingImage, edit: &Edit, kind: greycard_render::finish::Source) -> Rgb8 {
    display(
        image,
        edit,
        &greycard_edit_io::Stores::user(),
        kind,
        Some(PREVIEW),
    )
}

/// `preview`'s rendering of one rectangle of `image` (its pixels,
/// clamped to it), at those pixels: what a crop the People model looks
/// closer at is cut from, so an eye in a full-length frame is the
/// sensor's pixels rather than a few dozen of the preview's.
pub fn region(
    image: &WorkingImage,
    edit: &Edit,
    kind: greycard_render::finish::Source,
    rect: sam3::Rect,
) -> Rgb8 {
    region_through(image, edit, &greycard_edit_io::Stores::user(), kind, rect)
}

/// [`region`], reading what the look names through `loader`: a frame's
/// own, where the crop is to be the preview's rendering of it whatever
/// curve that is finished under.
pub(super) fn region_through(
    image: &WorkingImage,
    edit: &Edit,
    loader: &dyn greycard_edit::Loader,
    kind: greycard_render::finish::Source,
    rect: sam3::Rect,
) -> Rgb8 {
    let x0 = rect.x0.min(image.width.saturating_sub(1));
    let y0 = rect.y0.min(image.height.saturating_sub(1));
    let x1 = rect.x1.clamp(x0 + 1, image.width.max(x0 + 1));
    let y1 = rect.y1.clamp(y0 + 1, image.height.max(y0 + 1));
    let (w, h) = (x1 - x0, y1 - y0);
    let c = WorkingImage::CHANNELS;
    let mut crop = WorkingImage::new(w, h);
    for y in 0..h {
        let from = ((y0 + y) * image.width + x0) * c;
        crop.data[y * w * c..(y + 1) * w * c].copy_from_slice(&image.data[from..from + w * c]);
    }
    display(&crop, edit, loader, kind, None)
}

/// The global look alone over `image`, in sRGB, at most `long_edge`
/// on its long side, reading what the look names through `loader`.
fn display(
    image: &WorkingImage,
    edit: &Edit,
    loader: &dyn greycard_edit::Loader,
    kind: greycard_render::finish::Source,
    long_edge: Option<u32>,
) -> Rgb8 {
    let mut edit = edit.clone();
    edit.adjustments.clear();
    edit.geometry = Default::default();
    edit.vignette = Default::default();
    edit.grain = Default::default();
    edit.output_sharpen = Default::default();
    let settings = greycard_render::export::Settings {
        format: greycard_render::export::Format::Jpeg,
        long_edge,
        space: greycard_render::export::Space::Srgb.into(),
        // The models see the picture as it is, not sharpened for a
        // screen.
        sharpen: greycard_render::export::Sharpen::Off,
        // Nor dithered: a region rendered alone is the whole picture's
        // pixels to the byte, which a dither drawn by place is not.
        dither: false,
        ..Default::default()
    };
    let source = (image.width as u32, image.height as u32);
    // No guide plane: the models see a picture the tone equalizer's
    // shifts read the pixel's own luminance for, as they did before
    // the tone equalizer. What a mask is drawn around takes no stop.
    let rendered = greycard_render::export::render(
        image,
        &edit,
        loader,
        source,
        &settings,
        &greycard_render::finish::Learned::new(),
        f32::INFINITY,
        None,
        kind,
        // No masks, so no white of theirs, and no bands.
        None,
        None,
    );
    let greycard_render::export::Pixels::Eight(data) = rendered.pixels else {
        unreachable!("a JPEG render is eight bit");
    };
    Rgb8::new(rendered.width as usize, rendered.height as usize, data)
}

/// With `GREYCARD_AI_DUMP` set to a directory, what the model saw and
/// what it said, as PNGs, for looking at.
pub(super) fn dump(rgb: &Rgb8, mask: &greycard_ai::Mask, refined: &greycard_ai::Mask) {
    let Some(dir) = std::env::var_os("GREYCARD_AI_DUMP") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let save = |name: &str, w: usize, h: usize, data: Vec<u8>, color: image::ExtendedColorType| {
        let path = dir.join(name);
        let file = match std::fs::File::create(&path) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("dump {}: {e}", path.display());
                return;
            }
        };
        use image::ImageEncoder;
        if let Err(e) = image::codecs::png::PngEncoder::new(std::io::BufWriter::new(file))
            .write_image(&data, w as u32, h as u32, color)
        {
            tracing::warn!("dump {}: {e}", path.display());
        }
    };
    save(
        "preview.png",
        rgb.width,
        rgb.height,
        rgb.data.clone(),
        image::ExtendedColorType::Rgb8,
    );
    save(
        "mask.png",
        mask.width,
        mask.height,
        mask.to_u8(),
        image::ExtendedColorType::L8,
    );
    save(
        "refined.png",
        refined.width,
        refined.height,
        refined.to_u8(),
        image::ExtendedColorType::L8,
    );
}

/// A cached raster, if the file is there and is `width` by `height`
/// (another height means another aspect: made for a different develop
/// of the file).
pub(super) fn read_raster(path: &Path, width: usize, height: usize) -> Option<Vec<u8>> {
    let img = image::open(path).ok()?.into_luma8();
    if img.width() as usize != width || img.height() as usize != height {
        return None;
    }
    Some(img.into_raw())
}

/// [`read_raster`], a row more or less than `height` taken too.
fn read_raster_near(path: &Path, width: usize, height: usize) -> Option<Vec<u8>> {
    let img = image::open(path).ok()?.into_luma8();
    if img.width() as usize != width || (img.height() as usize).abs_diff(height) > 1 {
        return None;
    }
    Some(img.into_raw())
}

/// A raster `height` rows tall, as wide as `data` makes it.
pub(super) fn write_raster(path: &Path, height: usize, data: &[u8]) {
    use image::ImageEncoder;
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let part = path.with_extension("part");
        let file = std::fs::File::create(&part)?;
        image::codecs::png::PngEncoder::new(std::io::BufWriter::new(file)).write_image(
            data,
            (data.len() / height.max(1)) as u32,
            height as u32,
            image::ExtendedColorType::L8,
        )?;
        std::fs::rename(&part, path)?;
        Ok(())
    };
    match write() {
        Ok(()) => evict_other_bases(path),
        Err(e) => tracing::warn!("mask cache {}: {e}", path.display()),
    }
}

/// How many bases' rasters a slot keeps on disk: the last made, and
/// two before it, so virtual copies of one frame whose bases differ
/// (a white balance each) are read in turn rather than made again.
pub(super) const BASES_A_SLOT: usize = 3;

/// The rasters of `path`'s slot (`<slot>-<print>.png`,
/// [`Ai::cached_path_at`]) but the newest [`BASES_A_SLOT`] removed, and
/// the slot's raster from before rasters were kept by their base
/// (`<slot>.png`), which no print names: the folder keeps a few a slot
/// however often a white balance or a lens moves the base.
pub(super) fn evict_other_bases(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let Some((slot, _)) = name.split_once('-') else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let unprinted = format!("{slot}.png");
    let mut others = Vec::new();
    for entry in entries.flatten() {
        let other = entry.file_name();
        let Some(other) = other.to_str() else {
            continue;
        };
        if other == unprinted {
            let _ = std::fs::remove_file(entry.path());
        } else if other != name
            && other.ends_with(".png")
            && other.split_once('-').is_some_and(|(s, _)| s == slot)
        {
            let made = entry.metadata().and_then(|m| m.modified()).ok();
            others.push((made, entry.path()));
        }
    }
    // Newest first; the written one is newest of all.
    others.sort_by_key(|(made, _)| std::cmp::Reverse(*made));
    for (_, other) in others.into_iter().skip(BASES_A_SLOT - 1) {
        // Read meanwhile by another run, or held open on Windows: left
        // for the next write to take.
        let _ = std::fs::remove_file(other);
    }
}

#[cfg(test)]
mod tests;
