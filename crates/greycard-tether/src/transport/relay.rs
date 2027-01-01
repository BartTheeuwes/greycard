//! A [`Driver`] on a thread of its own, and the transport that speaks
//! to it.
//!
//! The driver's calls block and take no deadline, and Windows' belong to
//! the thread that made them ready. So one thread owns the driver from
//! its opening to its closing, and makes every call to it but one: to
//! cancel, which has to come from elsewhere. The caller may be any
//! thread, a window's own too, and waits here with a deadline.
//!
//! Events are not passed on. Our Canon, Nikon, and Sony parts poll the
//! camera with an operation of its own and look here only as a last
//! resort, so a caller is told that none came.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::thread::{Builder, sleep};
use std::time::{Duration, Instant};

use super::driver::{Driver, Go, Load, Outcome, run};
use crate::transport::{Command, Data, Event, Response, Transport};
use crate::usb::framing::{ANSWER, overdue};
use crate::wire::Params;
use crate::{Error, Result};

/// Ends the driver's call that is under way. Called from the caller's
/// thread, and it must not block.
pub type Cancel = Box<dyn Fn() + Send>;

/// How many pieces may wait for the caller to write them.
const AHEAD: usize = 4;

#[derive(Clone, Copy)]
struct Waits {
    /// For the camera to answer, or for the next piece.
    answer: Duration,
    /// For a call to end once it is canceled.
    end: Duration,
}

const WAITS: Waits = Waits {
    answer: ANSWER,
    end: Duration::from_secs(5),
};

enum Ask {
    Transact {
        operation: u16,
        params: Params,
        load: Load,
        tell: SyncSender<Told>,
        stop: Arc<AtomicBool>,
    },
    Listed(SyncSender<Result<Vec<u16>>>),
    Reopen(SyncSender<Result<()>>),
}

enum Told {
    Data(Vec<u8>),
    Done(Outcome),
}

/// The transport.
pub struct Relay {
    /// None once it is being let go.
    ask: Option<Sender<Ask>>,
    cancel: Cancel,
    /// Closed when the thread has let the driver go.
    gone: Receiver<()>,
    waits: Waits,
    /// A transfer was not ended.
    lost: bool,
    /// The thread is stuck in a call that would not end.
    hung: bool,
}

impl Relay {
    /// Start the thread, and open the driver on it.
    pub fn start<D: Driver>(
        open: impl FnOnce() -> Result<(D, Cancel)> + Send + 'static,
    ) -> Result<Relay> {
        Relay::with(WAITS, open)
    }

    fn with<D: Driver>(
        waits: Waits,
        open: impl FnOnce() -> Result<(D, Cancel)> + Send + 'static,
    ) -> Result<Relay> {
        let (ask, asked) = channel();
        let (opened, is_open) = sync_channel(1);
        let (going, gone) = channel();
        let body = move || {
            // Dropped after the driver, and so the last thing told.
            let _going: Sender<()> = going;
            match open() {
                // Nobody waits any more where the send fails.
                Ok((driver, cancel)) => {
                    if opened.send(Ok(cancel)).is_ok() {
                        serve(driver, &asked);
                    }
                }
                Err(e) => {
                    let _ = opened.send(Err(e));
                }
            }
        };
        Builder::new()
            .name("tether".into())
            .spawn(body)
            .map_err(|e| Error::Usb(format!("no thread for the camera: {:?}", e.kind())))?;
        let cancel = match is_open.recv_timeout(waits.answer) {
            Ok(opened) => opened?,
            Err(RecvTimeoutError::Timeout) => return Err(Error::Timeout),
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Disconnected),
        };
        Ok(Relay {
            ask: Some(ask),
            cancel,
            gone,
            waits,
            lost: false,
            hung: false,
        })
    }

    fn send(&self, ask: Ask) -> Result<()> {
        if self.hung {
            return Err(Error::Hung);
        }
        let sent = self.ask.as_ref().is_some_and(|to| to.send(ask).is_ok());
        if sent {
            Ok(())
        } else {
            Err(Error::Disconnected)
        }
    }

    /// Ask for something that is one answer.
    fn ask<R>(&mut self, ask: impl FnOnce(SyncSender<Result<R>>) -> Ask) -> Result<R> {
        let (tell, told) = sync_channel(1);
        self.send(ask(tell))?;
        match told.recv_timeout(self.waits.answer) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Disconnected) => Err(Error::Disconnected),
            Err(RecvTimeoutError::Timeout) => {
                (self.cancel)();
                match told.recv_timeout(self.waits.end) {
                    Ok(answer) => answer,
                    Err(_) => {
                        self.hung = true;
                        Err(Error::Hung)
                    }
                }
            }
        }
    }
}

