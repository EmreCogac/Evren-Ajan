//! What this program needs to hand work to a copy of itself: a runner that
//! kills a child which misbehaves, and a memory limit the child sets on
//! itself.

#![forbid(unsafe_code)]

use std::alloc::System;

use cap::Cap;

pub mod runner;

/// Every program that links this crate counts its memory here. There is no
/// limit until [`limit_memory`] sets one.
#[global_allocator]
static HEAP: Cap<System> = Cap::new(System, usize::MAX);

/// Ends this process as soon as it would hold more than `bytes` of heap. For a
/// child only: the refused allocation aborts the program.
///
/// `false` when more than that is held already, so no limit was set.
#[must_use]
pub fn limit_memory(bytes: usize) -> bool {
    HEAP.set_limit(bytes).is_ok()
}
