//! What goes up to copies in the card's memory goes up as it was when its
//! submission was prepared (`VICTORY_SEND_OWN`, on by default; `0`: as
//! before).
//!
//! The sends were copies out of the copies' CPU sides, which the card makes
//! when it comes to the submission. By then later submissions are prepared
//! (two frames of them with `VICTORY_RELAY`), and their refreshes have
//! written the same CPU sides: the earlier submission's shaders then read a
//! later one's bytes. For what the title's CPU writes that is as on the
//! console (it does not write what the card still reads). But the title's
//! own buffer copies are commands in its lists, and those are done by us
//! when a submission is prepared: "a value to a buffer, a draw that reads
//! it" in one submission and the same with another value in the next is
//! ordinary, and both draws read the second value.
//!
//! So each submission's bytes are taken out of the CPU sides into memory of
//! the submission's own when they are taken from the dirty lists, and the
//! card copies them from there. Runs of a few words, which a refresh that
//! sends only what changed makes many of, go as pairs of offset and value,
//! stored by one dispatch per copy; the others as a copy each.

use super::*;
use crate::shadow::Shadow;

pub(super) fn own() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_SEND_OWN").is_none_or(|v| v != "0"))
}

/// Runs up to this many bytes go as pairs.
const SHORT: usize = 256;

/// Whether a run of `len` bytes at offset `at` of a copy goes as pairs.
fn short(at: usize, len: usize) -> bool {
    len <= SHORT && at.is_multiple_of(4) && len.is_multiple_of(4)
}

/// Whether a run of `len` bytes at offset `at` of a copy in the card's memory
/// is no copy command of its own, but pairs of one dispatch.
pub(crate) fn goes_as_words(at: usize, len: usize) -> bool {
    own() && short(at, len)
}

/// Whether the title's bytes that go in under flights' writes
/// (`Shadow::merge_under_writes`) go in by whole words
/// (`VICTORY_UNDER_WORDS=0`: by the bytes that changed, as before).
///
/// By bytes nearly every run (a float's three low bytes) was a copy command
/// of its own, and a submission with more than 4,096 of them stood until the
/// flights had landed: 4 to 14 ms of a steady frame (session play-1125-0203:
/// "more changed runs than a submission sends up"), for some 20 KB. Whole
/// words are pairs of one dispatch, and are not counted.
///
/// A word is taken to be the title's or the shaders', not shared: where the
/// title changed a byte of a word of which a flight's shader writes another
/// byte, that byte is as it was before the flight. The landing rests on the
/// same ([`crate::shadow::exact_back`]).
pub(crate) fn words_under() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| own() && std::env::var_os("VICTORY_UNDER_WORDS").is_none_or(|v| v != "0"))
}

const SCATTER: &str = r#"
#define RS "RootConstants(num32BitConstants=2, b0), SRV(t0), UAV(u0)"
cbuffer Part : register(b0) { uint at; uint count; };
ByteAddressBuffer pairs : register(t0);
RWByteAddressBuffer card : register(u0);
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= count) return;
    uint2 p = pairs.Load2(at + id.x * 8u);
    card.Store(p.x, p.y);
}
"#;

struct Pass {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

fn pass(host: &Host) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let code = compile(SCATTER, windows::core::s!("main"), windows::core::s!("cs_5_1")).ok()?;
        // SAFETY: the code lives through the calls; the root signature is
        // inside it.
        unsafe {
            let root: ID3D12RootSignature = host.device.CreateRootSignature(0, &code).ok()?;
            let pso: ID3D12PipelineState = host
                .device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })
                .ok()?;
            name(&pso, || "victory: changed words sent to the card".into());
            Some(Pass { root, pso })
        }
    })
    .as_ref()
}

/// Memory a submission's sends come from, mapped.
pub(super) struct Memory {
    buffer: ID3D12Resource,
    data: usize,
    size: u64,
    /// When its submission came back (`crate::host::now_ms`).
    used: u64,
}

// SAFETY: a D3D12 object (free-threaded) and its mapping, with one owner.
unsafe impl Send for Memory {}

/// What submissions that have run gave back.
static SPARE: Mutex<Vec<Memory>> = Mutex::new(Vec::new());

