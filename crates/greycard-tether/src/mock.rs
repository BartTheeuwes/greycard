//! A camera that follows a script.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use crate::codes::response;
use crate::tether::{Destination, Focus, News, Setting, Tether};
use crate::transport::{Command, Data, Event, Response, Transport};
use crate::wire::Params;
use crate::wire::noise::Noise;
use crate::{Error, Result};

/// One transaction expected, and what it is answered with.
pub struct Step {
    operation: u16,
    params: Vec<u32>,
    sent: Option<Vec<u8>>,
    data: Option<Vec<u8>>,
    code: u16,
    /// The transfer ends before its end.
    breaks: bool,
}

impl Step {
    pub fn ok(operation: u16, params: &[u32]) -> Step {
        Step::refused(operation, params, response::OK)
    }

    pub fn refused(operation: u16, params: &[u32], code: u16) -> Step {
        Step {
            operation,
            params: params.to_vec(),
            sent: None,
            data: None,
            code,
            breaks: false,
        }
    }

    pub fn data(operation: u16, params: &[u32], data: Vec<u8>) -> Step {
        Step {
            data: Some(data),
            ..Step::ok(operation, params)
        }
    }

    /// Data that breaks off after these.
    pub fn broken(operation: u16, params: &[u32], data: Vec<u8>) -> Step {
        Step {
            breaks: true,
            ..Step::data(operation, params, data)
        }
    }

    pub fn sent(operation: u16, params: &[u32], sent: Vec<u8>) -> Step {
        Step {
            sent: Some(sent),
            ..Step::ok(operation, params)
        }
    }

    pub fn answered(self, code: u16) -> Step {
        Step { code, ..self }
    }
}

pub struct Mock {
    steps: VecDeque<Step>,
    pub transactions: Vec<u32>,
    pub own_session: bool,
    pub listed: Vec<u16>,
    /// What it says unasked.
    pub events: VecDeque<Event>,
    /// How many steps are left, to be read after it is gone.
    pub left: Rc<Cell<usize>>,
}

impl Mock {
    pub fn new(steps: impl IntoIterator<Item = Step>) -> Mock {
        Mock {
            steps: steps.into_iter().collect(),
            transactions: Vec::new(),
            own_session: false,
            listed: Vec::new(),
            events: VecDeque::new(),
            left: Rc::default(),
        }
    }

    pub fn push(&mut self, steps: impl IntoIterator<Item = Step>) {
        self.steps.extend(steps);
        self.left.set(self.steps.len());
    }

    /// Everything in the script happened.
    pub fn finished(&self) {
        assert!(
            self.steps.is_empty(),
            "{} steps left, {:#06x} next",
            self.steps.len(),
            self.steps[0].operation
        );
    }
}

impl Transport for Mock {
    fn transact(&mut self, command: &Command, data: Data<'_>) -> Result<Response> {
        self.transactions.push(command.transaction);
        let step = self
            .steps
            .pop_front()
            .unwrap_or_else(|| panic!("the script is over, and {command:x?} was asked"));
        self.left.set(self.steps.len());
        assert_eq!(
            (command.operation, command.params.as_slice()),
            (step.operation, step.params.as_slice()),
            "asked {command:x?} where the script has {:#06x} {:x?}",
            step.operation,
            step.params
        );
        match data {
            Data::Out(sent) => assert_eq!(Some(sent), step.sent.as_deref(), "{command:x?}"),
            Data::In { sink, limit } => {
                assert!(step.sent.is_none());
                if let Some(data) = &step.data {
                    if data.len() as u64 > limit {
                        return Err(Error::TooLarge(limit));
                    }
                    sink.write_all(data).map_err(Error::Write)?;
                }
            }
            Data::None => assert!(step.sent.is_none() && step.data.is_none(), "{command:x?}"),
        }
        if step.breaks {
            return Err(Error::Timeout);
        }
        Ok(Response {
            code: step.code,
            params: Params::default(),
        })
    }

    fn next_event(&mut self, _wait: Duration) -> Result<Option<Event>> {
        Ok(self.events.pop_front())
    }

    fn reset(&mut self) -> Result<()> {
        Ok(())
    }

    fn manages_session(&self) -> bool {
        self.own_session
    }

    fn listed_operations(&mut self) -> Vec<u16> {
        self.listed.clone()
    }
}

/// A camera that at times does as it should, and at times answers
/// anything at all.
pub struct Liar {
    noise: Noise,
    /// What a good one would answer to an operation.
    good: Vec<(u16, Vec<u8>)>,
}

impl Liar {
    pub fn new(seed: u64, good: Vec<(u16, Vec<u8>)>) -> Liar {
        Liar {
            noise: Noise::new(seed),
            good,
        }
    }
}

impl Transport for Liar {
    fn transact(&mut self, command: &Command, data: Data<'_>) -> Result<Response> {
        if let Data::In { sink, limit } = data {
            let good = self.good.iter().find(|g| g.0 == command.operation);
            let bytes = match (good, self.noise.below(4)) {
                (Some((_, good)), 0 | 1) => good.clone(),
                (Some((_, good)), 2) if !good.is_empty() => self.noise.spoil(good),
                _ => self.noise.bytes(200),
            };
            if bytes.len() as u64 > limit {
                return Err(Error::TooLarge(limit));
            }
            sink.write_all(&bytes).map_err(Error::Write)?;
        }
        let bad = [
            0x2002, 0x2005, 0x2009, 0x2019, 0xA002, 0xA004, 0xA200, 0xA207,
        ];
        let code = match self.noise.below(8) {
            0 => bad[self.noise.below(bad.len())],
            _ => response::OK,
        };
        Ok(Response {
            code,
            params: Params::read(&self.noise.bytes(20)),
        })
    }

    fn next_event(&mut self, _wait: Duration) -> Result<Option<Event>> {
        let told = self.noise.below(4) != 0;
        Ok(told.then(|| Event {
            code: 0x4000 + self.noise.below(8) as u16,
            transaction: 0,
            params: Params::read(&self.noise.bytes(20)),
        }))
    }

    fn reset(&mut self) -> Result<()> {
        Ok(())
    }
}

/// Do with a camera all that can be done, whatever it answers. A frame
/// that is said to be whole must be.
pub fn try_everything<C: Tether>(camera: &mut C) {
    for _ in 0..3 {
        for news in camera.poll().unwrap_or_default() {
            let News::Frame(frame) = news else { continue };
            let mut got = Vec::new();
            if camera.fetch(&frame, 300, &mut got).is_ok() {
                assert!(!got.is_empty() && got.len() <= 300);
                // One in the memory comes once, whatever its size.
                assert!(
                    frame.storage.is_none() || frame.size == 0 || got.len() as u64 == frame.size
                );
                let _ = camera.acknowledge(&frame);
            }
            assert!(got.len() <= 300);
        }
        let _ = camera.set_destination(Destination::Host);
        for focus in [Focus::Auto, Focus::Leave] {
            let _ = camera.shoot(focus);
        }
        for which in [Setting::Iso, Setting::Aperture, Setting::Shutter] {
            for name in camera.setting(which).choices.iter().take(2) {
                let _ = camera.set(which, name);
            }
        }
        camera.report();
    }
}
