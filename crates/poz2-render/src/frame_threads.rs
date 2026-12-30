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
//!
//! The game's own systems, the `Update` schedule, do not use the pool at all. Of nearly 500 of
//! them only a few run longer than it takes to hand one to another core, so running them one
//! after another on the main thread is quicker than sharing them out. Measured on the Port of
//! Hamburg at Low, median fps:
//!
//! | | shared out | one at a time |
//! |---|---|---|
//! | 24 threads, a young match | 161 | 181 |
//! | 4 threads, a young match | 132 | 155 |
//! | 24 threads, 51 squads | 79 | 95 |
//! | 4 threads, 51 squads | 83 | 91 |
//!
//! What a match reads ahead of time goes to threads that give way to all of these
//! ([`in_spare_time`]): on four threads a reader of equal rank took a core from every frame for
//! half a minute, and the slowest frames were as slow as before all the rest was made quicker.

use bevy::app::{TaskPoolOptions, TaskPoolPlugin};
use bevy::ecs::schedule::SingleThreadedExecutor;
use bevy::prelude::{App, Update};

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

/// Runs the `Update` systems in a row on the main thread; every other schedule stays shared out.
pub(crate) fn one_system_at_a_time(app: &mut App) {
    app.edit_schedule(Update, |schedule| {
        schedule.set_executor(SingleThreadedExecutor::new());
    });
}

/// Does `work` on a thread of its own that gets what the threads of the frame leave over. It must
/// not hold anything a frame may wait for, such as a lock of the graphics card. `false` when the
/// system has no thread to give, and nothing is done.
pub(crate) fn in_spare_time(work: impl FnOnce() + Send + 'static) -> bool {
    let run = move || {
        give_way();
        work();
    };
    std::thread::Builder::new().name("spare time".into()).spawn(run).is_ok()
}

/// Lets every other thread go before this one, for good: Linux lets nobody take it back.
fn give_way() {
    #[cfg(target_os = "linux")]
    {
        const PRIO_PROCESS: i32 = 0; // data-driven-ok: a constant of the system
        const LAST: i32 = 19; // data-driven-ok: the lowest rank Linux has
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, prio: i32) -> i32;
        }
        // SAFETY: takes plain numbers. On Linux "process 0" is the calling thread alone. A refusal
        // leaves its rank as it was. (`SCHED_IDLE`, which gives way still sooner, cost the slowest
        // frames more than this.)
        unsafe { setpriority(PRIO_PROCESS, 0, LAST) };
    }
    #[cfg(windows)]
    {
        const THREAD_PRIORITY_LOWEST: i32 = -2; // data-driven-ok: a constant of the system
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut core::ffi::c_void;
            fn SetThreadPriority(thread: *mut core::ffi::c_void, priority: i32) -> i32;
        }
        // SAFETY: the handle of the own thread is always valid and needs no closing. A refusal
        // leaves its rank as it was.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn work_for_spare_time_gives_way_and_nobody_else_does() {
        // The 19th field of the line. The name before the third may hold spaces.
        let rank = || {
            let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
            stat.rsplit_once(')').unwrap().1.split_whitespace().nth(19 - 3).unwrap().parse::<i32>().unwrap()
        };
        let before = rank();
        let (tell, told) = std::sync::mpsc::channel();
        assert!(in_spare_time(move || tell.send(rank()).unwrap()));
        assert_eq!(told.recv().unwrap(), 19);
        assert_eq!(rank(), before);
    }

    #[test]
    fn the_games_own_systems_run_on_the_main_thread() {
        use bevy::prelude::*;
        #[derive(Resource, Default)]
        struct Ran(Vec<std::thread::ThreadId>);
        let mut app = App::new();
        app.add_plugins(plugin()).init_resource::<Ran>();
        for _ in 0..20 {
            app.add_systems(Update, |mut ran: ResMut<Ran>| ran.0.push(std::thread::current().id()));
        }
        one_system_at_a_time(&mut app);
        app.update();
        let ran = &app.world().resource::<Ran>().0;
        assert_eq!(ran.len(), 20);
        assert!(ran.iter().all(|id| *id == std::thread::current().id()));
    }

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