/// At most this much is kept (of the card's memory, with [`on_card`]).
/// On <= 32 GiB RAM hosts (`VICTORY_RESIDENCY=1`), cap idle shared send buffers
/// at 128 MiB so one-shot loading submissions (e.g. 512 MiB) never camp on
/// WDDM shared GPU memory.
fn kept() -> u64 {
    if on_card() {
        256 << 20
    } else if crate::residency::limited_host_ram() {
        128 << 20
    } else {
        768 << 20
    }
}

/// Whether a spare buffer of `spare_size` is a sensible fit for `needed` bytes
/// without letting a small submission refresh the idle timer of a huge buffer.
fn spare_fits(spare_size: u64, needed: u64) -> bool {
    let ceiling = needed.max(8 << 20).saturating_mul(4);
    spare_size >= needed && spare_size <= ceiling
}

/// Whether the memory lies in the card's memory, written by the CPU through
/// the bus (`VICTORY_SEND_BAR=1`): the copies on the card's drawing queue, which
/// nothing overlaps, then cross no bus. In a captured frame they took 5.4 ms of
/// the card's 30 (342 copies), and take 0.4 this way; but filling it takes the
/// submitting thread 8-9 ms a frame instead of 3 (73-93 MB, run card-3 against
/// card-1), so it is a loss while the card waits for that thread: off by
/// default.
fn on_card() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_SEND_BAR").is_some_and(|v| v == "1"))
}

fn memory(host: &Host, size: u64) -> Option<Memory> {
    {
        let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
        let fit = spare
            .iter()
            .enumerate()
            .filter(|(_, m)| spare_fits(m.size, size))
            .min_by_key(|(_, m)| m.size)
            .map(|(i, _)| i);
        if let Some(i) = fit {
            return Some(spare.swap_remove(i));
        }
    }
    // By doubles, so that the next of about this size finds it: what
    // submissions send differs from frame to frame.
    let size = size.max(8 << 20).next_power_of_two();
    let mapped = if on_card() { host.mapped_card_buffer(size, false) } else { None };
    let (buffer, data) = match mapped {
        Some(made) => made,
        None => host.upload_buffer(size)?,
    };
    name(&buffer, || "bytes a submission sends up".into());
    Some(Memory {
        buffer,
        data: data as usize,
        size,
        used: 0,
    })
}

/// The submission has run.
pub(super) fn give_back(mut memory: Memory) {
    memory.used = super::now_ms();
    let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    spare.push(memory);
    spare.sort_by_key(|m| std::cmp::Reverse(m.size));
    while spare.iter().map(|m| m.size).sum::<u64>() > kept() {
        spare.remove(0);
    }
}

