//! The Subject, Background, Sky and Landscape mattes: Subject's
//! run and the matte it shares, a Whole person's edge, the sky's
//! scene and cut, and the Landscape button's offers.

use super::*;

/// The found sky Foliage is cut by, by base develop and raster size,
/// and what the status line said of it: a Sky with no picks too.
pub(super) type SkyCut = (
    (u64, (usize, usize)),
    Option<greycard_ai::Mask>,
    Option<String>,
);

/// A Background's own raster from the Subject matte it shares: one
/// minus every byte. Any other shape reads it unchanged; the CPU
/// reference the composed Background is checked against.
pub(super) fn background_or_not(shape: &Shape, base: &[u8]) -> Vec<u8> {
    if matches!(shape, Shape::Background { .. }) {
        base.iter().map(|&v| 255 - v).collect()
    } else {
        base.to_vec()
    }
}

/// A Sky raster's making, stage by stage, in seconds.
#[derive(Debug, Clone, Default)]
pub struct SkyReport {
    /// The prior's provider, and SAM's (encoder) when it ran.
    pub prior_on: Option<Provider>,
    pub sam_on: Option<Provider>,
    /// Loading the prior, when this raster loaded it.
    pub load: f64,
    pub prior: f64,
    /// SAM's loading and embedding, when this raster paid for them.
    pub sam_load: f64,
    pub embed: f64,
    pub decodes: usize,
    pub stages: sky::Times,
    /// Bringing the matte to the raster's size.
    pub raster: f64,
    pub seeded: bool,
    pub no_sky: Option<sky::NoSky>,
    /// The outline the matte was made from, at the preview's size.
    pub outline: Option<greycard_ai::Mask>,
}

impl Ai {
    /// A Subject model just arrived in the store: drop the one
    /// loaded, if any, so the next Subject mask picks up the new
    /// file rather than reusing the session's first choice forever.
    /// The shared matte is that model's; a different one makes a
    /// different matte, so a Background waiting on it must not read
    /// what the old model made.
    pub fn forget_subject(&mut self) {
        self.subject = None;
        self.cpu_chosen.subject = false;
        self.subject_look = None;
        self.subject_matte = None;
        self.subject_fine = None;
        self.other_side.subject_look = None;
        self.other_side.subject_matte = None;
        self.other_side.subject_fine = None;
        // A Whole person or an Object made without Subject's edge is made
        // again.
        self.cache.retain(|_, (s, _, _)| !takes_subject_edge(s));
        self.retouched
            .retain(|_, (s, _, _, _)| !takes_subject_edge(s));
    }