/// The thread's work, until the transport is let go.
fn serve(mut driver: impl Driver, asked: &Receiver<Ask>) {
    while let Ok(ask) = asked.recv() {
        // A caller that gave up is not told.
        match ask {
            Ask::Transact {
                operation,
                params,
                load,
                tell,
                stop,
            } => {
                let pass = |data| {
                    if stop.load(Ordering::Relaxed) || tell.send(Told::Data(data)).is_err() {
                        Go::Stop
                    } else {
                        Go::On
                    }
                };
                let done = run(&mut driver, operation, &params, load, pass);
                let _ = tell.send(Told::Done(done));
            }
            Ask::Listed(tell) => {
                let _ = tell.send(driver.listed());
            }
            Ask::Reopen(tell) => {
                let _ = tell.send(driver.reopen());
            }
        }
    }
}

impl Transport for Relay {
    fn transact(&mut self, command: &Command, data: Data<'_>) -> Result<Response> {
        if self.lost {
            return Err(Error::LostPlace);
        }
        let (load, mut sink) = match data {
            Data::None => (Load::None, None),
            Data::Out(data) => (Load::Out(data.to_vec()), None),
            Data::In { sink, limit } => (Load::In { limit }, Some(sink)),
        };
        let (tell, told) = sync_channel(AHEAD);
        let stop = Arc::new(AtomicBool::new(false));
        self.send(Ask::Transact {
            operation: command.operation,
            params: command.params,
            load,
            tell,
            stop: stop.clone(),
        })?;

        let began = Instant::now();
        let mut got = 0u64;
        // Our own reason to stop, which is the one to tell of.
        let mut ours = None;
        let mut canceled = false;
        loop {
            let wait = if canceled {
                self.waits.end
            } else {
                self.waits.answer
            };
            match told.recv_timeout(wait) {
                Ok(Told::Data(data)) => {
                    got += data.len() as u64;
                    if ours.is_none()
                        && let Some(sink) = &mut sink
                        && let Err(e) = sink.write_all(&data)
                    {
                        ours = Some(Error::Write(e));
                        stop.store(true, Ordering::Relaxed);
                    }
                    if ours.is_none() && overdue(began.elapsed(), got) {
                        ours = Some(Error::Timeout);
                        stop.store(true, Ordering::Relaxed);
                    }
                }
                Ok(Told::Done(done)) => {
                    self.lost = done.lost;
                    return match ours {
                        // Written in part, or given up on.
                        Some(e) => Err(e),
                        // It may have ended well as we canceled it.
                        None => done.answer,
                    };
                }
                Err(RecvTimeoutError::Timeout) if !canceled => {
                    log::warn!("the camera is silent; canceling {:#06x}", command.operation);
                    stop.store(true, Ordering::Relaxed);
                    canceled = true;
                    (self.cancel)();
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.hung = true;
                    return Err(Error::Hung);
                }
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Disconnected),
            }
        }
    }

    fn next_event(&mut self, wait: Duration) -> Result<Option<Event>> {
        sleep(wait);
        Ok(None)
    }

    fn reset(&mut self) -> Result<()> {
        self.ask(Ask::Reopen)?;
        self.lost = false;
        Ok(())
    }

    fn manages_session(&self) -> bool {
        true
    }

    fn listed_operations(&mut self) -> Vec<u16> {
        self.ask(Ask::Listed).unwrap_or_else(|e| {
            log::warn!("the system did not list the maker's operations: {e}");
            Vec::new()
        })
    }
}

impl Drop for Relay {
    /// Wait for the camera to be closed, for a program that ends at once
    /// would cut that short.
    fn drop(&mut self) {
        self.ask = None;
        if !self.hung && self.gone.recv_timeout(self.waits.end) == Err(RecvTimeoutError::Timeout) {
            log::warn!("the camera is still being closed");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};
    use std::sync::{Condvar, Mutex};

    use super::super::driver::Begun;
    use super::super::driver::script::{Log, Script, answer};
    use super::*;
    use crate::codes::{op, response};
    use crate::data::fixtures::device_info;
    use crate::session::Session;

    const SHORT: Waits = Waits {
        answer: Duration::from_millis(100),
        end: Duration::from_millis(400),
    };

    fn command(operation: u16) -> Command {
        Command {
            operation,
            transaction: 1,
            params: Params::from([3]),
        }
    }

    fn over(script: Script) -> Relay {
        Relay::start(move || Ok((script, Box::new(|| {}) as Cancel))).unwrap()
    }

    fn into(sink: &mut Vec<u8>) -> Data<'_> {
        Data::In { sink, limit: 100 }
    }

