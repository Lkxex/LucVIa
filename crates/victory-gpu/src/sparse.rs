//! Windows of title memory in the card's memory, tile by tile
//! (`VICTORY_WINDOWS_SPARSE=0` disables; on by default on Tier 2+ GPUs).
//!
//! Ported from `fxceless/blackbebec` (`sparse.rs`) and adapted to LucVIa v7.
//!
//! A window outside buffers (`shadow.rs` loose 4 MiB windows) normally reserves
//! a full committed 4 MiB buffer per window: on an 8 GB card the card's window
//! budget fills quickly and 500+ windows (~2.1 GB) spill into PC RAM over PCIe.
//! Using D3D12 Tiled Resources (`CreateReservedResource` + 64 KiB
//! `UpdateTileMappings`, Tier 2+, supported natively on AMD RDNA2 Tier 3), only
//! non-zero 64 KiB tiles allocate GDDR6; unmapped/zeroed tiles take 0 bytes and
//! read as zeros automatically, and return to the pool when zeroed back.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;

use crate::shadow::Shadow;

/// The card's tile (64 KiB).
pub(crate) const TILE: usize = 64 << 10;

/// Tiles in one heap of the pool (64 MiB).
const HEAP_TILES: u32 = 1024;

/// `[0]` alive windows, `[1]` live tile bytes, `[2]` tiles given total,
/// `[3]` tiles returned total, `[4]` UpdateTileMappings calls, `[5]` map us,
/// `[6]` pool heap bytes, `[7]` tiles deferred for lack of heap memory,
/// `[8]` virtual window bytes alive, `[9]` shader-writable kept tiles alive.
pub(crate) static STATS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

/// Whether windows are made tile by tile: `VICTORY_WINDOWS_SPARSE` (on by
/// default on D3D12 Tiled Resources Tier 2+; `=0` off).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        if std::env::var_os("VICTORY_WINDOWS_SPARSE").is_some_and(|v| v == "0") {
            return false;
        }
        let Some(host) = crate::host::host() else {
            return false;
        };
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        // SAFETY: plain feature query into a struct of its own size.
        let asked = unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        };
        let tier = options.TiledResourcesTier.0;
        let on = asked.is_ok() && tier >= 2;
        tracing::info!(
            tier,
            on,
            "windows of title memory take the card's memory tile by tile (VICTORY_WINDOWS_SPARSE=0: whole, as before)"
        );
        on
    })
}

/// Fast check before draining the send stage in `Host::card_before`.
pub(crate) fn any_alive() -> bool {
    STATS[0].load(Ordering::Relaxed) > 0
}

struct Heap {
    heap: ID3D12Heap,
    taken: [u64; (HEAP_TILES / 64) as usize],
    count: u32,
}

// SAFETY: `ID3D12Heap` is free-threaded; metadata is guarded by `POOL`.
unsafe impl Send for Heap {}

static POOL: Mutex<Vec<Option<Heap>>> = Mutex::new(Vec::new());

fn take(device: &ID3D12Device, count: usize) -> Vec<(u32, u32)> {
    let mut out = Vec::with_capacity(count);
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    while out.len() < count {
        let place = match pool.iter().position(|h| h.as_ref().is_some_and(|h| h.count < HEAP_TILES)) {
            Some(place) => place,
            None => {
                let desc = D3D12_HEAP_DESC {
                    SizeInBytes: u64::from(HEAP_TILES) * TILE as u64,
                    Properties: D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_DEFAULT,
                        ..Default::default()
                    },
                    Alignment: 0,
                    Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                };
                let mut made: Option<ID3D12Heap> = None;
                // SAFETY: plain heap creation; out pointer is ours.
                if let Err(e) = unsafe { device.CreateHeap::<ID3D12Heap>(&raw const desc, &raw mut made) } {
                    static SAID: AtomicU64 = AtomicU64::new(0);
                    if SAID.fetch_add(1, Ordering::Relaxed) < 8 {
                        tracing::warn!(
                            error = %e,
                            "no heap for the tiles of windows of title memory: their bytes wait for the next submission"
                        );
                    }
                    break;
                }
                let Some(heap) = made else {
                    break;
                };
                STATS[6].fetch_add(u64::from(HEAP_TILES) * TILE as u64, Ordering::Relaxed);
                let fresh = Heap {
                    heap,
                    taken: [0; (HEAP_TILES / 64) as usize],
                    count: 0,
                };
                match pool.iter().position(Option::is_none) {
                    Some(place) => {
                        pool[place] = Some(fresh);
                        place
                    }
                    None => {
                        pool.push(Some(fresh));
                        pool.len() - 1
                    }
                }
            }
        };
        let Some(h) = pool[place].as_mut() else {
            break;
        };
        while out.len() < count && h.count < HEAP_TILES {
            let Some(word) = h.taken.iter().position(|&w| w != u64::MAX) else {
                break;
            };
            let bit = h.taken[word].trailing_ones();
            h.taken[word] |= 1 << bit;
            h.count += 1;
            out.push((place as u32, word as u32 * 64 + bit));
        }
    }
    out
}

