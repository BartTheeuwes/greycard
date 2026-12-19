//! One thread at a time on ONNX Runtime's WebGPU device. Every WebGPU
//! session in the process shares one context, made once: its device,
//! its buffer cache ([`super::Provider::dispatch`]), and the command
//! encoder a run records into. ort makes a session's run `&mut` because
//! ONNX Runtime's run is not thread safe (ort's `Session` docs, rc.13),
//! and says nothing of two sessions on one shared context; we take it
//! that they are not safe either. A Mac crashed in Dawn
//! (`EncodingContext::ValidateCanEncodeOn` under `SetPipeline`) while
//! the worker ran the remove's VAE encoder and the `remove-prepare`
//! thread, opening the UNet ahead, was destroying a buffer in the same
//! context.
//!
//! So a WebGPU session is built, warmed, run, and dropped only in its
//! turn on [`DEVICE`], a lock a thread may take again while it holds
//! it, in the order the turns were asked for. A model on another
//! provider never waits for it. Nothing is done
//! under a turn but ONNX Runtime's own work and a warm-up's run, so it
//! is the innermost lock: a thread holding it never waits on another
//! lock of ours.

use std::mem::ManuallyDrop;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use ort::session::{SessionInputs, SessionOutputs};

use super::Provider;

/// A wait for the device longer than this is logged.
const WAIT_LOGGED: Duration = Duration::from_millis(100);

/// Who has the device, how many times over, and whose turn is next:
/// turns are taken in the order they were asked for, so a thread that
/// runs a model tile after tile does not starve one waiting to open
/// another.
struct Holder {
    thread: Option<ThreadId>,
    depth: usize,
    /// The ticket the next to ask is given.
    next: u64,
    /// The ticket whose turn it is.
    serving: u64,
}

/// A lock taken in turns, in order, and again by the thread that has
/// it.
pub(crate) struct Gate {
    holder: Mutex<Holder>,
    free: Condvar,
}

/// A turn on a [`Gate`], given back when dropped.
#[must_use = "the turn ends when this is dropped"]
pub(crate) struct Turn<'a> {
    gate: &'a Gate,
}

impl Gate {
    pub(crate) const fn new() -> Self {
        Self {
            holder: Mutex::new(Holder {
                thread: None,
                depth: 0,
                next: 0,
                serving: 0,
            }),
            free: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Holder> {
        self.holder.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A turn, once no other thread has one; at once when this thread
    /// has one already.
    pub(crate) fn enter(&self) -> Turn<'_> {
        let me = std::thread::current().id();
        let mut holder = self.lock();
        if holder.thread == Some(me) {
            holder.depth += 1;
            return Turn { gate: self };
        }
        let ticket = holder.next;
        holder.next += 1;
        let mut waited = None;
        while holder.serving != ticket {
            waited.get_or_insert_with(Instant::now);
            holder = self.free.wait(holder).unwrap_or_else(|e| e.into_inner());
        }
        holder.thread = Some(me);
        holder.depth = 1;
        drop(holder);
        if let Some(t) = waited
            && t.elapsed() >= WAIT_LOGGED
        {
            log::debug!(
                "WebGPU: waited {:.2}s for another thread's model on the device",
                t.elapsed().as_secs_f64()
            );
        }
        Turn { gate: self }
    }

    /// Whether a thread has a turn now.
    #[cfg(test)]
    fn taken(&self) -> bool {
        self.lock().thread.is_some()
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut holder = self.gate.lock();
        holder.depth -= 1;
        if holder.depth == 0 {
            holder.thread = None;
            holder.serving += 1;
            drop(holder);
            self.gate.free.notify_all();
        }
    }
}

/// ONNX Runtime's WebGPU device, the one a process has.
static DEVICE: Gate = Gate::new();

/// A turn on the device for work on `provider`: `None` but on WebGPU.
pub(crate) fn turn(provider: Provider) -> Option<Turn<'static>> {
    (provider == Provider::WebGpu).then(|| DEVICE.enter())
}

/// A session whose runs and drop take their turn on the device when it
/// is on WebGPU ([`turn`]); read through it as the session itself.
pub struct Gated<S = ort::session::Session> {
    session: ManuallyDrop<S>,
    provider: Provider,
}

impl<S> Gated<S> {
    /// `open`'s session on `provider`, opened in its turn.
    pub(crate) fn open<E>(
        provider: Provider,
        open: impl FnOnce() -> Result<S, E>,
    ) -> Result<Self, E> {
        let _turn = turn(provider);
        Ok(Self {
            session: ManuallyDrop::new(open()?),
            provider,
        })
    }

    /// `f` on the session, in its turn.
    pub fn with<'a, T>(&'a mut self, f: impl FnOnce(&'a mut S) -> T) -> T {
        let _turn = turn(self.provider);
        f(&mut self.session)
    }
}

impl Gated {
    /// [`ort::session::Session::run`], in its turn. The outputs are on
    /// the CPU: dropping them later does not touch the device.
    pub fn run<'s, 'i, 'v: 'i, const N: usize>(
        &'s mut self,
        inputs: impl Into<SessionInputs<'i, 'v, N>>,
    ) -> ort::Result<SessionOutputs<'s>> {
        self.with(|s| s.run(inputs))
    }
}

