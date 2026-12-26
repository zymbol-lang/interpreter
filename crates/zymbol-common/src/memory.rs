//! How much memory a program may take (D-35, decided by the author 2026-12-15;
//! `zymbol-design/MEMORY_LIMITS.md`).
//!
//! It used to be no limit at all. A program that grew without end grew into
//! every byte of RAM and swap of the machine before anything stopped it, and
//! what stopped it was the kernel — or, on a Raspberry Pi, a reboot. When an
//! allocation did fail, Rust aborted with its own words, and `!?` caught
//! nothing.
//!
//! The limit is read, not written: what the system can still give is read live
//! (by a [`Reader`] the host installs — this crate touches no system library),
//! every [`STEP`] bytes a thread asks for and on any single request of `STEP`
//! or more — `count::alloc`, which the allocator calls on every request, says
//! when. Two lines, as D7 has a counter and a stack behind it:
//!
//! * **soft** — the system would be left with less than the reserve. The
//!   request is granted, and the engine raises `##Memory` at its next step
//!   ([`take_pending`]); `!?` catches it like any other error.
//! * **hard** — it would be left with less than half the reserve. The request
//!   is refused and the process stops ([`refuse`]), with status 1.
//!
//! A growth whose size the engine knows in advance asks [`admit`] first, and is
//! refused with a `##Memory` before anything is allocated.
//!
//! Everything [`on_request`] and [`refuse`] touch is an atomic or a
//! thread-local with a constant initializer: they run inside the allocator,
//! and must not allocate.

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed};

/// Bytes a thread may ask for between two readings of the system.
pub const STEP: u64 = 16 * 1024 * 1024;

/// What the system said at one moment, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reading {
    /// What the system can still give: the RAM (plus the swap on disk, when
    /// it counts).
    pub available: u64,
    /// The memory there is: the RAM (plus the swap on disk, when it counts).
    pub total: u64,
    /// This process, as the system sees it: its resident set.
    pub resident: u64,
    /// A limit the system set on this process alone — a cgroup's, `ulimit`, a
    /// Windows job's per-process limit — in bytes; 0 when there is none.
    pub own_limit: u64,
    /// What that limit still allows this process.
    pub own_room: u64,
    /// The RAM alone the system can still give, with no swap added: the same
    /// as `available` when the swap does not count. With it counted, a program
    /// is warned before the RAM alone falls under half the reserve: the kernel
    /// writes pages out more slowly than a program grows, and on GitHub's
    /// runners the RAM fell to 50–150 MiB with 2 GiB of swap still free
    /// (2026-12-18).
    pub ram: u64,
    /// What the system itself says of its memory, where it says it (macOS's
    /// pressure level): [`PRESSURE_NONE`], [`PRESSURE_WARN`] or
    /// [`PRESSURE_CRITICAL`].
    pub pressure: u8,
    /// What the system's memory compressor can still take before the kernel
    /// counts it exhausted, in bytes of the pages it would hold; `None` where
    /// there is no such cap. macOS keeps its count of what is available high
    /// by compressing, and kills once the compressor holds 98 % of the pages
    /// it may: on GitHub's runners a program of one-letter blocks was killed
    /// with 44.9 GB compressed, the level at 76 % and no pressure reported
    /// (GLB-160, 2026-12-18).
    pub compressor: Option<u64>,
}

/// The system reports no pressure, or has no such report.
pub const PRESSURE_NONE: u8 = 0;
/// The system warns of memory pressure: a `##Memory`, whatever the count says.
pub const PRESSURE_WARN: u8 = 1;
/// The system reports critical pressure: the program stops.
pub const PRESSURE_CRITICAL: u8 = 2;

/// Reads the system. `swap`: whether free swap counts as available. Must not
/// allocate — it runs inside the allocator.
pub type Reader = fn(swap: bool) -> Option<Reading>;

/// The numbers in force, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// The system is never to be left with less than this.
    pub reserve: u64,
    /// Whether free swap counts as available memory.
    pub swap: bool,
    /// No program may occupy more than this, if set.
    pub max: Option<u64>,
}

// The reader, as a function pointer cast to usize; 0 = none installed.
static READER: AtomicUsize = AtomicUsize::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
static RESERVE: AtomicU64 = AtomicU64::new(0);
static SWAP: AtomicBool = AtomicBool::new(false);
static MAX: AtomicU64 = AtomicU64::new(0); // 0 = no max

// What crossed the soft line, for the message `take_pending` builds.
static PENDING: AtomicBool = AtomicBool::new(false);
static PENDING_LEFT: AtomicU64 = AtomicU64::new(0);
static PENDING_CAUSE: AtomicU8 = AtomicU8::new(0);
static PENDING_LIMIT: AtomicU64 = AtomicU64::new(0);
static PENDING_NEXT: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// A reading in progress on this thread: a request made from inside it is
    /// granted unread. (When the next reading is due is `count`'s, which the
    /// allocator touches on every request anyway.)
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// What this thread asks for is not the program's doing: see [`answers_for_itself`].
    static ITS_OWN: Cell<bool> = const { Cell::new(false) };
}

