//! How many threads work on a frame.
//!
//! Bevy hands its systems to a pool as wide as the processor: 16 workers on a 24-thread chip.
//! A frame here is several hundred systems that nearly all finish in a few microseconds, so a
//! wide pool spends the frame waking sleeping cores and passing each system's data between
//! them, and no core is busy long enough to reach its speed. Measured on Langres
//! (`--fps-bench`, eight fast and eight slow cores, the same at 1080p and 4K):
//!
//! | workers | 16 (Bevy) | 8 | 6 | 4 | 3 | 2 | 1 |
//! |---|---|---|---|---|---|---|---|
//! | mean fps | 48-68 | 57-83 | 92-94 | 112-132 | 148-161 | 156-160 | 125-131 |
//!
//! The main thread and the render thread work beside the pool. Loading runs in Bevy's other
//! two pools (files, and long jobs), which stay as they were.

use bevy::core::{TaskPoolOptions, TaskPoolPlugin};

/// The most workers that share a frame's systems with the main thread.
const FRAME_WORKERS: usize = 2;

pub(crate) fn plugin() -> TaskPoolPlugin {
    TaskPoolPlugin { task_pool_options: options() }
}

fn options() -> TaskPoolOptions {
    let mut options = TaskPoolOptions::default();
    options.compute.max_threads = FRAME_WORKERS;
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_keeps_to_a_few_workers_and_loading_keeps_its_own() {
        let (ours, bevys) = (options(), TaskPoolOptions::default());
        assert_eq!(ours.compute.max_threads, FRAME_WORKERS);
        assert!(ours.compute.min_threads >= 1);
        assert_eq!(ours.io.max_threads, bevys.io.max_threads);
        assert_eq!(ours.async_compute.max_threads, bevys.async_compute.max_threads);
        assert_eq!(ours.max_total_threads, bevys.max_total_threads, "a cap here would starve loading");
    }
}
