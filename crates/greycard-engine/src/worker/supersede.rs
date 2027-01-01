//! The window's first round giving way to a newer request: the walk of
//! a develop whose picture the window would drop (it shows only the
//! newest generation's) stops where going on would make nothing the
//! newer request starts from.
//!
//! The rule, asked before each stage and inside those that can stop
//! part way: the work from here to the walk's next kept point is worth
//! finishing only if a walk of the newer request would start from that
//! point ([`crate::walk::would_resume`]). A base a slider's develop
//! needs anyway is made through and kept; the stages after it, whose
//! picture the newer develop makes again, are not. An open of another
//! file needs nothing of this one's, and is given way to at once; so is
//! the editor stopping, which would otherwise wait out a denoise.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Mutex;

use greycard_core::stop::Stop;
use greycard_edit::Edit;

use super::Input;
use super::handle::{Holds, holds};
use super::{Job, Queue, window_steps};
use crate::stages::{Keep, Stage, Step, Steps};
use crate::walk::{Hold, Place, would_resume};

/// A list a walk could take, and where each of its steps runs.
type List = (Steps, Vec<Place>);

/// A window's first round's hold ([`super::develop::Round::superseded`]).
pub(super) struct Superseded<'a> {
    lock: &'a Mutex<Queue>,
    /// The file the walk is of.
    path: Option<&'a Path>,
    /// The walk is an open's: it gives way only to the open of another
    /// file. A develop of its own frame sent meanwhile lands after it,
    /// with what the open says of the frame (its generation, its
    /// neighbors) already said.
    open: bool,
    input: &'a Input,
    lenses: Option<&'a greycard_lens::Database>,
    /// A device is lent to the walk, as to the newer develop's.
    lent: bool,
    /// The lists a walk of the newer develop could take (with and
    /// without its learned denoiser, and its highlight fill left for a
    /// round after), by the generation they are of: made once.
    newer: RefCell<Option<(u64, Vec<List>)>>,
    /// The walk's list and places as it last asked, and the step.
    walk: RefCell<(Vec<Step>, Vec<Place>)>,
    at: Cell<usize>,
    /// Set once the walk is to stop, and so for the rest of it.
    stop: Stop,
    /// The develop is of a slider still held.
    under_slider: bool,
}

/// What the slot holds, as a first round weighs it.
enum Newer {
    /// Nothing the walk gives way to.
    Nothing,
    /// The editor is stopping: nobody is left to take the picture.
    Leaving,
    /// An open of another file: nothing of this walk serves it.
    Elsewhere,
    /// A develop of this frame of this generation, with its edit and
    /// turn when its lists are still to be made.
    Develop(u64, Option<(Box<Edit>, u8)>),
}

impl<'a> Superseded<'a> {
    pub(super) fn new(
        lock: &'a Mutex<Queue>,
        path: Option<&'a Path>,
        open: bool,
        input: &'a Input,
        lenses: Option<&'a greycard_lens::Database>,
        lent: bool,
    ) -> Self {
        Self {
            lock,
            path,
            open,
            input,
            lenses,
            lent,
            newer: RefCell::new(None),
            walk: RefCell::new((Vec::new(), Vec::new())),
            at: Cell::new(0),
            stop: Stop::new(),
            under_slider: false,
        }
    }

    /// The develop is of a slider still held, or not.
    pub(super) fn under_slider(self, under_slider: bool) -> Self {
        Self {
            under_slider,
            ..self
        }
    }

    /// What the slot holds now; a develop's edit is copied out only
    /// when its generation is not `known`, whose lists are made.
    fn newer(&self, stage: &'static str, known: Option<u64>) -> Newer {
        #[allow(unused_mut)]
        let mut q = self.lock.lock().expect("worker queue");
        // A test's request, sent as the walk asks at the stage it names.
        #[cfg(test)]
        if q.newer_at_by_test
            .as_ref()
            .is_some_and(|(at, _)| *at == stage)
            && let Some((_, job)) = q.newer_at_by_test.take()
        {
            q.develop = Some(job);
        }
        #[cfg(not(test))]
        let _ = stage;
        if q.stopping {
            return Newer::Leaving;
        }
        match &q.develop {
            Some(Job::Open { path, .. }) if self.path != Some(path.as_path()) => Newer::Elsewhere,
            Some(Job::Develop {
                edit,
                generation,
                turn,
                of,
            })
            | Some(Job::DevelopHeld {
                edit,
                generation,
                turn,
                of,
                ..
            }) if !self.open && holds(None, self.path, of.as_ref()) == Holds::Frame => {
                let made = (known != Some(*generation)).then(|| (Box::new(edit.clone()), *turn));
                Newer::Develop(*generation, made)
            }
            _ => Newer::Nothing,
        }
    }