impl<S> std::ops::Deref for Gated<S> {
    type Target = S;
    fn deref(&self) -> &S {
        &self.session
    }
}

impl<S> Drop for Gated<S> {
    fn drop(&mut self) {
        let _turn = turn(self.provider);
        // SAFETY: dropped once, here, and never read after.
        unsafe { ManuallyDrop::drop(&mut self.session) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    /// What the fake device saw: how many were inside it at once at
    /// most, and how many times one began beside another.
    #[derive(Default)]
    struct Device {
        inside: AtomicUsize,
        most: AtomicUsize,
        overlaps: AtomicUsize,
    }

    impl Device {
        /// A piece of work on the device, long enough that two threads
        /// left to themselves land inside it together.
        fn work(&self) {
            let now = self.inside.fetch_add(1, Ordering::SeqCst) + 1;
            if now > 1 {
                self.overlaps.fetch_add(1, Ordering::SeqCst);
            }
            self.most.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_micros(200));
            self.inside.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// A session that works the device when it is made, run, and
    /// dropped, as a WebGPU session uploads, encodes, and frees.
    struct Fake(Arc<Device>);

    impl Fake {
        fn new(device: &Arc<Device>) -> Self {
            device.work();
            Fake(device.clone())
        }
        fn run(&mut self) {
            self.0.work();
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.0.work();
        }
    }

    /// The crash's pair: one thread opens and drops sessions (the UNet
    /// opened ahead, one let go) while another runs its own (the
    /// removal's encoder). On WebGPU neither's work on the device ever
    /// begins inside the other's.
    #[test]
    fn opens_drops_and_runs_on_webgpu_never_overlap() {
        let device = Arc::new(Device::default());
        let stop = Arc::new(AtomicBool::new(false));
        let opener = {
            let (device, stop) = (device.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut opened = 0;
                while !stop.load(Ordering::SeqCst) || opened < 50 {
                    let s = Gated::open(Provider::WebGpu, || Ok::<_, ()>(Fake::new(&device)));
                    drop(s);
                    opened += 1;
                }
            })
        };
        let mut running = Gated::open(Provider::WebGpu, || Ok::<_, ()>(Fake::new(&device)))
            .expect("a fake opens");
        for _ in 0..200 {
            running.with(Fake::run);
        }
        stop.store(true, Ordering::SeqCst);
        opener.join().unwrap();
        drop(running);
        assert_eq!(device.overlaps.load(Ordering::SeqCst), 0);
        assert_eq!(device.most.load(Ordering::SeqCst), 1);
    }

    /// The same on the CPU takes no turn: a CPU session runs while a
    /// WebGPU one has the device, and a WebGPU one waits for it.
    #[test]
    fn only_webgpu_waits_for_the_device() {
        let device = Arc::new(Device::default());
        let held = DEVICE.enter();
        let (said, heard) = mpsc::channel();
        let other = {
            let device = device.clone();
            std::thread::spawn(move || {
                let mut cpu = Gated::open(Provider::Cpu, || Ok::<_, ()>(Fake::new(&device)))
                    .expect("a fake opens");
                cpu.with(Fake::run);
                drop(cpu);
                said.send("cpu").unwrap();
                let gpu = Gated::open(Provider::WebGpu, || Ok::<_, ()>(Fake::new(&device)));
                said.send("webgpu").unwrap();
                drop(gpu);
            })
        };
        assert_eq!(heard.recv_timeout(Duration::from_secs(10)), Ok("cpu"));
        assert!(
            heard.recv_timeout(Duration::from_millis(200)).is_err(),
            "a WebGPU open went ahead while another thread had the device"
        );
        drop(held);
        assert_eq!(heard.recv_timeout(Duration::from_secs(10)), Ok("webgpu"));
        other.join().unwrap();
    }

    /// A thread with a turn takes it again without waiting on itself,
    /// and the device is free only once the outer turn ends.
    #[test]
    fn a_turn_is_taken_again_by_its_own_thread() {
        let gate = Gate::new();
        let outer = gate.enter();
        let inner = gate.enter();
        drop(inner);
        assert!(gate.taken());
        drop(outer);
        assert!(!gate.taken());
    }

    /// Turns go in the order asked: a thread that gives its turn back
    /// and asks again goes after the one already waiting, as a
    /// denoiser's tiles do beside a model waiting to open.
    #[test]
    fn turns_go_in_the_order_asked() {
        let gate = Gate::new();
        let order = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            let first = gate.enter();
            s.spawn(|| {
                let _turn = gate.enter();
                order.lock().unwrap().push("waiting");
            });
            while gate.lock().next < 2 {
                std::thread::yield_now();
            }
            drop(first);
            let _turn = gate.enter();
            order.lock().unwrap().push("again");
        });
        assert_eq!(*order.lock().unwrap(), ["waiting", "again"]);
    }

    /// A failed open holds nothing and gives the turn back.
    #[test]
    fn a_failed_open_gives_its_turn_back() {
        let failed = Gated::<Fake>::open(Provider::WebGpu, || Err("no"));
        assert!(failed.is_err());
        let (said, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let _turn = turn(Provider::WebGpu);
            said.send(()).unwrap();
        });
        assert!(heard.recv_timeout(Duration::from_secs(10)).is_ok());
    }
}