fn give_back(tiles: &[(u32, u32)]) {
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    for &(place, tile) in tiles {
        let Some(Some(h)) = pool.get_mut(place as usize) else {
            continue;
        };
        let (word, bit) = ((tile / 64) as usize, tile % 64);
        if h.taken[word] >> bit & 1 != 0 {
            h.taken[word] &= !(1 << bit);
            h.count -= 1;
        }
        if h.count == 0 && pool.iter().flatten().count() > 1 {
            pool[place as usize] = None;
            STATS[6].fetch_sub(u64::from(HEAP_TILES) * TILE as u64, Ordering::Relaxed);
        }
    }
}

fn heap_at(place: u32) -> Option<ID3D12Heap> {
    let pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    pool.get(place as usize)?.as_ref().map(|h| h.heap.clone())
}

/// The tiles of one reserved window buffer.
pub(crate) struct Tiles {
    slots: Mutex<Vec<u32>>,
    given: AtomicU64,
    kept: Mutex<Vec<bool>>,
    wanting: AtomicBool,
    bytes: usize,
}

static WANTING: Mutex<Vec<std::sync::Weak<Shadow>>> = Mutex::new(Vec::new());

impl Tiles {
    pub(crate) fn new(bytes: u64) -> Tiles {
        STATS[0].fetch_add(1, Ordering::Relaxed);
        STATS[8].fetch_add(bytes, Ordering::Relaxed);
        Tiles {
            slots: Mutex::new(vec![0; (bytes as usize).div_ceil(TILE)]),
            given: AtomicU64::new(0),
            kept: Mutex::new(vec![false; (bytes as usize).div_ceil(TILE)]),
            wanting: AtomicBool::new(false),
            bytes: bytes as usize,
        }
    }

    /// Ensures tiles covering `[from, to)` are allocated before the next
    /// submission and stay pinned (required whenever shaders may write to them).
    pub(crate) fn want(&self, shadow: &Arc<Shadow>, from: usize, to: usize) {
        let to = to.min(self.bytes);
        if from >= to {
            return;
        }
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let mut new = 0u64;
        for tile in from / TILE..to.div_ceil(TILE) {
            if !std::mem::replace(&mut kept[tile], true) {
                new += 1;
            }
        }
        if new > 0 {
            STATS[9].fetch_add(new, Ordering::Relaxed);
            if !self.wanting.swap(true, Ordering::AcqRel) {
                WANTING.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(shadow));
            }
        }
    }

    pub(crate) fn given_bytes(&self) -> u64 {
        self.given.load(Ordering::Relaxed)
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        let slots = self.slots.get_mut().unwrap_or_else(|e| e.into_inner());
        let held: Vec<(u32, u32)> = slots
            .iter()
            .filter(|&&s| s != 0)
            .map(|&s| ((s - 1) / HEAP_TILES, (s - 1) % HEAP_TILES))
            .collect();
        give_back(&held);
        STATS[0].fetch_sub(1, Ordering::Relaxed);
        STATS[1].fetch_sub(held.len() as u64 * TILE as u64, Ordering::Relaxed);
        STATS[8].fetch_sub(self.bytes as u64, Ordering::Relaxed);
        let kept = self.kept.get_mut().unwrap_or_else(|e| e.into_inner());
        STATS[9].fetch_sub(kept.iter().filter(|&&k| k).count() as u64, Ordering::Relaxed);
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) give: Vec<u32>,
    pub(crate) back: Vec<u32>,
    pub(crate) zero: Vec<(usize, usize)>,
    pub(crate) send: Vec<(usize, usize)>,
}

