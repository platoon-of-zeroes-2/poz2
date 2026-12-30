//! What the graphics memory is spent on, by the names things were made with.
//!
//! A card that runs out of memory does not fail: the driver moves what does not fit into system
//! memory and every frame fetches it from there, so a match crawls for no visible reason. This
//! adds up what the renderer holds, for the log after each map and for `--fps-bench`.

use std::collections::BTreeMap;

use bevy::render::renderer::RenderDevice;

const MIB: f64 = 1024.0 * 1024.0;

/// What nobody gave a name.
const UNNAMED: &str = "(unnamed)";

/// The memory the renderer has on the card.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct CardUse {
    /// Taken from the driver, with what lies free inside it.
    pub reserved: u64,
    /// In use.
    pub used: u64,
    /// `(name, bytes, how many)`, the biggest first.
    pub by_name: Vec<(String, u64, usize)>,
}

impl CardUse {
    /// `None` where the graphics API keeps no such list.
    pub fn read(device: &RenderDevice) -> Option<Self> {
        let report = device.wgpu_device().generate_allocator_report()?;
        let pieces = report.allocations.iter().map(|a| (a.name.as_str(), a.size));
        Some(Self { reserved: report.total_reserved_bytes, used: report.total_allocated_bytes, by_name: add_up(pieces) })
    }

    /// Bytes of everything whose name begins with `prefix`.
    #[cfg(test)]
    pub fn of(&self, prefix: &str) -> u64 {
        self.by_name.iter().filter(|(name, ..)| name.starts_with(prefix)).map(|(_, bytes, _)| bytes).sum()
    }

    /// One line: all of it, then the `most` biggest names.
    pub fn summary(&self, most: usize) -> String {
        let mib = |bytes: u64| bytes as f64 / MIB;
        let names: Vec<String> =
            self.by_name.iter().take(most).map(|(name, bytes, n)| format!("{name} {:.1} ({n})", mib(*bytes))).collect();
        format!("{:.0} MiB used of {:.0} MiB reserved; MiB by name: {}", mib(self.used), mib(self.reserved), names.join(", "))
    }
}

/// Sizes by name. A number in a name (`mesh slab 12`) tells pieces of one kind apart, not kinds.
fn add_up<'a>(pieces: impl Iterator<Item = (&'a str, u64)>) -> Vec<(String, u64, usize)> {
    let mut sums: BTreeMap<String, (u64, usize)> = BTreeMap::new();
    for (name, bytes) in pieces {
        let name: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
        let name = if name.trim().is_empty() { UNNAMED.to_string() } else { name.trim().to_string() };
        let sum = sums.entry(name).or_default();
        *sum = (sum.0 + bytes, sum.1 + 1);
    }
    let mut sums: Vec<_> = sums.into_iter().map(|(name, (bytes, n))| (name, bytes, n)).collect();
    sums.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    sums
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_of_one_kind_are_added_up_and_the_biggest_comes_first() {
        let pieces = [("slab 1", 10), ("", 7), ("terrain", 25), ("slab 2", 20), ("  ", 1)];
        let sums = add_up(pieces.into_iter());
        assert_eq!(sums, [("slab".into(), 30, 2), ("terrain".into(), 25, 1), (UNNAMED.into(), 8, 2)]);
        let mib = |n: u64| n << 20;
        let all = CardUse { reserved: mib(64), used: mib(58), by_name: add_up([("a 1", mib(50)), ("b", mib(8))].into_iter()) };
        assert_eq!(all.summary(1), "58 MiB used of 64 MiB reserved; MiB by name: a 50.0 (1)");
        assert_eq!(all.of("b"), mib(8));
    }
}