/// Lets go of memory no submission used for a while, past 64 MB of it
/// (`crate::vram::trim_idle`): a submission that sends more than 256 MB leaves
/// a buffer of 512 MB behind, kept for the run before.
pub(super) fn trim() {
    let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
    let now = super::now_ms();
    let things: Vec<(u64, u64)> = spare.iter().map(|m| (m.size, now.saturating_sub(m.used))).collect();
    let mut go = crate::vram::idle_beyond(&things, 64 << 20);
    go.sort_unstable_by_key(|&i| std::cmp::Reverse(i));
    for i in go {
        // (Not in use: its submission ran.)
        let gone = spare.remove(i);
        crate::vram::TRIMMED[usize::from(!on_card())].fetch_add(gone.size, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Since the last frame-rate line: bytes copied, runs copied, words stored,
/// microseconds of taking them out of the CPU sides.
pub(super) static STATS: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// One copy's sends: ranges copied (offset in the copy, in the memory,
/// bytes), and its pairs (where in the memory, how many).
struct Copy {
    runs: Vec<(usize, u64, usize)>,
    pairs: (u64, u32),
}

/// Where a submission's bytes are taken to.
pub(super) struct Own {
    memory: Memory,
    copies: Vec<Copy>,
    /// Bytes of memory used.
    used: u64,
}

/// Streams `len` bytes from `src` to Write-Combined PCIe BAR memory `dst`
/// (`D3D12_HEAP_TYPE_GPU_UPLOAD`) using 4x-unrolled AVX2 non-temporal stores
/// (`_mm256_stream_si256`, 128 B/iter = two full 64 B WC lines) to saturate
/// the PCIe write-combining buffers instead of stalling on scalar writes.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn stream_to_wc_avx2(src: *const u8, dst: *mut u8, len: usize) {
    use std::arch::x86_64::{_mm_sfence, _mm256_loadu_si256, _mm256_stream_si256};
    let mut off = 0usize;
    let align_pad = (32 - (dst as usize & 31)) & 31;
    let head = align_pad.min(len);
    if head > 0 {
        // SAFETY: caller guarantees valid non-overlapping `len` bytes.
        unsafe { std::ptr::copy_nonoverlapping(src, dst, head) };
        off = head;
    }
    while off + 128 <= len {
        // SAFETY: `dst + off` is 32-byte aligned and `off + 128 <= len`.
        unsafe {
            let v0 = _mm256_loadu_si256(src.add(off).cast());
            let v1 = _mm256_loadu_si256(src.add(off + 32).cast());
            let v2 = _mm256_loadu_si256(src.add(off + 64).cast());
            let v3 = _mm256_loadu_si256(src.add(off + 96).cast());
            _mm256_stream_si256(dst.add(off).cast(), v0);
            _mm256_stream_si256(dst.add(off + 32).cast(), v1);
            _mm256_stream_si256(dst.add(off + 64).cast(), v2);
            _mm256_stream_si256(dst.add(off + 96).cast(), v3);
        }
        off += 128;
    }
    while off + 32 <= len {
        // SAFETY: `dst + off` is 32-byte aligned and `off + 32 <= len`.
        unsafe {
            let v = _mm256_loadu_si256(src.add(off).cast());
            _mm256_stream_si256(dst.add(off).cast(), v);
        }
        off += 32;
    }
    if off < len {
        // SAFETY: remaining tail within `len`.
        unsafe { std::ptr::copy_nonoverlapping(src.add(off), dst.add(off), len - off) };
    }
    _mm_sfence();
}

unsafe fn stream_to_wc(src: *const u8, dst: *mut u8, len: usize) {
    #[cfg(target_arch = "x86_64")]
    if len >= 128 && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 verified; caller guarantees valid non-overlapping ranges.
        unsafe { stream_to_wc_avx2(src, dst, len) };
        return;
    }
    // SAFETY: caller guarantees valid non-overlapping ranges.
    unsafe { std::ptr::copy_nonoverlapping(src, dst, len) };
}

/// Runs whose pairs are one piece of work.
const RUNS_AT_A_TIME: usize = 4096;

/// Takes what `dirty` sends up out of the CPU sides.
pub(super) fn take(host: &Host, dirty: &[(std::sync::Arc<Shadow>, Vec<(usize, usize)>)]) -> Option<Own> {
    let began = std::time::Instant::now();
    pass(host)?;
    // Runs of whole words of the copy: only those are pairs. (A byte beside
    // them in a word may be the card's.)
    let short = |&(a, b): &(usize, usize)| short(a, b - a);
    let mut at = 0u64;
    let mut copies = Vec::with_capacity(dirty.len());
    for (_, ranges) in dirty {
        let mut runs = Vec::new();
        for &(a, b) in ranges.iter().filter(|r| !short(r)) {
            runs.push((a, at, b - a));
            at += ((b - a) as u64).next_multiple_of(16);
        }
        let words: usize = ranges.iter().filter(|r| short(r)).map(|r| (r.1 - r.0) / 4).sum();
        copies.push(Copy { runs, pairs: (at, words as u32) });
        at += (words as u64 * 8).next_multiple_of(16);
    }
    if at == 0 {
        return None;
    }
    let memory = memory(host, at)?;
    let wc = on_card();
    let mut moves: Vec<(usize, usize, usize)> = Vec::new();
    let mut work: Vec<(usize, &[(usize, usize)], usize)> = Vec::new();
    for ((shadow, ranges), copy) in dirty.iter().zip(&copies) {
        let from = shadow.card_data() as usize;
        moves.extend(copy.runs.iter().map(|&(a, to, n)| (from + a, memory.data + to as usize, n)));
        // (80,000 runs of some words a frame: in pieces of work.)
        let mut to = memory.data + copy.pairs.0 as usize;
        for ranges in ranges.chunks(RUNS_AT_A_TIME) {
            let words: usize = ranges.iter().filter(|r| short(r)).map(|r| (r.1 - r.0) / 4).sum();
            if words > 0 {
                work.push((from, ranges, to));
                to += words * 8;
            }
        }
    }
    let one = |i: usize| {
        let (from, ranges, to) = work[i];
        if wc {
            // Stage 8-byte pairs in L1/L2-hot local memory and flush in one
            // contiguous AVX2 WC burst instead of thrashing PCIe WC buffers
            // with thousands of scalar 8-byte writes.
            let mut staged: Vec<[u32; 2]> = Vec::new();
            for &(a, b) in ranges.iter().filter(|r| short(r)) {
                for offset in (a..b).step_by(4) {
                    // SAFETY: inside the copy's CPU-side mapping.
                    let word = unsafe { ((from + offset) as *const u32).read_unaligned() };
                    staged.push([offset as u32, word]);
                }
            }
            if !staged.is_empty() {
                // SAFETY: `to` has room for `staged.len() * 8` bytes.
                unsafe { stream_to_wc(staged.as_ptr().cast(), to as *mut u8, staged.len() * 8) };
            }
        } else {
            let mut to = to as *mut [u32; 2];
            for &(a, b) in ranges.iter().filter(|r| short(r)) {
                for offset in (a..b).step_by(4) {
                    // SAFETY: inside the copy's mapping (its CPU side, which
                    // the thread that asked, and waits, alone writes in these
                    // ranges) and inside the memory, which has room for every
                    // pair, a piece of work's behind the last one's.
                    unsafe {
                        let word = ((from + offset) as *const u32).read_unaligned();
                        to.write([offset as u32, word]);
                        to = to.add(1);
                    }
                }
            }
        }
    };
    crate::land::each_under(work.len(), &one);
    let move_bytes: u64 = moves.iter().map(|m| m.2 as u64).sum();
    STATS[0].fetch_add(move_bytes, Ordering::Relaxed);
    STATS[1].fetch_add(moves.len() as u64, Ordering::Relaxed);
    STATS[2].fetch_add(copies.iter().map(|c| u64::from(c.pairs.1)).sum(), Ordering::Relaxed);
    if wc {
        if move_bytes >= 256 * 1024 && moves.len() >= 2 {
            let run_copy = |i: usize| {
                let (src, dst, len) = moves[i];
                // SAFETY: disjoint ranges into `memory.data`.
                unsafe { stream_to_wc(src as *const u8, dst as *mut u8, len) };
            };
            crate::land::each_under(moves.len(), &run_copy);
        } else {
            for (src, dst, len) in moves {
                // SAFETY: disjoint ranges into `memory.data`.
                unsafe { stream_to_wc(src as *const u8, dst as *mut u8, len) };
            }
        }
    } else {
        crate::shadow::copy_all(moves);
    }
    STATS[3].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    Some(Own { memory, copies, used: at })
}

impl Own {
    /// Records the sends into `list`; the copies that `looked` says are in
    /// `COPY_DEST`, the others in the common state. Those with a "before" are
    /// left readable by compute shaders.
    ///
    /// # Safety
    /// An open list of ours, whose compute state is set anew behind this.
    pub(super) unsafe fn record(
        &self,
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        dirty: &[(std::sync::Arc<Shadow>, Vec<(usize, usize)>)],
        looked: impl Fn(&Shadow) -> bool,
        from: Option<&ID3D12Resource>,
    ) {
        // (With `crate::host::upq`: a copy of the memory in the card's.)
        let source = from.unwrap_or(&self.memory.buffer);
        let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        let write = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let dest = D3D12_RESOURCE_STATE_COPY_DEST;
        // Multiple chunks of a reserved arena share one underlying `ID3D12Resource`,
        // so track transitions per unique resource pointer to avoid duplicate barriers.
        let mut by_buf: Vec<(*mut std::ffi::c_void, &ID3D12Resource, bool, bool, bool)> = Vec::new();
        for ((shadow, _), copy) in dirty.iter().zip(&self.copies) {
            let card_off = shadow.card_offset();
            for &(a, from, n) in &copy.runs {
                // SAFETY: the caller's; live buffers, ranges inside them.
                unsafe { list.CopyBufferRegion(&shadow.buffer, card_off + a as u64, source, from, n as u64) };
            }
            let has_dest = looked(shadow) || !copy.runs.is_empty();
            let has_pairs = copy.pairs.1 > 0;
            let hashed = shadow.card_sides().is_some_and(|(_, before, _)| before.is_some())
                && (!copy.runs.is_empty() || has_pairs);
            let raw = shadow.buffer.as_raw();
            if let Some(entry) = by_buf.iter_mut().find(|e| e.0 == raw) {
                entry.2 |= has_dest;
                entry.3 |= has_pairs;
                entry.4 |= hashed;
            } else {
                by_buf.push((raw, &shadow.buffer, has_dest, has_pairs, hashed));
            }
        }
        let (mut first, mut last) = (Vec::new(), Vec::new());
        for &(_, buffer, has_dest, has_pairs, hashed) in &by_buf {
            let mut state = has_dest.then_some(dest);
            if has_pairs {
                if let Some(was) = state {
                    first.push(transition(buffer, was, write));
                }
                state = Some(write);
            }
            if let Some(was) = state
                && hashed
            {
                last.push(transition(buffer, was, read));
            }
        }
        // SAFETY: the caller's; live objects.
        unsafe {
            if !first.is_empty() {
                list.ResourceBarrier(&first);
            }
            if let Some(pass) = pass(host)
                && self.copies.iter().any(|c| c.pairs.1 > 0)
            {
                list.SetComputeRootSignature(&pass.root);
                list.SetPipelineState(&pass.pso);
                list.SetComputeRootShaderResourceView(1, source.GetGPUVirtualAddress());
                for ((shadow, _), copy) in dirty.iter().zip(&self.copies).filter(|(_, c)| c.pairs.1 > 0) {
                    list.SetComputeRootUnorderedAccessView(2, shadow.buffer.GetGPUVirtualAddress() + shadow.card_offset());
                    const MOST: u32 = 64 * D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION;
                    let (at, words) = copy.pairs;
                    let mut done = 0;
                    while done < words {
                        let n = (words - done).min(MOST);
                        let constants = [at as u32 + done * 8, n];
                        list.SetComputeRoot32BitConstants(0, 2, constants.as_ptr().cast(), 0);
                        list.Dispatch(n.div_ceil(64), 1, 1);
                        done += n;
                    }
                }
            }
            if !last.is_empty() {
                list.ResourceBarrier(&last);
            }
        }
    }

    /// The memory and the bytes of it used.
    pub(super) fn source(&self) -> (&ID3D12Resource, u64) {
        (&self.memory.buffer, self.used)
    }

    /// The memory, to be kept until the submission has run.
    pub(super) fn memory(self) -> Memory {
        self.memory
    }
}

#[cfg(test)]
mod tests {
    use super::spare_fits;

    #[test]
    fn small_submission_does_not_pin_oversized_send_buffer() {
        const MIB: u64 = 1 << 20;
        // A 20 MiB submission reuses 32 MiB or 64 MiB, but refuses a 512 MiB
        // loading-screen spare so the oversized buffer can age out and free.
        assert!(spare_fits(32 * MIB, 20 * MIB));
        assert!(spare_fits(64 * MIB, 20 * MIB));
        assert!(!spare_fits(512 * MIB, 20 * MIB));
        // Tiny submissions still reuse up to 32 MiB (4 * 8 MiB floor).
        assert!(spare_fits(32 * MIB, MIB));
        assert!(!spare_fits(64 * MIB, MIB));
        // Too-small spare never fits.
        assert!(!spare_fits(16 * MIB, 20 * MIB));
    }

    #[test]
    fn stream_to_wc_preserves_bytes_across_unaligned_sizes() {
        for &offset in &[0usize, 1, 7, 16, 31] {
            for &len in &[0usize, 13, 127, 128, 255, 513, 4099] {
                let src: Vec<u8> = (0..len).map(|i| ((i * 31 + offset) & 0xff) as u8).collect();
                let mut dst = vec![0xAAu8; offset + len + 32];
                // SAFETY: valid non-overlapping slices.
                unsafe {
                    super::stream_to_wc(src.as_ptr(), dst.as_mut_ptr().add(offset), len);
                }
                assert_eq!(&dst[offset..offset + len], &src[..], "offset={offset} len={len}");
                assert!(dst[..offset].iter().all(|&b| b == 0xAA));
                assert!(dst[offset + len..].iter().all(|&b| b == 0xAA));
            }
        }
    }
}
