//! What the shelf lets go of on a step, freed on a thread of its own.
//!
//! Freeing a picture the size of a base is not free: the allocator
//! hands a block that large back to the system, and at 45 MP a learned
//! pair or a frame takes tens of milliseconds to free on the worker,
//! inside the step that lets it go. The thread takes that off the
//! worker's path. What it is handed stays held until it is freed, a
//! little after the step.

use std::sync::mpsc::{Sender, channel};

/// Frees what it is given on its own thread, or here when it has none:
/// one could not be made, or the shelf was made in a test.
pub(super) struct LetGo<T> {
    to: Option<Sender<T>>,
    /// What a test's shelf let go, kept to be looked at.
    #[cfg(test)]
    kept: Option<std::sync::Arc<std::sync::Mutex<Vec<T>>>>,
}

impl<T: Send + 'static> LetGo<T> {
    /// A thread of its own, which ends once the last of what it was
    /// given is freed after this is dropped.
    pub(super) fn spawn() -> Self {
        let (to, from) = channel::<T>();
        let spawned = std::thread::Builder::new()
            .name("greycard let go".into())
            .spawn(move || from.into_iter().for_each(drop));
        match spawned {
            Ok(_) => Self {
                to: Some(to),
                #[cfg(test)]
                kept: None,
            },
            Err(e) => {
                tracing::info!("no thread to let the shelf's frames go on, freed in place: {e}");
                Self::here()
            }
        }
    }

    /// Frees in place, on the caller's thread.
    pub(super) fn here() -> Self {
        Self {
            to: None,
            #[cfg(test)]
            kept: None,
        }
    }

    /// Keeps what it is given, for a test to look at.
    #[cfg(test)]
    pub(super) fn keeping() -> (Self, std::sync::Arc<std::sync::Mutex<Vec<T>>>) {
        let kept = std::sync::Arc::default();
        let let_go = Self {
            to: None,
            kept: Some(std::sync::Arc::clone(&kept)),
        };
        (let_go, kept)
    }

    /// Free `gone` on the thread, or here when there is none.
    pub(super) fn give(&self, gone: T) {
        #[cfg(test)]
        if let Some(kept) = &self.kept {
            kept.lock().expect("kept by a test").push(gone);
            return;
        }
        if let Some(to) = &self.to {
            // A thread that has ended hands `gone` back in the error,
            // which frees it here.
            let _ = to.send(gone);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Says on drop the name of the thread it was dropped on.
    struct Tattle(Sender<Option<String>>);

    impl Drop for Tattle {
        fn drop(&mut self) {
            let _ = self
                .0
                .send(std::thread::current().name().map(str::to_owned));
        }
    }

    #[test]
    fn what_is_given_is_freed_on_the_let_go_thread() {
        let (said, heard) = channel();
        let let_go = LetGo::spawn();
        let_go.give(Tattle(said.clone()));
        let on = heard
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("freed");
        assert_eq!(on.as_deref(), Some("greycard let go"));
        // Freed in place without a thread.
        LetGo::here().give(Tattle(said));
        let on = heard.try_recv().expect("freed at once");
        assert_eq!(on, std::thread::current().name().map(str::to_owned));
    }
}