    /// The Subject model a Whole person's or an Object's edge would run:
    /// the one loaded, else the file the store and the providers pick, else
    /// whichever of the two the store has; none with neither.
    pub(super) fn subject_in_store(&self) -> Option<&'static Model> {
        if let Some(s) = &self.subject {
            return Some(s.model());
        }
        let store = self.store.as_ref()?;
        model_for(&Shape::Subject { fine: false }, Some(store), &[])
            .filter(|m| store.have(m))
            .or_else(|| {
                [&greycard_ai::SUBJECT, &greycard_ai::SUBJECT_WEBGPU]
                    .into_iter()
                    .find(|m| store.have(m))
            })
    }

    /// Subject, `model` loaded if none is, with the card asked for room
    /// for a run.
    pub(super) fn subject_for(
        &mut self,
        model: &'static Model,
        store: &Store,
    ) -> Result<&mut Subject, String> {
        self.mask_room(MaskModel::Subject)?;
        if self.subject.is_none() {
            self.cpu_chosen.subject = self.mask_cpu;
            let on = self.mask_providers();
            let loaded = Subject::load_model(store, model, &on).map_err(|e| e.to_string())?;
            self.subject = Some(loaded);
        }
        Ok(self.subject.as_mut().expect("just loaded"))
    }

    /// The Subject model's first look at base develop `stamp`, and the
    /// provider it ran on: the one kept when it is this develop's, else
    /// a run of `model`, kept there after. A Subject and a Background,
    /// with fine edges or without, and a Whole person on one picture
    /// share the one run.
    fn subject_look(
        &mut self,
        stamp: u64,
        model: &'static Model,
        store: &Store,
    ) -> Result<(greycard_ai::Mask, Provider), String> {
        if let Some((s, look, provider)) = &self.subject_look
            && *s == stamp
        {
            return Ok((look.clone(), *provider));
        }
        self.subject_for(model, store)?;
        let Ai {
            subject, preview, ..
        } = self;
        let (_, rgb, _) = preview.as_ref().expect("a preview is made before a mask");
        let subject = subject.as_mut().expect("just loaded");
        let look = subject.mask(rgb).map_err(|e| e.to_string())?;
        let provider = subject.provider();
        self.subject_look = Some((stamp, look.clone(), provider));
        Ok((look, provider))
    }

    /// The Subject matte of base develop `stamp` at the raster's size
    /// (`raster`, as turned), as a Subject shape without fine edges
    /// makes it, and the provider it ran on: the one kept in
    /// `subject_matte` when it is this develop's, else made of the
    /// model's look, and kept there after.
    pub(super) fn subject_base(
        &mut self,
        stamp: u64,
        raster: (usize, usize),
        model: &'static Model,
        store: &Store,
    ) -> Result<(Vec<u8>, Provider), String> {
        if let Some((s, base, provider)) = &self.subject_matte
            && *s == stamp
        {
            return Ok((base.clone(), *provider));
        }
        let (look, provider) = self.subject_look(stamp, model, store)?;
        let (_, rgb, luma) = self.preview.as_ref().expect("looked at");
        let refined = greycard_ai::subject::fine::plain(&look, rgb, luma);
        dump(rgb, &look, &refined);
        let base = refined.resampled(raster.0, raster.1).to_u8();
        self.subject_matte = Some((stamp, base.clone(), provider));
        Ok((base, provider))
    }

    /// [`Ai::subject_base`] with fine edges (greycard-ai's
    /// `subject::fine`), kept in `subject_fine`; and whether it is whole.
    /// It is not where the second look of a small subject could not be
    /// taken: it is a mask still, of the first alone, and neither kept
    /// here nor to be kept on disk as the one asked for.
    pub(super) fn subject_finely(
        &mut self,
        on: object::Seen,
        raster: (usize, usize),
        model: &'static Model,
        store: &Store,
    ) -> Result<(Vec<u8>, Provider, bool), String> {
        if let Some((s, base, provider)) = &self.subject_fine
            && *s == on.stamp
        {
            return Ok((base.clone(), *provider, true));
        }
        let start = Instant::now();
        let (look, provider) = self.subject_look(on.stamp, model, store)?;
        let looked = start.elapsed().as_secs_f64();
        let (mask, failed) = self.finely(on, &look, raster, model, store)?;
        tracing::info!(
            "a subject with fine edges: the look {looked:.3}s, the edges {:.3}s",
            start.elapsed().as_secs_f64() - looked
        );
        let base = mask.to_u8();
        if let Some(why) = &failed {
            tracing::warn!("the Subject was not looked at again: {}", why.why);
        } else {
            self.subject_fine = Some((on.stamp, base.clone(), provider));
        }
        Ok((base, provider, failed.is_none()))
    }

    /// Subject's matte for a Whole person on base develop `stamp` made
    /// at `turn`, unturned as the People view is: the one a Subject or
    /// Background made on it, in memory or on disk, else a run of the
    /// Subject model, kept for them as theirs. Without the model in
    /// the store, or with a run that fails, why: the person then keeps
    /// SAM's edge, and the People run never waits on a download.
    pub(super) fn person_edge(
        &mut self,
        stamp: u64,
        turn: u8,
        raster: (usize, usize),
        store: &Store,
    ) -> Result<greycard_ai::Mask, Edgeless> {
        #[cfg(any(test, feature = "testing"))]
        if self.sams_edge_only {
            return Err(Edgeless {
                why: "SAM's edge asked for by a test".into(),
                failed: false,
            });
        }
        let Some(model) = self.subject_in_store() else {
            return Err(Edgeless {
                why: "the Subject model is not downloaded".into(),
                failed: false,
            });
        };
        let kept = self
            .subject_matte
            .as_ref()
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, base, _)| base.clone());
        let on_disk = || {
            let path = self.cached_path(&Shape::Subject { fine: false }, Some(model), turn)?;
            read_raster(&path, raster.0, raster.1)
        };
        let base = match kept.or_else(on_disk) {
            Some(base) => base,
            None => {
                let (base, _) = self
                    .subject_base(stamp, raster, model, store)
                    .map_err(|e| Edgeless {
                        why: format!("Subject did not run ({e})"),
                        failed: true,
                    })?;
                if let Some(path) =
                    self.cached_path(&Shape::Subject { fine: false }, Some(model), turn)
                {
                    write_raster(&path, raster.1, &base);
                }
                base
            }
        };
        let (data, w, h) = rotate(&base, raster.0, raster.1, 1, (4 - turn % 4) % 4);
        Ok(greycard_ai::Mask::new(
            w,
            h,
            data.into_iter().map(|v| v as f32 / 255.0).collect(),
        ))
    }

    /// Status note for an empty learned raster. Sky and Landscape caches
    /// store only the raster, so an empty raster means the gate found none
    /// (fresh runs carry the gate's note from `sky_matte` or
    /// `landscape_matte`). Subject, Background, and settled People parts also
    /// report empty mattes. Returns `None` for Object and non-learned shapes.
    pub(super) fn empty_note(&self, shape: &Shape, raster: &Raster) -> Option<String> {
        if raster.data().iter().any(|&v| v > 0) {
            return None;
        }
        match shape {
            Shape::Sky { .. } => Some(no_sky_note(self.file.as_deref())),
            Shape::Landscape { group } => Some(none_found_note(
                &group.label().to_lowercase(),
                self.file.as_deref(),
            )),
            Shape::Subject { .. } => Some(none_found_note("subject", self.file.as_deref())),
            Shape::Background { .. } => Some(none_found_note("background", self.file.as_deref())),
            Shape::Part { phrase, .. } => Some(none_found_note(
                &greycard_edit::mask::part_of(phrase)
                    .map_or(phrase.as_str(), |p| p.label)
                    .to_lowercase(),
                self.file.as_deref(),
            )),
            _ => None,
        }
    }

    /// The scene of base develop `stamp`, made on its preview once for
    /// the develop whoever asks first (a Sky shape, the Landscape
    /// button or a Landscape shape), the sky model loaded for it then.
    /// The provider it ran on, the seconds loading took and the seconds
    /// the run and the labeling took, both none when it was kept.
    fn scene_of(&mut self, stamp: u64, store: &Store) -> Result<(Provider, f64, f64), String> {
        if let Some((s, _, provider)) = &self.scene
            && *s == stamp
        {
            return Ok((*provider, 0.0, 0.0));
        }
        self.mask_room(MaskModel::Sky)?;
        let providers = &self.mask_providers();
        if self.sky.is_none() {
            self.cpu_chosen.sky = self.mask_cpu;
        }
        let Ai {
            sky: loaded,
            scene,
            preview,
            ..
        } = self;
        let (_, rgb, _) = preview.as_ref().expect("a preview is made before a mask");
        let mut load = 0.0;
        if loaded.is_none() {
            let t = Instant::now();
            *loaded = Some(Sky::load(store, providers).map_err(|e| e.to_string())?);
            core_ml_loaded(SKY.id);
            load = t.elapsed().as_secs_f64();
        }
        let model = loaded.as_mut().expect("the Sky model was just loaded");
        let t = Instant::now();
        let made = model.scene(rgb).map_err(|e| e.to_string())?;
        let run = t.elapsed().as_secs_f64();
        *scene = Some((stamp, made, model.provider()));
        #[cfg(any(test, feature = "testing"))]
        {
            self.scene_runs += 1;
        }
        Ok((model.provider(), load, run))
    }

    /// What the Landscape button offers on the preview of base develop
    /// `stamp` of `image` under `edit`: the sky and the landscape's
    /// groups whose gates pass, the largest first; the provider the
    /// model ran on and the seconds the answer took. The model runs
    /// once a develop, for this and for every Sky and Landscape shape
    /// made on it.
    pub fn landscape(
        &mut self,
        stamp: u64,
        image: &WorkingImage,
        edit: &Edit,
        kind: greycard_render::finish::Source,
    ) -> Result<(Vec<Offer>, Provider, f64), String> {
        let store = self
            .store
            .clone()
            .ok_or("no cache directory for the models")?;
        if self.providers.is_empty() {
            self.providers = Provider::available();
        }
        let start = Instant::now();
        self.preview_of(stamp, image, edit, kind);
        let (provider, load, run) = self.scene_of(stamp, &store)?;
        let scene = &self.scene.as_ref().expect("the scene was just made").1;
        let offers = scene.offers();
        let name = self
            .file
            .as_deref()
            .and_then(|f| f.file_name())
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let groups: Vec<String> = landscape::Group::ALL
            .into_iter()
            .filter(|&g| scene.measure(g).area > 0.0)
            .map(|g| {
                let m = scene.measure(g);
                format!(
                    "{} {:.1}% at {:.3}, core {:.2}% ({})",
                    g.name(),
                    m.area * 100.0,
                    m.mean,
                    m.core * 100.0,
                    match scene.gate(g) {
                        Ok(()) => "offered".to_string(),
                        Err(why) => why.says(g),
                    }
                )
            })
            .collect();
        tracing::info!(
            "landscape of {name}: model and labels {run:.3}s on {} (load {load:.2}s); sky {}; {}",
            provider.name(),
            match sky::gate(&scene.prior) {
                Ok(()) => "offered".to_string(),
                Err(why) => why.to_string(),
            },
            groups.join("; ")
        );
        Ok((offers, provider, start.elapsed().as_secs_f64()))
    }

    /// A Landscape shape's matte for `group` on the preview of base
    /// develop `stamp`, at `size`, or none when its gate refuses it;
    /// the provider the prior ran on, and what the status line says
    /// instead of the usual.
    pub(super) fn landscape_matte(
        &mut self,
        stamp: u64,
        image: &WorkingImage,
        group: &greycard_edit::mask::LandscapeGroup,
        size: (usize, usize),
        store: &Store,
    ) -> Result<(Option<greycard_ai::Mask>, Provider, Option<String>), String> {
        let label = group.label();
        let group = landscape::Group::of_name(group.name())
            .ok_or_else(|| format!("{label} is not a part of the landscape this build knows"))?;
        let (provider, load, run) = self.scene_of(stamp, store)?;
        // The sky a group is cut by: the Sky shape with no picks, as
        // it makes one (SAM's outline when SAM is in the store), kept
        // for the develop whichever asks first, a Sky or a Foliage.
        if group.capped_by_sky() && self.sky_cut.as_ref().is_none_or(|c| c.0 != (stamp, size)) {
            let t = Instant::now();
            let aspect = image.height as f32 / image.width.max(1) as f32;
            let (cut, _, _) = self.sky_matte(stamp, image, &[], aspect, size, store)?;
            tracing::info!(
                "the sky Foliage is cut by: {} in {:.3}s",
                if cut.is_some() { "found" } else { "none" },
                t.elapsed().as_secs_f64()
            );
        }
        let scene = &self.scene.as_ref().expect("the scene was just made").1;
        let (_, rgb, luma) = self
            .preview
            .as_ref()
            .expect("a preview is made before a mask");
        let frame = sky::Frame {
            display: rgb,
            luma,
            linear: image,
        };
        let name = self
            .file
            .as_deref()
            .and_then(|f| f.file_name())
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let t = Instant::now();
        let cut = self
            .sky_cut
            .as_ref()
            .filter(|_| group.capped_by_sky())
            .and_then(|c| c.1.as_ref());
        let found = landscape::find(scene, group, &frame, size, cut);
        let edge = t.elapsed().as_secs_f64();
        Ok(match found {
            landscape::Found::Shape { matte, matted } => {
                tracing::info!(
                    "{} of {name}: prior {run:.3}s on {} (load {load:.2}s), edge {edge:.3}s ({})",
                    group.name(),
                    provider.name(),
                    if matted { "matte" } else { "feathered" }
                );
                (Some(matte), provider, None)
            }
            landscape::Found::None(why) => {
                tracing::info!("no {} found in {name}: {}", group.name(), why.says(group));
                (
                    None,
                    provider,
                    Some(none_found_note(group.name(), self.file.as_deref())),
                )
            }
        })
    }

    /// A Sky shape's matte on the preview of base develop `stamp`, at
    /// the preview's size, or none when the gate finds no sky; and the
    /// provider the prior ran on. The prior is kept for the develop,
    /// as SAM's embedding is, so a pick decodes again and no more.
    /// SAM is loaded and the preview embedded only once the gate has
    /// passed, so a frame with no sky never pays for them; with SAM
    /// not in the store the prior's own labels are the outline.
    pub(super) fn sky_matte(
        &mut self,
        stamp: u64,
        image: &WorkingImage,
        picks: &[greycard_edit::mask::Pick],
        aspect: f32,
        size: (usize, usize),
        store: &Store,
    ) -> Result<(Option<greycard_ai::Mask>, Provider, Option<String>), String> {
        let mut report = SkyReport::default();
        let any_positive = picks.iter().any(|p| p.positive);
        let (provider, load, run) = self.scene_of(stamp, store)?;
        report.prior_on = Some(provider);
        report.load = load;
        report.prior = run;
        // SAM's load or its encoder's run asks the card as the Object
        // shape's does, before the decode, and only when the gate
        // passes, so a frame with no sky never pays for it. Refused,
        // the prior's own labels are the outline, as for SAM failing.
        let cold = self.sam.is_none() || self.embedding.as_ref().is_none_or(|e| e.0 != stamp);
        let gated = self
            .scene
            .as_ref()
            .is_some_and(|(_, s, _)| sky::gate(&s.prior).is_ok());
        let refused = if cold && gated && store.have(&SAM) {
            self.mask_room(MaskModel::Sam).err()
        } else {
            None
        };
        let on = self.mask_providers();
        if self.sam.is_none() {
            self.cpu_chosen.sam = self.mask_cpu;
        }
        let Ai {
            scene,
            sam,
            embedding,
            preview,
            file,
            ..
        } = self;
        let (_, rgb, luma) = preview.as_ref().expect("a preview is made before a mask");
        let prior = &scene.as_ref().expect("the scene was just made").1.prior;
        let frame = sky::Frame {
            display: rgb,
            luma,
            linear: image,
        };
        // Picks are in the masks' units, the height in widths.
        let picks: Vec<([f32; 2], bool)> = picks
            .iter()
            .map(|p| ([p.pos[0], p.pos[1] / aspect], p.positive))
            .collect();
        let found = {
            let mut decode =
                |prompts: &[Prompt]| -> greycard_ai::runtime::Result<greycard_ai::Mask> {
                    if let Some(why) = &refused {
                        return Err(greycard_ai::runtime::Error::Short(why.clone()));
                    }
                    if sam.is_none() {
                        let t = Instant::now();
                        *sam = Some(Sam::load(store, &on)?);
                        report.sam_load = t.elapsed().as_secs_f64();
                    }
                    let s = sam.as_mut().expect("SAM was just loaded");
                    report.sam_on = Some(s.providers().0);
                    if embedding.as_ref().is_none_or(|e| e.0 != stamp) {
                        let t = Instant::now();
                        *embedding = Some((stamp, s.embed(rgb)?));
                        report.embed = t.elapsed().as_secs_f64();
                    }
                    let (_, e) = embedding.as_ref().expect("the preview was just embedded");
                    report.decodes += 1;
                    s.decode(e, prompts).map(|(m, _)| m)
                };
            let decode: Option<&mut sky::Decode> = if store.have(&SAM) {
                Some(&mut decode)
            } else {
                None
            };
            let mut times = sky::Times::default();
            let found = sky::find(prior, &frame, &picks, decode, size, &mut times);
            report.stages = times;
            found.map_err(|e| e.to_string())?
        };
        let name = file
            .as_deref()
            .and_then(|f| f.file_name())
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let have_sam = store.have(&SAM);
        let (matte, note) = match found {
            sky::Found::Sky {
                matte,
                seeded,
                outline,
                sam_failed,
            } => {
                report.seeded = seeded;
                report.outline = Some(outline);
                let note = match sam_failed {
                    Some(e) => Some(format!(
                        "sky found from the model's labels alone: the outline model failed ({e})"
                    )),
                    None if any_positive && !have_sam => Some(
                        "sky found; a pick that adds sky needs the Object model, which is not \
                         downloaded"
                            .to_string(),
                    ),
                    None => None,
                };
                (Some(matte), note)
            }
            sky::Found::None(why) => {
                tracing::info!("no sky found in {name}: {why}");
                report.no_sky = Some(why);
                (None, Some(no_sky_note(file.as_deref())))
            }
        };
        let st = report.stages;
        tracing::info!(
            "sky of {name}: prior {:.3}s on {} (load {:.2}s), gate {:.3}s, seeds {:.3}s, \
             outline {:.3}s ({} decodes; SAM load {:.2}s, embed {:.3}s{}), edge {:.3}s",
            report.prior,
            provider.name(),
            report.load,
            st.gate,
            st.seeds,
            st.outline,
            report.decodes,
            report.sam_load,
            report.embed,
            report
                .sam_on
                .map_or(String::new(), |p| format!(" on {}", p.name())),
            st.edge,
        );
        self.last_sky = Some(report);
        // A sky with no picks is the one Foliage is cut by: kept for
        // the develop, so a Foliage after it, or a Sky after a Foliage,
        // costs no second sky. Only at a size Foliage asks for: a Sky's
        // wide matte is no Foliage's cut, and kept it would hold its
        // floats for nothing and put out the narrow one.
        if is_foliages_cut(!picks.is_empty(), size) {
            self.sky_cut = Some(((stamp, size), matte.clone(), note.clone()));
        }
        Ok((matte, provider, note))
    }
}

