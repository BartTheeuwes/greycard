//! What the editor holds of the machine's memory, let go before a merge
//! is refused for want of it. A merge made in the window runs beside the
//! worker's shelf of frames left, the open frame's learned pair, and the
//! models' sessions, all of which count as memory in use and all of
//! which can be made again. Which go, and in what order, is the
//! worker's to say ([`crate::worker::MergeMemory`]).

use std::sync::Arc;

/// What holds memory a merge may ask back.
pub trait Holder: Send + Sync {
    /// The bytes the system could give now ([`super::Options::memory`]
    /// comes before it).
    fn available(&self) -> Option<u64> {
        greycard_ai::ram::measured_available()
    }

    /// Let go of what can be made again until `needs` bytes are
    /// available or nothing is left to go, in the memory policy's order.
    /// Returns once what goes has gone. What is let go stays so while
    /// this lives.
    fn let_go(&self, needs: u64);
}

/// The window's side of one merge ([`Holder`]). Dropped with the
/// merge's options, after which the editor may hold again what it let
/// go.
#[derive(Clone)]
pub struct Editor(pub Arc<dyn Holder>);

impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Editor")
    }
}

/// What the system can give a merge that `needs` so many bytes in all:
/// `memory` where it is given, or as read; and where that is short, as
/// read again once the `editor` has let go of what it can. Nothing goes
/// for a merge that fits, nor where the system does not say.
pub(super) fn available(needs: u64, memory: Option<u64>, editor: Option<&Editor>) -> Option<u64> {
    let Some(Editor(editor)) = editor else {
        return memory.or_else(greycard_ai::ram::measured_available);
    };
    let read = || memory.or_else(|| editor.available());
    let free = read()?;
    if free >= needs {
        return Some(free);
    }
    editor.let_go(needs);
    let now = read();
    log::info!(
        "merge: {} MiB wanted in all and {} available: the editor asked to let go, {} available \
         now",
        needs >> 20,
        free >> 20,
        now.map_or("an unknown amount".into(), |n| format!("{} MiB", n >> 20))
    );
    now
}

/// An editor whose system gives each of `free` in turn, one more at each
/// let-go, and which notes what was needed at each.
#[cfg(test)]
pub(super) struct Gives {
    pub free: Vec<u64>,
    pub asked: std::sync::Mutex<Vec<u64>>,
}

#[cfg(test)]
impl Gives {
    pub fn new(free: &[u64]) -> Arc<Self> {
        Arc::new(Self {
            free: free.to_vec(),
            asked: Default::default(),
        })
    }
}

#[cfg(test)]
impl Holder for Gives {
    fn available(&self) -> Option<u64> {
        let at = self.asked.lock().unwrap().len();
        Some(self.free[at.min(self.free.len() - 1)])
    }

    fn let_go(&self, needs: u64) {
        self.asked.lock().unwrap().push(needs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Answers `free` in turn, the last one on, and notes what is asked.
    struct Says {
        free: Mutex<Vec<Option<u64>>>,
        asked: Mutex<Vec<u64>>,
    }

    impl Holder for Says {
        fn available(&self) -> Option<u64> {
            let mut free = self.free.lock().unwrap();
            if free.len() > 1 {
                free.remove(0)
            } else {
                free[0]
            }
        }

        fn let_go(&self, needs: u64) {
            self.asked.lock().unwrap().push(needs);
        }
    }

    /// The editor is asked only where the merge is short, once, for the
    /// whole of what it needs; what is read after is the answer, short or
    /// not. A figure given stands, and one not to be had asks nothing.
    #[test]
    fn the_editor_is_asked_only_where_a_merge_is_short() {
        let ask = |free: &[Option<u64>], memory: Option<u64>| {
            let says = Arc::new(Says {
                free: Mutex::new(free.to_vec()),
                asked: Mutex::default(),
            });
            let got = available(10, memory, Some(&Editor(says.clone())));
            let asked = says.asked.lock().unwrap().clone();
            (got, asked)
        };
        assert_eq!(ask(&[Some(10)], None), (Some(10), vec![]));
        assert_eq!(ask(&[Some(9), Some(12)], None), (Some(12), vec![10]));
        assert_eq!(ask(&[Some(3), Some(8)], None), (Some(8), vec![10]));
        assert_eq!(ask(&[None], None), (None, vec![]));
        assert_eq!(ask(&[Some(99)], Some(4)), (Some(4), vec![10]));
        assert_eq!(available(10, Some(4), None), Some(4));
    }
}
