//! What the client may keep in memory, what it uses, and giving back what a load leaves over.
//!
//! The target is a machine with 16 GB of memory and an 8 GB card that also runs a browser and a
//! voice chat. `poz2.log` says what is used after each step of a load, so that a report from a
//! player's machine shows where the memory went.

use bevy::prelude::*;

use crate::TerrainSurface;

const MIB: u64 = 1 << 20;

/// Frames from a new map to the clean-up: by then Bevy has copied the last meshes and pictures
/// of it to the card.
const SETTLED_AFTER: u32 = 20;

/// Memory of this process in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MemoryUse {
    /// In memory now.
    pub now: u64,
    /// The most there ever was.
    pub peak: u64,
}

impl MemoryUse {
    /// `None` where the system does not say.
    #[cfg(target_os = "linux")]
    pub fn read() -> Option<Self> {
        Self::from_status(&std::fs::read_to_string("/proc/self/status").ok()?)
    }

    #[cfg(windows)]
    pub fn read() -> Option<Self> {
        /// `PROCESS_MEMORY_COUNTERS`.
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            size: u32,
            page_faults: u32,
            peak_working_set: usize,
            working_set: usize,
            quotas: [usize; 4],
            pagefile: usize,
            peak_pagefile: usize,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
            fn K32GetProcessMemoryInfo(process: *mut core::ffi::c_void, counters: *mut Counters, size: u32) -> i32;
        }
        let size = size_of::<Counters>() as u32;
        let mut counters = Counters { size, ..Default::default() };
        // SAFETY: the struct is laid out as Windows documents it and says its own size; the
        // handle of the own process is always valid and needs no closing.
        let read = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
        // The pagefile numbers are the private memory: Windows moves pages out of the working
        // set as it likes, and it is this number that runs a machine out of memory.
        (read != 0).then_some(Self { now: counters.pagefile as u64, peak: counters.peak_pagefile as u64 })
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    pub fn read() -> Option<Self> {
        None
    }

    /// The numbers of a `/proc/<pid>/status`.
    #[cfg(any(target_os = "linux", test))]
    fn from_status(status: &str) -> Option<Self> {
        let kib = |name: &str| -> Option<u64> {
            let line = status.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?;
            line.trim().strip_suffix("kB")?.trim().parse().ok()
        };
        Some(Self { now: kib("VmRSS")? * 1024, peak: kib("VmHWM")? * 1024 })
    }
}

/// Writes what is in use after `step` to the log.
pub(crate) fn note(step: &str) {
    if let Some(m) = MemoryUse::read() {
        slog!("Memory after {step}: {} MiB (peak {} MiB).", m.now / MIB, m.peak / MIB);
    }
}

/// Gives memory that was freed back to the system. The allocator of Linux keeps what threads
/// and small pieces took, after a load more than a gigabyte; the one of Windows returns it by
/// itself.
pub(crate) fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: may be called at any time from any thread; it touches only free memory.
        unsafe { malloc_trim(0) };
    }
}

pub(crate) struct MemoryBudgetPlugin;

impl Plugin for MemoryBudgetPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Last, clean_up_after_load);
    }
}

/// Once a new map has settled on the card, or the last one is gone from it, gives back what is
/// left over.
fn clean_up_after_load(
    new: Query<(), Added<TerrainSurface>>,
    ground: Query<(), With<TerrainSurface>>,
    mut gone: RemovedComponents<TerrainSurface>,
    card: Option<Res<bevy::render::renderer::RenderDevice>>,
    mut frames: Local<Option<u32>>,
) {
    if !new.is_empty() || gone.read().count() > 0 {
        *frames = Some(0);
    }
    let Some(n) = frames.as_mut() else { return };
    *n += 1;
    if *n > SETTLED_AFTER {
        *frames = None;
        give_back();
        note(if ground.is_empty() { "the battlefield was left" } else { "the map settled" });
        if let Some(used) = card.as_deref().and_then(crate::card_ledger::CardUse::read) {
            slog!("On the graphics card: {}.", used.summary(12));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_of_a_status_file_are_read() {
        let status = "Name:\tpoz2-client\nVmPeak:\t 9000 kB\nVmHWM:\t  2048 kB\nVmRSS:\t  1024 kB\nThreads:\t4\n";
        assert_eq!(MemoryUse::from_status(status), Some(MemoryUse { now: 1 << 20, peak: 2 << 20 }));
        assert_eq!(MemoryUse::from_status("Name:\tx\n"), None);
    }
}