/// Whether a Sky made at `size`, `picked` or not, is the sky Foliage is
/// cut by, kept for the develop: no picks, and the width Foliage's
/// raster takes (`brush::raster_width` gives Foliage the narrow one on
/// every frame).
pub(super) fn is_foliages_cut(picked: bool, size: (usize, usize)) -> bool {
    !picked && size.0 == RASTER_WIDTH
}

/// The status line for a Sky shape on a frame with no sky.
fn no_sky_note(file: Option<&Path>) -> String {
    none_found_note("sky", file)
}

/// The status line for a shape the model finds none of on a frame:
/// "no water found in FILE".
pub fn none_found_note(what: &str, file: Option<&Path>) -> String {
    let name = file
        .and_then(|f| f.file_name())
        .map_or("this picture".to_string(), |n| {
            n.to_string_lossy().into_owned()
        });
    format!("no {what} found in {name}")
}

/// The shape an offer makes, by the name `Shape::of_kind` takes.
pub fn kind_of(offer: &greycard_ai::landscape::Offer) -> &'static str {
    match offer.kind {
        greycard_ai::landscape::Kind::Sky => "Sky",
        greycard_ai::landscape::Kind::Group(g) => {
            greycard_edit::mask::LandscapeGroup::from(g.name().to_string()).label()
        }
    }
}

/// An offer on the menu: its name and the share of the frame it is.
pub fn words_of(offer: &greycard_ai::landscape::Offer) -> String {
    let percent = (offer.area * 100.0).round().max(1.0);
    format!("{} {percent:.0}%", kind_of(offer))
}

#[cfg(test)]
mod tests;
