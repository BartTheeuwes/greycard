//! A count of the looks, profiles, and folders of them this thread has
//! gone to the disk for: what a test asks to know that a step of the
//! window's made none on the window's thread, where a share that hangs
//! would hold it. A count, not a clock.

use std::cell::Cell;

thread_local! {
    static TOUCHES: Cell<usize> = const { Cell::new(0) };
}

/// A walk, a stat, a read, or a hash is about to be made on this thread.
pub fn touched() {
    TOUCHES.with(|t| t.set(t.get() + 1));
}

/// How many of them this thread has made.
pub fn touches_here() -> usize {
    TOUCHES.with(Cell::get)
}