    /// The lists a walk of `edit` at `turn` could take on this frame.
    fn lists(&self, edit: &Edit, turn: u8) -> Vec<List> {
        let facts = self.input.walked().facts(turn % 4);
        let (steps, plan) = window_steps(edit, &facts, self.lenses, self.lent);
        let plan = if self.lent {
            plan
        } else {
            vec![Place::Cpu; plan.len()]
        };
        let mut lists = vec![(steps, plan)];
        if lists[0].0.ops().any(|s| matches!(s, Stage::Learned(_))) {
            let (s, p) = &lists[0];
            lists.push((s.without_learned(), crate::walk::replan(s, p)));
        }
        let unfilled: Vec<_> = lists
            .iter()
            .filter_map(|(s, p)| {
                let at = s.fill_at()?;
                let mut p = p.clone();
                p.insert(at, Place::Cpu);
                p.remove(at + 1);
                Some((s.kept_before_fill().without_fill(), p))
            })
            .collect();
        lists.extend(unfilled);
        lists
    }

    /// Whether the walk, at step `at` of its list, is to stop for what
    /// the slot holds.
    fn asked(&self, at: usize) -> bool {
        if self.stop.is_stopped() {
            return true;
        }
        let (steps, plan) = &*self.walk.borrow();
        let name = match steps.get(at) {
            Some(Step::Op(stage)) => stage.name(),
            _ => "step",
        };
        let known = self.newer.borrow().as_ref().map(|(g, _)| *g);
        let stops = match self.newer(name, known) {
            Newer::Nothing => false,
            Newer::Leaving | Newer::Elsewhere => true,
            Newer::Develop(generation, made) => {
                let mut newer = self.newer.borrow_mut();
                if let Some((edit, turn)) = made {
                    *newer = Some((generation, self.lists(&edit, turn)));
                }
                let lists = &newer.as_ref().expect("made for this generation").1;
                !serves_ahead(steps, plan, at, lists)
            }
        };
        if stops {
            tracing::debug!(
                "nothing wants this develop now (a newer request, or the editor stopping): \
                 it gives way at the {name}"
            );
            #[cfg(test)]
            self.lock
                .lock()
                .expect("worker queue")
                .gave_way_by_test
                .push(name);
            self.stop.stop();
        }
        stops
    }
}

/// Whether the work of a walk of `steps` under `plan` from step `at` to
/// its next kept point would be started from by a walk of one of
/// `lists`. The developed picture is not counted: the window's CPU walk
/// keeps it for an export and a save (`develop_with` takes it), and a
/// film's on the device is one sharpen from the point before it.
fn serves_ahead(steps: &[Step], plan: &[Place], at: usize, lists: &[List]) -> bool {
    let next = (at..steps.len()).find_map(|m| match steps[m] {
        Step::Keep(keep) if keep != Keep::Developed => Some((m, keep)),
        _ => None,
    });
    let Some((m, keep)) = next else {
        return false;
    };
    let places = plan.get(..=m).unwrap_or(plan);
    lists
        .iter()
        .any(|(s, p)| would_resume(&steps[..=m], places, keep, s, p))
}

impl Hold for Superseded<'_> {
    fn give_way_at(&self, steps: &Steps, plan: &[Place], at: usize) -> bool {
        {
            let mut walk = self.walk.borrow_mut();
            if walk.0 != steps.steps || walk.1 != plan {
                *walk = (steps.steps.clone(), plan.to_vec());
            }
        }
        self.at.set(at);
        self.asked(at)
    }

    /// Inside a stage, the work in hand is that stage's: weighed from
    /// it, the first step from where the walk last asked that is it.
    fn give_way_inside(&self, stage: &Stage) -> bool {
        let from = self.at.get();
        let at = self.walk.borrow().0[from.min(self.walk.borrow().0.len())..]
            .iter()
            .position(|s| matches!(s, Step::Op(op) if op == stage))
            .map_or(from, |k| from + k);
        self.asked(at)
    }

    /// The slider's handle, drawn as it moves, waits behind each
    /// submission of a develop made under it, so an op of that develop's
    /// that takes over two frames goes in submissions as short as the
    /// settle's: at the default's the handle moved four times a second on
    /// a slow card (issue 972). Any other first round is what the window
    /// is waiting for.
    fn budget(&self) -> greycard_gpu::Budget {
        if self.under_slider {
            greycard_gpu::Budget::HELD
        } else {
            greycard_gpu::Budget::DEFAULT
        }
    }
}