pub(crate) fn plan(
    ranges: &[(usize, usize)],
    bytes: usize,
    whole: bool,
    has: &dyn Fn(u32) -> bool,
    zeros: &dyn Fn(usize, usize) -> bool,
    keep: &dyn Fn(u32) -> bool,
) -> Plan {
    let mut plan = Plan::default();
    let tiles = bytes.div_ceil(TILE) as u32;
    let span = |tile: u32| (tile as usize * TILE, ((tile as usize + 1) * TILE).min(bytes));
    let mut send: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    let mut next = 0usize;
    let mut tile = if whole {
        0
    } else {
        ranges.first().map_or(tiles, |r| (r.0 / TILE) as u32)
    };
    while tile < tiles {
        let (from, to) = span(tile);
        while next < ranges.len() && ranges[next].1 <= from {
            next += 1;
        }
        let pieces: Vec<(usize, usize)> = ranges[next..]
            .iter()
            .take_while(|r| r.0 < to)
            .map(|r| (r.0.max(from), r.1.min(to)))
            .filter(|p| p.0 < p.1)
            .collect();
        if pieces.is_empty() && !whole {
            match ranges.get(next) {
                Some(r) => tile = (r.0 / TILE) as u32,
                None => break,
            }
            continue;
        }
        let all = pieces.len() == 1 && pieces[0] == (from, to);
        if has(tile) {
            if all && !keep(tile) && zeros(from, to) {
                plan.back.push(tile);
            } else {
                send.extend(&pieces);
            }
        } else if keep(tile) || !pieces.iter().all(|p| zeros(p.0, p.1)) {
            plan.give.push(tile);
            let mut at = from;
            for p in &pieces {
                if p.0 > at {
                    plan.zero.push((at, p.0));
                }
                at = p.1;
            }
            if at < to {
                plan.zero.push((at, to));
            }
            send.push((from, to));
        }
        tile += 1;
    }
    for r in send {
        match plan.send.last_mut() {
            Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
            _ => plan.send.push(r),
        }
    }
    plan
}

/// # Safety
/// `len` readable bytes at `at`.
unsafe fn all_zero(at: *const u8, len: usize) -> bool {
    // SAFETY: caller guarantees `len` readable bytes at `at`.
    let bytes = unsafe { std::slice::from_raw_parts(at, len) };
    // SAFETY: any byte slice is valid to inspect as aligned u64 words.
    let (head, words, tail) = unsafe { bytes.align_to::<u64>() };
    head.iter().all(|&b| b == 0) && words.iter().all(|&w| w == 0) && tail.iter().all(|&b| b == 0)
}