/// Which wall a verdict ran into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// The system's: RAM, and the swap on disk when it counts.
    System = 0,
    /// The process's own: the policy's `max`, a cgroup, `ulimit`, a job's limit.
    Max = 1,
    /// The RAM alone, with the swap counted: under half the reserve.
    Ram = 2,
    /// The system's own report of pressure (macOS).
    Pressure = 3,
    /// The room left in the system's memory compressor (macOS).
    Compressor = 4,
}

impl Cause {
    fn from_u8(c: u8) -> Cause {
        match c {
            1 => Cause::Max,
            2 => Cause::Ram,
            3 => Cause::Pressure,
            4 => Cause::Compressor,
            _ => Cause::System,
        }
    }
}

/// What a request would do to the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Grant,
    /// Granted, but the soft line is crossed: `left` is what would remain
    /// under the wall `cause`, whose own size is `limit` (0 for the system's).
    /// `next` is 0 when this request crossed it, and the size of the growth
    /// foreseen after it when that one would (see [`foresee`]): `left` is
    /// then what the foreseen growth would leave.
    Soft { left: u64, cause: Cause, limit: u64, next: u64 },
    /// Refused: the hard line would be crossed.
    Hard { left: u64, cause: Cause, limit: u64 },
}

/// The host's reader. Called once, at start, before [`arm`].
pub fn install(reader: Reader) {
    READER.store(reader as usize, Relaxed);
}

/// Start watching, with these numbers.
pub fn arm(policy: Policy) {
    RESERVE.store(policy.reserve, Relaxed);
    SWAP.store(policy.swap, Relaxed);
    MAX.store(policy.max.unwrap_or(0), Relaxed);
    PENDING.store(false, Relaxed);
    ARMED.store(true, Relaxed);
}

/// Stop watching (a test, or a host that hands the memory back).
pub fn disarm() {
    ARMED.store(false, Relaxed);
    PENDING.store(false, Relaxed);
}

/// The numbers in force, if the guard is armed.
pub fn policy() -> Option<Policy> {
    if !ARMED.load(Relaxed) {
        return None;
    }
    let max = MAX.load(Relaxed);
    Some(Policy {
        reserve: RESERVE.load(Relaxed),
        swap: SWAP.load(Relaxed),
        max: if max == 0 { None } else { Some(max) },
    })
}

/// Read the system now, with `swap` counted or not; `None` when no reader is
/// installed or it could not read.
pub fn read_system(swap: bool) -> Option<Reading> {
    let raw = READER.load(Relaxed);
    if raw == 0 {
        return None;
    }
    // SAFETY: the only value ever stored is a `Reader` cast to usize.
    let reader: Reader = unsafe { std::mem::transmute::<usize, Reader>(raw) };
    reader(swap)
}

/// A reading as the program sees it: the policy's `max` applied on top of the
/// system's own limits. `None` when the system cannot be read.
pub fn read() -> Option<Reading> {
    let swap = SWAP.load(Relaxed);
    let mut r = read_system(swap)?;
    let max = if ARMED.load(Relaxed) { MAX.load(Relaxed) } else { 0 };
    if let Some((limit, room)) = own_wall(&r, max) {
        r.available = r.available.min(room);
        r.total = r.total.min(limit);
    }
    Some(r)
}

