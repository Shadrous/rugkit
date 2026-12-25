// Copyright 2026 the rugkit contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Feedback-driven sizing of the bump-allocated buffers (rugkit patch).
//!
//! Upstream Vello allocates fixed capacities for its bump-allocated scratch buffers, about
//! 165 MB whatever the scene. Here every render downloads the GPU's bump counters (36 bytes),
//! which report how much of each buffer the frame actually needed even when it overflowed.
//! The counters are read without blocking a frame or two later:
//!
//! - usage above 3/4 of a capacity grows it to twice the usage (next power of two), so steady
//!   scenes and gradual growth never overflow;
//! - an overflow (the GPU skips that frame's fine pass, so the target keeps the previous
//!   frame) grows the capacity the same way and asks the caller to re-render, checked;
//! - a checked render waits for its counters and retries until the frame fits;
//! - [`BumpController::shrink`] fits the capacities to the peak since the last shrink.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use vello_encoding::{BumpAllocators, BumpCapacity};
use wgpu::{Buffer, Device};

/// The smallest capacities ever used (about 1 MB in all).
pub(crate) const MIN_CAPACITY: BumpCapacity = BumpCapacity {
    lines: 1 << 14,
    bin_data: 1 << 14,
    tiles: 1 << 14,
    seg_counts: 1 << 14,
    blend_spill: 1 << 12,
    ptcl: 1 << 14,
};

const MAP_PENDING: u8 = 0;
const MAP_OK: u8 = 1;
const MAP_ERR: u8 = 2;

/// Readbacks kept in flight before the oldest is dropped unread.
const MAX_PENDING: usize = 4;

struct Pending {
    buf: Buffer,
    state: Arc<AtomicU8>,
}

/// What the GPU needed, in elements, per bump buffer.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    pub lines: u32,
    pub bin_data: u32,
    pub tiles: u32,
    pub seg_counts: u32,
    pub blend_spill: u32,
    pub ptcl: u32,
}

impl Usage {
    fn from_bump(bump: &BumpAllocators) -> Self {
        Self {
            lines: bump.lines,
            bin_data: bump.binning,
            tiles: bump.tile,
            seg_counts: bump.seg_counts.max(bump.segments),
            blend_spill: bump.blend,
            // Coarse allocates in increments after the per-tile base; leave room for one more.
            ptcl: bump.ptcl.saturating_add(PTCL_INCREMENT),
        }
    }

    fn max(self, o: Self) -> Self {
        Self {
            lines: self.lines.max(o.lines),
            bin_data: self.bin_data.max(o.bin_data),
            tiles: self.tiles.max(o.tiles),
            seg_counts: self.seg_counts.max(o.seg_counts),
            blend_spill: self.blend_spill.max(o.blend_spill),
            ptcl: self.ptcl.max(o.ptcl),
        }
    }
}

/// `PTCL_INCREMENT` in the coarse shader.
const PTCL_INCREMENT: u32 = 256;

/// Fits the bump capacities to GPU feedback.
pub(crate) struct BumpController {
    pub capacity: BumpCapacity,
    /// Peak usage since the last shrink, or `None` without a frame since then.
    peak: Option<Usage>,
    pending: VecDeque<Pending>,
    /// An overflow was seen since the last call to `take_overflow`.
    overflowed: bool,
}

impl BumpController {
    pub fn new() -> Self {
        Self {
            capacity: MIN_CAPACITY,
            peak: None,
            pending: VecDeque::new(),
            overflowed: false,
        }
    }