fn map(queue: &ID3D12CommandQueue, buffer: &ID3D12Resource, tiles: &[u32], from: Option<&[(u32, u32)]>) {
    let began = std::time::Instant::now();
    let one = D3D12_TILE_REGION_SIZE {
        NumTiles: 1,
        UseBox: false.into(),
        Width: 0,
        Height: 0,
        Depth: 0,
    };
    let at = |tile: u32| D3D12_TILED_RESOURCE_COORDINATE {
        X: tile,
        Y: 0,
        Z: 0,
        Subresource: 0,
    };
    let mut calls = 0u64;
    match from {
        None => {
            let coordinates: Vec<D3D12_TILED_RESOURCE_COORDINATE> = tiles.iter().map(|&t| at(t)).collect();
            let sizes = vec![one; tiles.len()];
            let (flags, count) = (D3D12_TILE_RANGE_FLAG_NULL, tiles.len() as u32);
            // SAFETY: live reserved resource; arrays live through the call.
            unsafe {
                queue.UpdateTileMappings(
                    buffer,
                    tiles.len() as u32,
                    Some(coordinates.as_ptr()),
                    Some(sizes.as_ptr()),
                    None,
                    1,
                    Some(&raw const flags),
                    None,
                    Some(&raw const count),
                    D3D12_TILE_MAPPING_FLAG_NONE,
                );
            }
            calls += 1;
        }
        Some(from) => {
            let mut places: Vec<u32> = from.iter().map(|f| f.0).collect();
            places.sort_unstable();
            places.dedup();
            for place in places {
                let Some(heap) = heap_at(place) else {
                    continue;
                };
                let mut coordinates = Vec::new();
                let mut starts = Vec::new();
                for (&tile, &(p, heap_tile)) in tiles.iter().zip(from) {
                    if p == place {
                        coordinates.push(at(tile));
                        starts.push(heap_tile);
                    }
                }
                let n = coordinates.len();
                let sizes = vec![one; n];
                let flags = vec![D3D12_TILE_RANGE_FLAG_NONE; n];
                let counts = vec![1u32; n];
                // SAFETY: live reserved resource and heap; arrays live through the call.
                unsafe {
                    queue.UpdateTileMappings(
                        buffer,
                        n as u32,
                        Some(coordinates.as_ptr()),
                        Some(sizes.as_ptr()),
                        &heap,
                        n as u32,
                        Some(flags.as_ptr()),
                        Some(starts.as_ptr()),
                        Some(counts.as_ptr()),
                        D3D12_TILE_MAPPING_FLAG_NONE,
                    );
                }
                calls += 1;
            }
        }
    }
    STATS[4].fetch_add(calls, Ordering::Relaxed);
    STATS[5].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
}

/// Maps/unmaps 64 KiB tiles on `queue` ahead of the submission's copy list.
pub(crate) fn step<'a>(
    queue: &ID3D12CommandQueue,
    device: &ID3D12Device,
    dirty: &mut Vec<(Arc<Shadow>, Vec<(usize, usize)>)>,
    written: impl Iterator<Item = &'a Arc<Shadow>>,
) {
    for shadow in written {
        if let Some(tiles) = shadow.sparse() {
            tiles.want(shadow, 0, tiles.bytes);
        }
    }
    let wanting = std::mem::take(&mut *WANTING.lock().unwrap_or_else(|e| e.into_inner()));
    for shadow in wanting.iter().filter_map(std::sync::Weak::upgrade) {
        if !dirty.iter().any(|(s, _)| Arc::ptr_eq(s, &shadow)) {
            dirty.push((shadow, Vec::new()));
        }
    }
    for (shadow, ranges) in dirty.iter_mut() {
        let Some(tiles) = shadow.sparse() else {
            continue;
        };
        let data = shadow.card_data().cast_mut();
        let mut slots = tiles.slots.lock().unwrap_or_else(|e| e.into_inner());
        let whole = tiles.wanting.swap(false, Ordering::AcqRel);
        let kept = tiles.kept.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut plan = {
            let has = |tile: u32| slots.get(tile as usize).is_some_and(|&s| s != 0);
            // SAFETY: offsets inside the copy's persistent CPU staging buffer.
            let zeros = |from: usize, to: usize| unsafe { all_zero(data.add(from), to - from) };
            let keep = |tile: u32| kept.get(tile as usize).copied().unwrap_or(false);
            plan(ranges, tiles.bytes, whole, &has, &zeros, &keep)
        };
        let span = |tile: u32| (tile as usize * TILE, ((tile as usize + 1) * TILE).min(tiles.bytes));
        if !plan.give.is_empty() {
            let got = take(device, plan.give.len());
            if got.len() < plan.give.len() {
                let refused = plan.give.split_off(got.len());
                STATS[7].fetch_add(refused.len() as u64, Ordering::Relaxed);
                if !tiles.wanting.swap(true, Ordering::AcqRel) {
                    WANTING.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(shadow));
                }
                for &tile in &refused {
                    let (from, to) = span(tile);
                    plan.zero.retain(|z| z.1 <= from || z.0 >= to);
                    let mut remaining = Vec::with_capacity(plan.send.len() + 1);
                    for &(a, b) in &plan.send {
                        if a < from.min(b) {
                            remaining.push((a, from.min(b)));
                        }
                        if b > to.max(a) {
                            remaining.push((to.max(a), b));
                        }
                    }
                    plan.send = remaining;
                    for &(a, b) in ranges.iter() {
                        if a < to && b > from {
                            shadow.resend(a.max(from), b.min(to));
                        }
                    }
                }
            }
            for &(from, to) in &plan.zero {
                // SAFETY: inside CPU staging buffer; untouched gap beside sent bytes.
                unsafe { std::ptr::write_bytes(data.add(from), 0, to - from) };
            }
            if !got.is_empty() {
                map(queue, &shadow.buffer, &plan.give, Some(&got));
                for (&tile, &(place, heap_tile)) in plan.give.iter().zip(&got) {
                    slots[tile as usize] = 1 + place * HEAP_TILES + heap_tile;
                }
                let bytes = got.len() as u64 * TILE as u64;
                tiles.given.fetch_add(bytes, Ordering::Relaxed);
                STATS[1].fetch_add(bytes, Ordering::Relaxed);
                STATS[2].fetch_add(got.len() as u64, Ordering::Relaxed);
                crate::shadow::window_card_moved(bytes, true);
            }
        }
        if !plan.back.is_empty() {
            map(queue, &shadow.buffer, &plan.back, None);
            let held: Vec<(u32, u32)> = plan
                .back
                .iter()
                .map(|&tile| {
                    let s = std::mem::take(&mut slots[tile as usize]) - 1;
                    (s / HEAP_TILES, s % HEAP_TILES)
                })
                .collect();
            give_back(&held);
            let bytes = held.len() as u64 * TILE as u64;
            tiles.given.fetch_sub(bytes, Ordering::Relaxed);
            STATS[1].fetch_sub(bytes, Ordering::Relaxed);
            STATS[3].fetch_add(held.len() as u64, Ordering::Relaxed);
            crate::shadow::window_card_moved(bytes, false);
        }
        *ranges = plan.send;
    }
    dirty.retain(|(shadow, ranges)| shadow.sparse().is_none() || !ranges.is_empty());
}