/// The tightest wall of this process alone, as `(limit, room)`: the policy's
/// `max` against the resident set, or a limit the system set on the process.
fn own_wall(r: &Reading, max: u64) -> Option<(u64, u64)> {
    let policy = (max != 0).then(|| (max, max.saturating_sub(r.resident)));
    let system = (r.own_limit != 0).then_some((r.own_limit, r.own_room));
    match (policy, system) {
        (Some(a), Some(b)) => Some(if b.1 < a.1 { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// What `bytes` more would do, against a reading and the numbers in force.
///
/// Two walls, each with its own band. The system's: soft under the reserve,
/// hard under half of it. The process's own — the policy's `max`, a cgroup,
/// `ulimit`, a job's limit: soft when less than an eighth of it over its hard
/// margin would be left ([`own_band`]), hard under that margin ([`own_hard`]).
/// The worse of the two decides.
fn judge(r: &Reading, reserve: u64, max: u64, bytes: u64) -> Verdict {
    let walls = walls(r, reserve, max, bytes);
    if let Verdict::Hard { .. } = walls {
        return walls;
    }
    // The compressor's room, where the system caps it (macOS): a wall with
    // the system's own band — soft under the reserve, hard under half of it —
    // because the kernel kills when it fills, whatever else it counts.
    let compressor = r.compressor.map(|room| band(room, reserve, reserve / 2, bytes, Cause::Compressor, 0));
    if let Some(v @ Verdict::Hard { .. }) = compressor {
        return v;
    }
    // The system's own word, where it gives one (macOS): it kills on it, with
    // its count of what is available still high (GLB-160).
    let left = r.available.saturating_sub(bytes);
    match r.pressure {
        PRESSURE_CRITICAL => return Verdict::Hard { left, cause: Cause::Pressure, limit: 0 },
        PRESSURE_WARN if walls == Verdict::Grant => {
            return Verdict::Soft { left, cause: Cause::Pressure, limit: 0, next: 0 };
        }
        _ => {}
    }
    if let (Some(v @ Verdict::Soft { .. }), Verdict::Grant) = (compressor, walls) {
        return v;
    }
    // With the swap counted, the RAM alone: a `##Memory` under half the
    // reserve, never a stop — the swap still counts, as long as the kernel
    // keeps up with it.
    if r.ram < r.available && walls == Verdict::Grant {
        if let Verdict::Soft { left, .. } | Verdict::Hard { left, .. } =
            band(r.ram, reserve / 2, 0, bytes, Cause::Ram, 0)
        {
            return Verdict::Soft { left, cause: Cause::Ram, limit: 0, next: 0 };
        }
    }
    walls
}

/// The two walls by their counts: the system's and the process's own.
fn walls(r: &Reading, reserve: u64, max: u64, bytes: u64) -> Verdict {
    let system = band(r.available, reserve, reserve / 2, bytes, Cause::System, 0);
    let Some((limit, room)) = own_wall(r, max) else { return system };
    let own = band(room, own_band(limit), own_hard(limit), bytes, Cause::Max, limit);
    match (system, own) {
        (Verdict::Hard { .. }, _) => system,
        (_, Verdict::Hard { .. }) => own,
        (Verdict::Soft { .. }, _) => system,
        _ => own,
    }
}

/// The hard margin of a wall of the process's own: two readings' worth, never
/// more than a quarter of it. The guard reads the system once every [`STEP`]
/// bytes asked for, and the kernel does not wait for the next reading: with a
/// margin of nothing, small requests reached `memory.max` between two readings
/// and the kernel killed the program inside its cgroup, with no message
/// (2026-12-17, splitting 256 MiB of text into lines in a cgroup of 1 GiB; with
/// only this margin added, the same run stopped cleanly). Two readings, because what a program
/// occupies grows faster than what it asks for when the blocks are small: the
/// allocator rounds each one up.
fn own_hard(limit: u64) -> u64 {
    (2 * STEP).min(limit / 4)
}

/// The soft band of a wall of the process's own: an eighth of it over the
/// hard margin, but never less than four readings' worth over it, nor more
/// than half of it. Narrower, one step jumps the whole band and meets the hard
/// line where it should have raised `##Memory`: blocks of 15 MiB in a cgroup of
/// 128 MiB (2026-12-15), and a request of 32 MiB — the array of parts of a `$/`
/// doubling — under `--max-memory 256MiB`, whose band over the margin was
/// 32 MiB (2026-12-17). Four readings is one reading's worth of small requests
/// and a request of twice that, read when it is made.
fn own_band(limit: u64) -> u64 {
    (own_hard(limit) + (limit / 8).max(4 * STEP)).min(limit / 2)
}

/// One wall: `room` is what it still allows; under `soft` and under `hard`
/// what would be left crosses each line.
fn band(room: u64, soft: u64, hard: u64, bytes: u64, cause: Cause, limit: u64) -> Verdict {
    if bytes > room {
        return Verdict::Hard { left: 0, cause, limit };
    }
    let left = room - bytes;
    if left < hard {
        Verdict::Hard { left, cause, limit }
    } else if left < soft {
        Verdict::Soft { left, cause, limit, next: 0 }
    } else {
        Verdict::Grant
    }
}

/// Read and judge; `None` when there is nothing to judge with.
fn verdict_now(bytes: u64) -> Option<Verdict> {
    let r = read_system(SWAP.load(Relaxed))?;
    Some(judge(&r, RESERVE.load(Relaxed), MAX.load(Relaxed), bytes))
}

/// The allocator's verdict on a request: as [`judge`], and — for a request of
/// `STEP` or more that is granted — the next one of twice its size foreseen.
///
/// A collection or a text that grows doubles its block: 1 GiB, then 2, then
/// 4. One request that large jumps the whole band between the two lines, so
/// waiting for it to cross the soft line means meeting the hard one. A large
/// request is taken for what it nearly always is, one step of a growth, and
/// when the step after it would not fit, the `##Memory` is raised now, while
/// the program still has room to catch it.
fn foresee(r: &Reading, reserve: u64, max: u64, bytes: u64) -> Verdict {
    let now = judge(r, reserve, max, bytes);
    if now != Verdict::Grant || bytes < STEP {
        return now;
    }
    match judge(r, reserve, max, bytes.saturating_mul(2)) {
        Verdict::Grant => Verdict::Grant,
        // This request is granted; the message names the growth that would
        // not fit, and what it would leave — not what is left now, which is
        // over the line and would read as a contradiction.
        Verdict::Soft { left, cause, limit, .. } | Verdict::Hard { left, cause, limit } => {
            Verdict::Soft { left, cause, limit, next: bytes.saturating_mul(2) }
        }
    }
}

/// The allocator's question, when `count::alloc` said a reading is due: may
/// `bytes` be given? `false` means the hard line — the caller must not return
/// memory, and should call [`refuse`].
#[inline]
pub fn on_request(bytes: usize) -> bool {
    crate::count::next_reading_in(STEP);
    if !ARMED.load(Relaxed) {
        return true;
    }
    on_request_slow(bytes as u64)
}

#[cold]
#[inline(never)]
fn on_request_slow(bytes: u64) -> bool {
    if BUSY.try_with(|b| b.replace(true)).unwrap_or(true) {
        return true;
    }
    let verdict = read_system(SWAP.load(Relaxed))
        .map(|r| foresee(&r, RESERVE.load(Relaxed), MAX.load(Relaxed), bytes));
    let _ = BUSY.try_with(|b| b.set(false));
    match verdict {
        None | Some(Verdict::Grant) => true,
        Some(Verdict::Soft { .. }) if ITS_OWN.try_with(Cell::get).unwrap_or(false) => true,
        Some(Verdict::Soft { left, cause, limit, next }) => {
            PENDING_NEXT.store(next, Relaxed);
            PENDING_LEFT.store(left, Relaxed);
            PENDING_CAUSE.store(cause as u8, Relaxed);
            PENDING_LIMIT.store(limit, Relaxed);
            PENDING.store(true, Relaxed);
            true
        }
        Some(Verdict::Hard { left, cause, limit }) => {
            PENDING_LEFT.store(left, Relaxed);
            PENDING_CAUSE.store(cause as u8, Relaxed);
            PENDING_LIMIT.store(limit, Relaxed);
            false
        }
    }
}

/// Whether a `##Memory` is waiting to be raised. One load: the engines ask at
/// every call and every turn of a loop.
#[inline(always)]
pub fn pending() -> bool {
    PENDING.load(Relaxed)
}

/// The `##Memory` waiting to be raised, if one is; it is raised once.
pub fn take_pending() -> Option<String> {
    if !PENDING.swap(false, Relaxed) {
        return None;
    }
    let cause = Cause::from_u8(PENDING_CAUSE.load(Relaxed));
    let next = PENDING_NEXT.load(Relaxed);
    let requested = if next == 0 { Requested::Nothing } else { Requested::Next(next) };
    Some(message(requested, PENDING_LEFT.load(Relaxed), cause, PENDING_LIMIT.load(Relaxed)))
}

/// Inside one operation that builds many values from one input — `$/` cutting
/// a text into parts, `io::read_lines` — every [`WITHIN`] of them: the
/// `##Memory` the allocator left pending, if there is one, so the operation
/// gives up and drops what it built. The engines raise a pending one at a call
/// and at the turn of a loop, and one operation makes neither: a text of
/// 256 MiB cut into seven million lines crossed the soft line and went on to
/// the hard one, where nothing can be caught (2026-12-17).
#[inline(always)]
pub fn within(done: usize) -> Result<(), String> {
    if done % WITHIN == 0 && pending() {
        if let Some(message) = take_pending() {
            return Err(message);
        }
    }
    Ok(())
}

/// How often [`within`] looks: one load of an atomic per 1024 values.
pub const WITHIN: usize = 1024;

/// Before a growth of `bytes` the engine can size: `Err` with the message of a
/// `##Memory` if it would leave the system under the reserve. Nothing is
/// allocated either way.
#[inline]
pub fn admit(bytes: usize) -> Result<(), String> {
    if (bytes as u64) < STEP || !ARMED.load(Relaxed) {
        return Ok(());
    }
    admit_slow(bytes as u64)
}

/// From now on, what this thread asks for raises no `##Memory` in the program:
/// the thread asks [`admit_any`] first, and answers for the refusal itself. The
/// hard line stops the process as from any other.
pub fn answers_for_itself() {
    ITS_OWN.with(|i| i.set(true));
}

/// [`admit`] for a request of any size: `std/web` asks it for what a client
/// sends, which is refused to the client and not raised in the program.
pub fn admit_any(bytes: usize) -> Result<(), String> {
    if ARMED.load(Relaxed) { admit_slow(bytes as u64) } else { Ok(()) }
}

#[cold]
#[inline(never)]
fn admit_slow(bytes: u64) -> Result<(), String> {
    match verdict_now(bytes) {
        None | Some(Verdict::Grant) => Ok(()),
        Some(Verdict::Soft { left, cause, limit, .. }) | Some(Verdict::Hard { left, cause, limit }) => {
            Err(message(Requested::Now(bytes), left, cause, limit))
        }
    }
}

/// `std/mem` (M-5): the function `name`, in bytes, read now. `Err` with the
/// message of a soft `##IO` when the system cannot be read; `None` for a name
/// the module does not have.
pub fn std_call(name: &str) -> Option<Result<i64, String>> {
    let read_or = |f: fn(&Reading) -> u64| -> Result<i64, String> {
        read()
            .map(|r| clamp(f(&r)))
            .ok_or_else(|| format!("mem::{}: the memory of the system cannot be read here", name))
    };
    Some(match name {
        "available" => read_or(|r| r.compressor.map_or(r.available, |c| r.available.min(c))),
        "total" => read_or(|r| r.total),
        "used" => read_or(|r| r.resident),
        "reserve" => Ok(clamp(if ARMED.load(Relaxed) { RESERVE.load(Relaxed) } else { 0 })),
        _ => return None,
    })
}

/// A number of bytes as a Zymbol Int, which holds up to 2^63 − 1.
fn clamp(bytes: u64) -> i64 {
    bytes.min(i64::MAX as u64) as i64
}

/// What a `##Memory` says was asked for.
#[derive(Debug, Clone, Copy)]
enum Requested {
    /// Nothing named: the line was crossed by what is already held.
    Nothing,
    /// A growth of this size, asked for now.
    Now(u64),
    /// A growth of this size foreseen after the one granted (see [`foresee`]).
    Next(u64),
}

/// The message of a `##Memory`: `requested` when the size of the growth is
/// known. Every one starts with "out of memory", which is what
/// `errkind::error_kind_of_message` reads.
fn message(requested: Requested, left: u64, cause: Cause, limit: u64) -> String {
    let reserve = RESERVE.load(Relaxed);
    let max = limit;
    // Each message whole, as the diagnostic inventory reads them.
    match (cause, requested) {
        (Cause::System, Requested::Now(b)) => format!(
            "out of memory: {} more would leave the system {}, under the reserve of {}",
            Size(b), Size(left), Size(reserve)),
        (Cause::System, Requested::Next(b)) => format!(
            "out of memory: the next step, {} more, would leave the system {}, under the reserve of {}",
            Size(b), Size(left), Size(reserve)),
        (Cause::System, Requested::Nothing) => format!(
            "out of memory: the system has {} left, under the reserve of {}",
            Size(left), Size(reserve)),
        (Cause::Max, Requested::Now(b)) => format!(
            "out of memory: {} more would leave {} of the program's limit of {}",
            Size(b), Size(left), Size(max)),
        (Cause::Max, Requested::Next(b)) => format!(
            "out of memory: the next step, {} more, would leave {} of the program's limit of {}",
            Size(b), Size(left), Size(max)),
        (Cause::Max, Requested::Nothing) => format!(
            "out of memory: {} of the program's limit of {} is left",
            Size(left), Size(max)),
        (Cause::Ram, Requested::Now(b)) => format!(
            "out of memory: {} more would leave the RAM {}, under half the reserve of {}; the swap counts, but the system cannot write out pages that fast",
            Size(b), Size(left), Size(reserve)),
        (Cause::Ram, Requested::Next(b)) => format!(
            "out of memory: the next step, {} more, would leave the RAM {}, under half the reserve of {}; the swap counts, but the system cannot write out pages that fast",
            Size(b), Size(left), Size(reserve)),
        (Cause::Ram, Requested::Nothing) => format!(
            "out of memory: the RAM has {} left, under half the reserve of {}; the swap counts, but the system cannot write out pages that fast",
            Size(left), Size(reserve)),
        (Cause::Pressure, Requested::Now(b)) => format!(
            "out of memory: {} more asked for while the system reports memory pressure",
            Size(b)),
        (Cause::Pressure, Requested::Next(b)) => format!(
            "out of memory: the next step, {} more, asked for while the system reports memory pressure",
            Size(b)),
        (Cause::Pressure, Requested::Nothing) => "out of memory: the system reports memory pressure".to_string(),
        (Cause::Compressor, Requested::Now(b)) => format!(
            "out of memory: {} more would leave the memory compressor room for {}, under the reserve of {}",
            Size(b), Size(left), Size(reserve)),
        (Cause::Compressor, Requested::Next(b)) => format!(
            "out of memory: the next step, {} more, would leave the memory compressor room for {}, under the reserve of {}",
            Size(b), Size(left), Size(reserve)),
        (Cause::Compressor, Requested::Nothing) => format!(
            "out of memory: the memory compressor has room for {} left, under the reserve of {}",
            Size(left), Size(reserve)),
    }
}

/// The hard line: print why and end the process with status 1. Called by the
/// allocator, so it builds its line on the stack.
#[cold]
pub fn refuse(bytes: usize) -> ! {
    use std::io::Write;
    let mut buf = StackLine::default();
    let _ = stop_line(
        &mut buf,
        bytes as u64,
        PENDING_LEFT.load(Relaxed),
        Cause::from_u8(PENDING_CAUSE.load(Relaxed)),
        PENDING_LIMIT.load(Relaxed),
        RESERVE.load(Relaxed),
    );
    let _ = std::io::stderr().write_all(buf.as_bytes());
    crate::native::exit(1)
}

/// The line of a stop. `left` is 0 when what was asked for is more than there is.
fn stop_line(buf: &mut StackLine, bytes: u64, left: u64, cause: Cause, limit: u64, reserve: u64) -> fmt::Result {
    if cause == Cause::Max && left == 0 {
        fmt::write(buf, format_args!(
            "error: out of memory: {} more would pass the program's limit of {} — stopped\n",
            Size(bytes), Size(limit)))
    } else if cause == Cause::Max {
        // Short of the wall, inside the margin the kernel does not wait for.
        fmt::write(buf, format_args!(
            "error: out of memory: {} more would leave {} of the program's limit of {}, under its margin of {} — stopped\n",
            Size(bytes), Size(left), Size(limit), Size(own_hard(limit))))
    } else if cause == Cause::Pressure {
        fmt::write(buf, format_args!(
            "error: out of memory: {} more asked for while the system reports critical memory pressure — stopped\n",
            Size(bytes)))
    } else if cause == Cause::Compressor && left == 0 {
        // More than there is: naming the reserve would say "0 B, under half
        // the reserve of 0 B" to whoever set none.
        fmt::write(buf, format_args!(
            "error: out of memory: {} more does not fit in what the memory compressor has left — stopped\n",
            Size(bytes)))
    } else if cause == Cause::System && left == 0 {
        fmt::write(buf, format_args!(
            "error: out of memory: {} more does not fit in what the system has left — stopped\n",
            Size(bytes)))
    } else if cause == Cause::Compressor {
        fmt::write(buf, format_args!(
            "error: out of memory: {} more would leave the memory compressor room for {}, under half the reserve of {} — stopped\n",
            Size(bytes), Size(left), Size(reserve)))
    } else {
        fmt::write(buf, format_args!(
            "error: out of memory: {} more would leave the system {}, under half the reserve of {} — stopped\n",
            Size(bytes), Size(left), Size(reserve)))
    }
}

/// A line of at most 256 bytes, on the stack.
struct StackLine {
    buf: [u8; 256],
    len: usize,
}

impl Default for StackLine {
    fn default() -> Self {
        StackLine { buf: [0; 256], len: 0 }
    }
}

impl StackLine {
    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl fmt::Write for StackLine {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let room = self.buf.len() - self.len;
        let n = s.len().min(room);
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

/// A number of bytes as a person reads it: `310 MiB`, `1.5 GiB`, `12 B`.
#[derive(Debug, Clone, Copy)]
pub struct Size(pub u64);

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
        let mut unit = 0;
        let mut whole = self.0;
        let mut rest = 0u64;
        while whole >= 1024 && unit < UNITS.len() - 1 {
            rest = whole % 1024;
            whole /= 1024;
            unit += 1;
        }
        // One decimal below 10 of a unit, none above: "1.5 GiB", "310 MiB".
        let tenth = rest * 10 / 1024;
        if unit > 0 && whole < 10 && tenth > 0 {
            write!(f, "{}.{} {}", whole, tenth, UNITS[unit])
        } else {
            write!(f, "{} {}", whole, UNITS[unit])
        }
    }
}

/// A size as configuration writes it: bytes, or a number with `KiB`, `MiB`,
/// `GiB` or `TiB`. Spaces between the number and the unit are allowed.
pub fn parse_size(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let digits = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let (num, unit) = t.split_at(digits);
    if num.is_empty() {
        return Err(format!("'{}' is not a size: write a number of bytes, or one with KiB, MiB, GiB or TiB", text));
    }
    let n: u64 = num.parse().map_err(|_| format!("'{}' is too large a size", text))?;
    let shift = match unit.trim() {
        "" | "B" => 0,
        "KiB" => 10,
        "MiB" => 20,
        "GiB" => 30,
        "TiB" => 40,
        other => {
            return Err(format!(
                "'{}' is not a unit Zymbol knows in '{}': write KiB, MiB, GiB or TiB",
                other, text))
        }
    };
    n.checked_mul(1u64 << shift).ok_or_else(|| format!("'{}' is too large a size", text))
}

/// A reserve as configuration writes it: a size, or a percentage of `ram`.
pub fn parse_reserve(text: &str, ram: u64) -> Result<u64, String> {
    let t = text.trim();
    if let Some(p) = t.strip_suffix('%') {
        let pct: u64 = p.trim().parse().map_err(|_| {
            format!("'{}' is not a percentage: write a whole number from 0 to 100, as '10%'", text)
        })?;
        if pct > 100 {
            return Err(format!("'{}' is more than all the memory there is", text));
        }
        return Ok((ram as u128 * pct as u128 / 100) as u64);
    }
    parse_size(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;

    #[test]
    fn with_the_swap_counted_the_ram_alone_raises_under_half_the_reserve() {
        // 10 GiB available with the swap counted, the RAM alone 500 MiB; reserve 800 MiB.
        let with_swap = |ram| Reading { ram, ..r(10 * GIB, 0) };
        assert_eq!(judge(&with_swap(500 * MIB), 800 * MIB, 0, 16 * MIB), Verdict::Grant);
        assert_eq!(judge(&with_swap(300 * MIB), 800 * MIB, 0, 16 * MIB),
            Verdict::Soft { left: 284 * MIB, cause: Cause::Ram, limit: 0, next: 0 });
        // Never a stop: a request larger than the RAM alone is a `##Memory`.
        assert_eq!(judge(&with_swap(300 * MIB), 800 * MIB, 0, GIB),
            Verdict::Soft { left: 0, cause: Cause::Ram, limit: 0, next: 0 });
        // The swap not counted: the RAM is what is available, and nothing changes.
        assert_eq!(judge(&r(300 * MIB, 0), 800 * MIB, 0, 16 * MIB),
            Verdict::Hard { left: 284 * MIB, cause: Cause::System, limit: 0 });
        // A wall crossed by its count still decides first.
        assert_eq!(judge(&Reading { ram: 100 * MIB, ..r(700 * MIB, 0) }, 800 * MIB, 0, 16 * MIB),
            Verdict::Soft { left: 684 * MIB, cause: Cause::System, limit: 0, next: 0 });
    }

    #[test]
    fn a_stop_with_nothing_left_does_not_name_the_reserve() {
        let line = |left, cause, reserve| {
            let mut buf = StackLine::default();
            stop_line(&mut buf, 15 * MIB, left, cause, 0, reserve).unwrap();
            String::from_utf8(buf.as_bytes().to_vec()).unwrap()
        };
        assert_eq!(line(0, Cause::Compressor, 0),
            "error: out of memory: 15 MiB more does not fit in what the memory compressor has left — stopped\n");
        assert_eq!(line(0, Cause::System, 0),
            "error: out of memory: 15 MiB more does not fit in what the system has left — stopped\n");
        // With something left, the reserve is the reason and is named.
        assert_eq!(line(300 * MIB, Cause::System, 716 * MIB),
            "error: out of memory: 15 MiB more would leave the system 300 MiB, under half the reserve of 716 MiB — stopped\n");
    }

    #[test]
    fn the_compressors_room_is_a_wall_of_its_own() {
        // macOS at 76 %: 5 GiB available by its count, the compressor nearly full.
        let room = |c| Reading { compressor: Some(c), ..r(5 * GIB, 0) };
        assert_eq!(judge(&room(40 * GIB), 716 * MIB, 0, 16 * MIB), Verdict::Grant);
        assert_eq!(judge(&room(700 * MIB), 716 * MIB, 0, 16 * MIB),
            Verdict::Soft { left: 684 * MIB, cause: Cause::Compressor, limit: 0, next: 0 });
        assert_eq!(judge(&room(300 * MIB), 716 * MIB, 0, 16 * MIB),
            Verdict::Hard { left: 284 * MIB, cause: Cause::Compressor, limit: 0 });
        // A system wall crossed by its count still decides first.
        assert_eq!(judge(&Reading { compressor: Some(700 * MIB), ..r(300 * MIB, 0) }, 716 * MIB, 0, 16 * MIB),
            Verdict::Hard { left: 284 * MIB, cause: Cause::System, limit: 0 });
        assert!(message(Requested::Now(MIB), 0, Cause::Compressor, 0).starts_with("out of memory"));
        assert_eq!(Cause::from_u8(Cause::Compressor as u8), Cause::Compressor);
    }

    #[test]
    fn the_systems_own_word_on_pressure_is_heard_whatever_the_count() {
        let pressed = |pressure| Reading { pressure, ..r(5 * GIB, 0) };
        assert_eq!(judge(&pressed(PRESSURE_NONE), 716 * MIB, 0, 16 * MIB), Verdict::Grant);
        assert_eq!(judge(&pressed(PRESSURE_WARN), 716 * MIB, 0, 16 * MIB),
            Verdict::Soft { left: 5 * GIB - 16 * MIB, cause: Cause::Pressure, limit: 0, next: 0 });
        assert_eq!(judge(&pressed(PRESSURE_CRITICAL), 716 * MIB, 0, 16 * MIB),
            Verdict::Hard { left: 5 * GIB - 16 * MIB, cause: Cause::Pressure, limit: 0 });
        // A count already over a hard line is that line's stop, and says why.
        assert_eq!(judge(&Reading { pressure: PRESSURE_WARN, ..r(200 * MIB, 0) }, 716 * MIB, 0, 16 * MIB),
            Verdict::Hard { left: 184 * MIB, cause: Cause::System, limit: 0 });
        assert!(message(Requested::Nothing, 0, Cause::Pressure, 0).starts_with("out of memory"));
        assert!(message(Requested::Now(MIB), 0, Cause::Ram, 0).starts_with("out of memory"));
    }

    fn r(available: u64, resident: u64) -> Reading {
        Reading { available, total: 8 * GIB, resident, own_limit: 0, own_room: 0, ram: available, pressure: PRESSURE_NONE, compressor: None }
    }

    #[test]
    fn plenty_is_granted() {
        assert_eq!(judge(&r(4 * GIB, 0), 800 * MIB, 0, 16 * MIB), Verdict::Grant);
    }

    #[test]
    fn under_the_reserve_is_the_soft_line() {
        assert_eq!(
            judge(&r(1000 * MIB, 0), 800 * MIB, 0, 300 * MIB),
            Verdict::Soft { left: 700 * MIB, cause: Cause::System, limit: 0, next: 0 });
    }

    #[test]
    fn under_half_the_reserve_is_the_hard_line() {
        assert_eq!(
            judge(&r(1000 * MIB, 0), 800 * MIB, 0, 700 * MIB),
            Verdict::Hard { left: 300 * MIB, cause: Cause::System, limit: 0 });
    }

    #[test]
    fn a_request_larger_than_everything_is_hard() {
        assert_eq!(
            judge(&r(GIB, 0), 0, 0, 100 * GIB),
            Verdict::Hard { left: 0, cause: Cause::System, limit: 0 });
    }

    #[test]
    fn max_is_a_second_wall_with_its_own_band() {
        // the system has plenty; the program occupies 900 MiB of 1 GiB, and
        // 70 MiB more leave 54 MiB, under an eighth (128 MiB) of its limit
        assert_eq!(
            judge(&r(4 * GIB, 900 * MIB), 800 * MIB, GIB, 70 * MIB),
            Verdict::Soft { left: 54 * MIB, cause: Cause::Max, limit: GIB, next: 0 });
        // well under the limit, a reserve larger than the limit changes nothing
        assert_eq!(judge(&r(4 * GIB, 10 * MIB), 800 * MIB, 64 * MIB, MIB), Verdict::Grant);
    }

    #[test]
    fn max_itself_is_never_crossed() {
        assert_eq!(
            judge(&r(4 * GIB, 900 * MIB), 0, GIB, 200 * MIB),
            Verdict::Hard { left: 0, cause: Cause::Max, limit: GIB });
        // up to its hard margin, two readings (32 MiB) short of it
        assert!(matches!(judge(&r(4 * GIB, 900 * MIB), 0, GIB, 92 * MIB), Verdict::Soft { .. }));
        assert_eq!(
            judge(&r(4 * GIB, 900 * MIB), 0, GIB, 93 * MIB),
            Verdict::Hard { left: 31 * MIB, cause: Cause::Max, limit: GIB });
    }

    #[test]
    fn a_ulimit_is_the_process_s_own_wall_not_the_system_s() {
        // 2 GiB of ulimit, 600 MiB used: the system's reserve of 1.5 GiB does
        // not apply to it — only its own eighth does
        let ul = Reading { own_limit: 2 * GIB, own_room: 1448 * MIB, ..r(11 * GIB, 0) };
        assert_eq!(judge(&ul, 1536 * MIB, 0, 16 * MIB), Verdict::Grant);
        assert_eq!(
            judge(&ul, 1536 * MIB, 0, 1300 * MIB),
            Verdict::Soft { left: 148 * MIB, cause: Cause::Max, limit: 2 * GIB, next: 0 });
        // with a max as well, the tighter of the two
        assert_eq!(
            judge(&ul, 0, GIB, 990 * MIB),
            Verdict::Soft { left: 34 * MIB, cause: Cause::Max, limit: GIB, next: 0 });
    }

    #[test]
    fn a_small_own_wall_keeps_a_band_two_readings_wide() {
        assert_eq!((own_hard(GIB), own_band(GIB)), (32 * MIB, 160 * MIB));
        assert_eq!((own_hard(256 * MIB), own_band(256 * MIB)), (32 * MIB, 96 * MIB));
        assert_eq!((own_hard(128 * MIB), own_band(128 * MIB)), (32 * MIB, 64 * MIB));
        assert_eq!((own_hard(40 * MIB), own_band(40 * MIB)), (10 * MIB, 20 * MIB));
    }

    #[test]
    fn the_worse_wall_decides() {
        // the system is short while the program is far under its limit
        assert_eq!(
            judge(&r(500 * MIB, 10 * MIB), 800 * MIB, 4 * GIB, MIB),
            Verdict::Soft { left: 499 * MIB, cause: Cause::System, limit: 0, next: 0 });
    }

    #[test]
    fn a_reserve_of_zero_never_stops_what_fits() {
        assert_eq!(judge(&r(GIB, 0), 0, 0, GIB - 1), Verdict::Grant);
    }

    #[test]
    fn a_large_growth_is_stopped_one_doubling_early() {
        // 1 GiB granted leaves 3 GiB, over a reserve of 2.5; 2 GiB would leave
        // 2, and that is what the verdict carries, with the 2 GiB that would
        assert_eq!(
            foresee(&r(4 * GIB, 0), 2560 * MIB, 0, GIB),
            Verdict::Soft { left: 2 * GIB, cause: Cause::System, limit: 0, next: 2 * GIB });
        // with room for the next doubling too, nothing is said
        assert_eq!(foresee(&r(8 * GIB, 0), 2560 * MIB, 0, GIB), Verdict::Grant);
        // a small request foresees nothing
        assert_eq!(foresee(&r(4 * GIB, 0), 3900 * MIB, 0, MIB), Verdict::Grant);
    }

    #[test]
    fn sizes_read_as_a_person_writes_them() {
        assert_eq!(parse_size("256MiB"), Ok(256 * MIB));
        assert_eq!(parse_size("4 GiB"), Ok(4 * GIB));
        assert_eq!(parse_size("1024"), Ok(1024));
        assert!(parse_size("4GB").is_err());
        assert!(parse_size("MiB").is_err());
        assert!(parse_size("-1").is_err());
        assert!(parse_size("99999999999TiB").is_err());
    }

    #[test]
    fn a_reserve_may_be_a_percentage() {
        assert_eq!(parse_reserve("10%", 8 * GIB), Ok(8 * GIB / 10));
        assert_eq!(parse_reserve("800MiB", 8 * GIB), Ok(800 * MIB));
        assert!(parse_reserve("101%", 8 * GIB).is_err());
        assert!(parse_reserve("x%", 8 * GIB).is_err());
    }

    #[test]
    fn sizes_print_as_a_person_reads_them() {
        assert_eq!(Size(12).to_string(), "12 B");
        assert_eq!(Size(310 * MIB).to_string(), "310 MiB");
        assert_eq!(Size(3 * GIB / 2).to_string(), "1.5 GiB");
        assert_eq!(Size(16 * GIB).to_string(), "16 GiB");
    }

    #[test]
    fn a_stack_line_is_cut_not_overflowed() {
        let mut l = StackLine::default();
        let long = "x".repeat(400);
        let _ = fmt::write(&mut l, format_args!("{}", long));
        assert_eq!(l.as_bytes().len(), 256);
    }

    #[test]
    fn the_message_names_the_family() {
        let m = message(Requested::Now(GIB), 300 * MIB, Cause::System, 0);
        assert_eq!(crate::errkind::error_kind_of_message(&m), "Memory");
        let m = message(Requested::Next(GIB), 300 * MIB, Cause::Max, GIB);
        assert_eq!(crate::errkind::error_kind_of_message(&m), "Memory");
    }

    #[test]
    fn a_foreseen_growth_is_named_and_never_contradicts_the_line() {
        // 10 MiB left now is over a reserve of 0; the 32 MiB after it is not
        let m = message(Requested::Next(32 * MIB), 0, Cause::System, 0);
        assert!(m.contains("the next step, 32 MiB more, would leave the system 0 B"), "{m}");
    }
}