    /// Starts mapping this frame's downloaded counters.
    pub fn track(&mut self, buf: Buffer) {
        let state = Arc::new(AtomicU8::new(MAP_PENDING));
        let flag = state.clone();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |res| {
            flag.store(
                if res.is_ok() { MAP_OK } else { MAP_ERR },
                Ordering::Release,
            );
        });
        self.pending.push_back(Pending { buf, state });
        if self.pending.len() > MAX_PENDING {
            // The GPU is far behind; drop the oldest readback (its buffer is still mapping,
            // so it can't be reused).
            self.pending.pop_front();
        }
    }

    /// Reads every finished readback, oldest first, and returns their buffers for reuse.
    /// Returns whether any of them overflowed.
    pub fn collect(&mut self, recycled: &mut Vec<Buffer>) -> bool {
        let mut overflow = false;
        while let Some(front) = self.pending.front() {
            match front.state.load(Ordering::Acquire) {
                MAP_PENDING => break,
                MAP_OK => {
                    let p = self.pending.pop_front().expect("front exists");
                    let bump: Option<BumpAllocators> =
                        p.buf.slice(..).get_mapped_range().ok().map(|m| {
                            bytemuck::pod_read_unaligned(&m[..size_of::<BumpAllocators>()])
                        });
                    p.buf.unmap();
                    recycled.push(p.buf);
                    if let Some(bump) = bump {
                        overflow |= self.observe(&bump);
                    }
                }
                _ => {
                    self.pending.pop_front();
                }
            }
        }
        self.overflowed |= overflow;
        overflow
    }

    /// Waits for every readback in flight and reads it.
    pub fn settle(&mut self, device: &Device, recycled: &mut Vec<Buffer>) -> bool {
        if !self.pending.is_empty() {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        }
        self.collect(recycled)
    }

    /// Whether an overflow was seen since the last call; clears the flag.
    pub fn take_overflow(&mut self) -> bool {
        std::mem::take(&mut self.overflowed)
    }

    /// Updates capacities from one frame's counters. Returns whether that frame overflowed.
    fn observe(&mut self, bump: &BumpAllocators) -> bool {
        let used = Usage::from_bump(bump);
        log::trace!(
            "vello bump: failed={:#x} used={used:?} capacity={:?}",
            bump.failed,
            self.capacity
        );
        self.peak = Some(self.peak.map_or(used, |peak| peak.max(used)));
        let cap = &mut self.capacity;
        let failed = bump.failed != 0;
        let mut overflow = failed;
        let mut fit = |cap: &mut u32, used: u32| {
            if used > *cap {
                overflow = true;
            }
            if used.saturating_mul(4) > cap.saturating_mul(3) {
                *cap = grow_to(used, *cap);
            }
        };
        fit(&mut cap.lines, used.lines);
        fit(&mut cap.bin_data, used.bin_data);
        fit(&mut cap.tiles, used.tiles);
        fit(&mut cap.seg_counts, used.seg_counts);
        fit(&mut cap.blend_spill, used.blend_spill);
        fit(&mut cap.ptcl, used.ptcl);
        // A failing stage's own counter keeps counting past its capacity, so the growth above
        // covers it; later stages don't run and report nothing, and grow on a later try.
        // Coarse stops a tile at its first failed allocation, so its counters can fall short:
        // double its buffers when it failed without them showing an overflow.
        const COARSE: u32 = 0x10;
        if failed && bump.failed & COARSE != 0 {
            let double = |c: &mut u32| *c = c.saturating_mul(2).min(1 << 28);
            if used.ptcl <= cap.ptcl {
                double(&mut cap.ptcl);
            }
            if used.blend_spill <= cap.blend_spill {
                double(&mut cap.blend_spill);
            }
        }
        overflow
    }

    /// Fits capacities to twice the peak usage since the last shrink (never below the
    /// minimum), then starts a new peak window. Returns whether any capacity shrank. Without
    /// a frame since the last shrink the capacities still fit, and stay.
    pub fn shrink(&mut self) -> bool {
        let Some(peak) = self.peak.take() else {
            return false;
        };
        let before = self.capacity;
        let fit = |cap: &mut u32, used: u32, min: u32| {
            let target = grow_to(used, min).max(min);
            if target < *cap {
                *cap = target;
            }
        };
        let c = &mut self.capacity;
        fit(&mut c.lines, peak.lines, MIN_CAPACITY.lines);
        fit(&mut c.bin_data, peak.bin_data, MIN_CAPACITY.bin_data);
        fit(&mut c.tiles, peak.tiles, MIN_CAPACITY.tiles);
        fit(&mut c.seg_counts, peak.seg_counts, MIN_CAPACITY.seg_counts);
        fit(
            &mut c.blend_spill,
            peak.blend_spill,
            MIN_CAPACITY.blend_spill,
        );
        fit(&mut c.ptcl, peak.ptcl, MIN_CAPACITY.ptcl);
        self.capacity != before
    }
}

/// Twice `used`, rounded up to a power of two, and at least `floor`.
fn grow_to(used: u32, floor: u32) -> u32 {
    used.saturating_mul(2)
        .max(1)
        .checked_next_power_of_two()
        .unwrap_or(1 << 31)
        .max(floor)
        .min(1 << 28)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bump(lines: u32, failed: u32) -> BumpAllocators {
        BumpAllocators {
            failed,
            lines,
            ..Default::default()
        }
    }

    #[test]
    fn grows_before_overflow_and_after() {
        let mut c = BumpController::new();
        let start = c.capacity.lines;
        // Half full: no change.
        assert!(!c.observe(&bump(start / 2, 0)));
        assert_eq!(c.capacity.lines, start);
        // Over 3/4: grows ahead of an overflow.
        assert!(!c.observe(&bump(start - 1, 0)));
        assert_eq!(c.capacity.lines, start * 2);
        // Overflow: reported, and grown to twice the demand.
        let demand = start * 5;
        assert!(c.observe(&bump(demand, 0x4)));
        assert!(c.capacity.lines >= demand * 2);
    }

    #[test]
    fn shrinks_to_peak() {
        let mut c = BumpController::new();
        c.observe(&bump(1 << 20, 0));
        let big = c.capacity.lines;
        assert!(big >= 1 << 21);
        // The peak window still holds the big frame: no shrink below it.
        c.shrink();
        assert_eq!(c.capacity.lines, big);
        // Shrinking again before the next frame says nothing about what it needs.
        assert!(!c.shrink());
        assert_eq!(c.capacity.lines, big);
        // A quiet window shrinks back to the floor.
        c.observe(&bump(100, 0));
        assert!(c.shrink());
        assert_eq!(c.capacity.lines, MIN_CAPACITY.lines);
    }

    #[test]
    fn grow_to_rounds_up() {
        assert_eq!(grow_to(3, 1), 8);
        assert_eq!(grow_to(0, 16), 16);
        assert_eq!(grow_to(u32::MAX, 1), 1 << 28);
    }
}