#[cfg(test)]
mod tests {
    use super::{Plan, TILE, plan};

    const T: usize = TILE;

    fn run(ranges: &[(usize, usize)], bytes: usize, whole: bool, has: &[u32], zero: &[(usize, usize)]) -> Plan {
        let has = |tile: u32| has.contains(&tile);
        let zeros = |from: usize, to: usize| zero.iter().any(|z| z.0 <= from && to <= z.1);
        plan(ranges, bytes, whole, &has, &zeros, &|_| whole)
    }

    #[test]
    fn shader_written_tiles_get_and_keep_memory() {
        let keep = |tile: u32| tile == 2;
        let has = |tile: u32| tile == 1;
        let p = plan(&[(T, 2 * T), (3 * T + 8, 3 * T + 16)], 4 * T, true, &has, &|_, _| true, &keep);
        assert_eq!(p.give, [2]);
        assert_eq!(p.back, [1]);
        assert_eq!(p.zero, [(2 * T, 3 * T)]);
        assert_eq!(p.send, [(2 * T, 3 * T)]);
        let has = |tile: u32| tile == 2;
        let p = plan(&[(2 * T, 3 * T)], 4 * T, false, &has, &|_, _| true, &keep);
        assert!(p.back.is_empty() && p.give.is_empty());
        assert_eq!(p.send, [(2 * T, 3 * T)]);
    }

    #[test]
    fn non_zero_tile_allocates_and_zeroes_surroundings() {
        let p = run(&[(2 * T + 100, 2 * T + 200)], 4 * T, false, &[], &[]);
        assert_eq!(p.give, [2]);
        assert!(p.back.is_empty());
        assert_eq!(p.zero, [(2 * T, 2 * T + 100), (2 * T + 200, 3 * T)]);
        assert_eq!(p.send, [(2 * T, 3 * T)]);
    }

    #[test]
    fn zeroed_tile_returns_to_pool() {
        let p = run(&[(T, 2 * T)], 4 * T, false, &[1], &[(T, 2 * T)]);
        assert!(p.give.is_empty());
        assert_eq!(p.back, [1]);
        assert!(p.send.is_empty());
    }
}