    #[test]
    fn a_session_opens_without_opening_one() {
        let info = device_info(6, "", "Maker", "Model", &[op::GET_DEVICE_INFO]);
        let log = Log::default();
        let script = Script {
            log: log.clone(),
            total: Some(info.len() as u64),
            piece: 16 << 10,
            reads: [Ok(info)].into(),
            listed: vec![0x9115],
            ..Script::default()
        };
        let session = Session::open(over(script)).unwrap();
        assert_eq!(session.info().model, "Model");
        assert_eq!(session.added(), [0x9115]);
        session.close().unwrap();
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 3, "{log:?}");
        assert_eq!((log[0].as_str(), log[2].as_str()), ("read 1001", "end"));
    }

    #[test]
    fn data_and_answers_come_across() {
        let script = Script {
            piece: 2,
            reads: (0..9).map(|i| Ok(vec![i; 2])).collect(),
            ..Script::default()
        };
        let mut relay = over(script);
        let mut got = Vec::new();
        let r = relay.transact(&command(0x1009), into(&mut got)).unwrap();
        assert_eq!(r, answer(response::OK));
        assert_eq!(got, (0..9).flat_map(|i| [i; 2]).collect::<Vec<u8>>());
        assert!(relay.transact(&command(0x9114), Data::None).is_ok());
        assert!(relay.transact(&command(0x9110), Data::Out(&[1])).is_ok());
        assert!(relay.manages_session());
        assert_eq!(relay.next_event(Duration::ZERO).unwrap(), None);
    }

    struct Full;

    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_full_disk_ends_the_transfer_and_not_the_camera() {
        let log = Log::default();
        let script = Script {
            log: log.clone(),
            piece: 1,
            reads: (0..60).map(|_| Ok(vec![1])).collect(),
            ..Script::default()
        };
        let mut relay = over(script);
        let sink = &mut Full;
        let e = relay.transact(&command(0x1009), Data::In { sink, limit: 100 });
        assert!(matches!(e, Err(Error::Write(_))));
        assert_eq!(log.lock().unwrap().last().unwrap(), "end");
        assert!(relay.transact(&command(0x1001), Data::None).is_ok());
    }

    #[test]
    fn a_transfer_that_was_not_ended_wants_a_reset() {
        let script = Script {
            ends: Some(Err(Error::System(1))),
            ..Script::default()
        };
        let mut relay = over(script);
        let mut got = Vec::new();
        assert!(relay.transact(&command(0x1009), into(&mut got)).is_err());
        let e = relay.transact(&command(0x1001), Data::None);
        assert!(matches!(e, Err(Error::LostPlace)));
        relay.reset().unwrap();
        assert!(relay.transact(&command(0x1001), Data::None).is_ok());
    }

    /// A gate that a stuck call waits at.
    #[derive(Clone, Default)]
    struct Gate(Arc<(Mutex<bool>, Condvar)>);

    impl Gate {
        fn open(&self) {
            *self.0.0.lock().unwrap() = true;
            self.0.1.notify_all();
        }
        fn pass(&self) {
            let shut = self.0.0.lock().unwrap();
            drop(self.0.1.wait_while(shut, |open| !*open).unwrap());
        }
    }

    /// A driver whose plain commands never return by themselves.
    struct Stuck(Gate);

    impl Driver for Stuck {
        type Context = ();

        fn plain(&mut self, _: u16, _: &Params) -> Result<Response> {
            self.0.pass();
            Err(Error::Timeout)
        }
        fn begin_read(&mut self, _: u16, _: &Params) -> Result<Begun<()>> {
            Ok(Begun::Answered(answer(0x2005)))
        }
        fn begin_write(&mut self, _: u16, _: &Params, _: u64) -> Result<Begun<()>> {
            Err(Error::Stalled)
        }
        fn read(&mut self, _: &(), _: usize) -> Result<Vec<u8>> {
            Err(Error::Stalled)
        }
        fn write(&mut self, _: &(), _: &[u8]) -> Result<usize> {
            Err(Error::Stalled)
        }
        fn end(&mut self, _: &()) -> Result<Response> {
            Err(Error::Stalled)
        }
        fn listed(&mut self) -> Result<Vec<u16>> {
            Err(Error::Stalled)
        }
        fn reopen(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_silent_camera_is_canceled_and_can_be_asked_again() {
        let gate = Gate::default();
        let (stuck, cancel) = (gate.clone(), gate);
        let open = move || {
            let cancel: Cancel = Box::new(move || cancel.open());
            Ok((Stuck(stuck), cancel))
        };
        let mut relay = Relay::with(SHORT, open).unwrap();
        let e = relay.transact(&command(0x100E), Data::None);
        assert!(matches!(e, Err(Error::Timeout)), "{e:?}");
        let mut got = Vec::new();
        let r = relay.transact(&command(0x1001), into(&mut got)).unwrap();
        assert_eq!(r.code, 0x2005);
    }

    #[test]
    fn a_call_that_will_not_end_does_not_hold_the_caller() {
        let gate = Gate::default();
        let stuck = gate.clone();
        let open = move || Ok((Stuck(stuck), Box::new(|| {}) as Cancel));
        let mut relay = Relay::with(SHORT, open).unwrap();
        let began = Instant::now();
        for _ in 0..2 {
            let e = relay.transact(&command(0x100E), Data::None);
            assert!(matches!(e, Err(Error::Hung)), "{e:?}");
        }
        drop(relay);
        assert!(began.elapsed() < Duration::from_secs(10));
        // Let the thread go.
        gate.open();
    }

    #[test]
    fn a_camera_that_does_not_open_says_why() {
        let e = Relay::start::<Stuck>(|| Err(Error::Permission));
        assert!(matches!(e, Err(Error::Permission)));
        let gate = Gate::default();
        let slow = gate.clone();
        let e = Relay::with::<Stuck>(SHORT, move || {
            slow.pass();
            Err(Error::Busy)
        });
        assert!(matches!(e, Err(Error::Timeout)));
        gate.open();
    }
}
