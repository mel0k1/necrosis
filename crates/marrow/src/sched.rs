// The Lich scheduler: the procession, eight corpses walking at once.
//
// Ported in shape from Unix V6, /usr/sys/ken/sched.c — the scan over the
// process table for a RUNNABLE corpse, the RUN/SLEEP states, and
// sleep()/wakeup() as the only ways a corpse rests or rises. V6 called the
// scan rund(); our equal-share choice of the first runnable slot replaces
// its nice() priority arithmetic, noted here so nobody mistakes it for
// upstream. The gate yields on int 0x80 and the clock preempts at every
// tick, so no process ever spins unseen. The table itself grew to V6's
// NPROC eight, and the family mechanics came with it: a newborn takes the
// first free slot under its parent, exit lowers the corpse into SZOMB,
// wait reaps it and frees the slot. Unix V6 is BSD-licensed since the
// 2002 Caldera letter; the morgue keeps it in donors.toml under
// [unix-v6].

use core::sync::atomic::{AtomicU64, Ordering};

use crate::cpu::SwitchFrame;
use crate::vm;

pub const PROC_N: usize = 8;
pub const TICK_HZ: u64 = 60;

// V6 proc states, verbatim numbers from /usr/sys/proc.h.
pub const SNONE: u64 = 0; // empty slot
pub const SRUN: u64 = 1; // running or runnable
pub const SSLEEP: u64 = 2; // sleeping, waiting for its board or its child
pub const SZOMB: u64 = 4; // dead, waiting for its parent to reap it

// Roles a corpse serves. Slot 0 holds the board1 process, slot 1 the
// board2 process; the acolyte takes the first free slot the procession
// hands it.
pub const ROLE_SEXTON: u64 = 1;
pub const ROLE_OSSUARY: u64 = 2;
pub const ROLE_PHANTOM: u64 = 3;
pub const ROLE_ACOLYTE: u64 = 4;
pub const ROLE_GRAFT: u64 = 5;

#[derive(Clone, Copy)]
pub struct Proc {
    pub state: u64, // p_stat in V6
    pub role: u64,
    pub parent: u64, // p_ppid in V6: the slot that spawned this corpse
    pub status: u64, // what exit() wrote, read by wait()
    pub alarm: u64, // the tick this corpse rises on, zero for an event sleep
    pub span: u64,  // the nap it asked for, ticks
    pub cr3: u64,   // the ground this corpse walks on
    pub frame: SwitchFrame, // the corpse's interrupted state
}

// A corpse as the phoenix carries it through death: the whole slot, frozen.
#[derive(Clone, Copy)]
pub struct CryptProc {
    pub state: u64,
    pub role: u64,
    pub parent: u64,
    pub status: u64,
    pub alarm: u64,
    pub span: u64,
    pub cr3: u64,
    pub frame: SwitchFrame,
}

const EMPTY_PROC: Proc = Proc {
    state: SNONE,
    role: 0,
    parent: 0,
    status: 0,
    alarm: 0,
    span: 0,
    cr3: 0,
    frame: SwitchFrame {
        gpr: [0; 15],
        rip: 0,
        cs: 0,
        rflags: 0,
        rsp: 0,
        ss: 0,
    },
};

static mut PROC: [Proc; PROC_N] = [EMPTY_PROC; PROC_N];

static TICKS: AtomicU64 = AtomicU64::new(0);

static mut CURRENT: usize = 0;
static mut PENDING: bool = false; // a summon happened, run the newborn next

fn proc_at(slot: usize) -> &'static mut Proc {
    let arr = unsafe { core::ptr::addr_of_mut!(PROC).as_mut().unwrap() };
    &mut arr[slot]
}

pub fn current() -> usize {
    unsafe { *core::ptr::addr_of!(CURRENT).as_ref().unwrap() }
}

pub fn role_of(slot: usize) -> u64 {
    proc_at(slot).role
}

// state_of(): the autopsy reads the V6 p_stat straight from the table.
pub fn state_of(slot: usize) -> u64 {
    proc_at(slot).state
}

pub fn cr3_of(slot: usize) -> u64 {
    proc_at(slot).cr3
}

pub fn set_role(slot: usize, role: u64) {
    proc_at(slot).role = role;
}

// summon(): build a fresh interrupt frame for a corpse and mark it runnable.
// The newborn runs on the very next iret (PENDING tells dispatch) and walks
// on the address space the kernel holds right now — the procession builds
// the newborn's own ground before calling this.
pub fn summon(slot: usize, entry: u64, stack_top: u64, rflags: u64, arg: u64) {
    let p = proc_at(slot);
    p.frame.gpr = [0; 15];
    p.frame.gpr[4] = arg; // rdi: the newborn wakes with its board address
    p.frame.rip = entry;
    p.frame.cs = crate::cpu::USER_CODE as u64;
    p.frame.rflags = rflags;
    p.frame.rsp = stack_top;
    p.frame.ss = crate::cpu::USER_DATA as u64;
    p.state = SRUN;
    p.parent = 0;
    p.status = 0;
    p.cr3 = vm::cr3_value();
    unsafe {
        *core::ptr::addr_of_mut!(CURRENT).as_mut().unwrap() = slot;
        *core::ptr::addr_of_mut!(PENDING).as_mut().unwrap() = true;
    }
}

// set_parent(): the procession records who called the birth, so wait()
// knows whose zombie this is.
pub fn set_parent(slot: usize, parent: usize) {
    proc_at(slot).parent = parent as u64;
}

// find_free(): the V6 scan for an empty slot, lowest first.
pub fn find_free() -> Option<usize> {
    for slot in 0..PROC_N {
        if proc_at(slot).state == SNONE {
            return Some(slot);
        }
    }
    None
}

// bury(): exit() lowers the corpse into SZOMB and leaves its status where
// the parent's wait() will find it.
pub fn bury(slot: usize, status: u64) {
    let p = proc_at(slot);
    p.state = SZOMB;
    p.status = status;
    p.alarm = 0;
    p.span = 0;
}

// find_zombie(): wait()'s scan — the first SZOMB corpse this parent raised.
pub fn find_zombie(parent: usize) -> Option<(usize, u64)> {
    for slot in 0..PROC_N {
        let p = proc_at(slot);
        if p.state == SZOMB && p.parent == parent as u64 {
            return Some((slot, p.status));
        }
    }
    None
}

// reap(): wait() takes the remains. The slot returns to SNONE whole —
// no corpse, no role, no parent, no status.
pub fn reap(slot: usize) {
    let p = proc_at(slot);
    p.state = SNONE;
    p.role = 0;
    p.parent = 0;
    p.status = 0;
    p.alarm = 0;
    p.span = 0;
}

// sleep(): the V6 way for a corpse to rest until its board calls.
pub fn sleep(slot: usize) {
    let p = proc_at(slot);
    p.state = SSLEEP;
    p.alarm = 0;
    p.span = 0;
}

// sleep_ticks(): a timed rest, the V6 alarm bookkeeping from clock(): the
// corpse states its span in ticks and clock_wake raises it when the count
// runs out.
pub fn sleep_ticks(slot: usize, span: u64) {
    let p = proc_at(slot);
    p.state = SSLEEP;
    p.alarm = ticks() + span;
    p.span = span;
}

// wakeup(): the V6 way for a rested corpse to rise. An alarm sleeper is
// not disturbed: its rest belongs to the clock.
pub fn wakeup(slot: usize) {
    let p = proc_at(slot);
    if p.state == SSLEEP && p.alarm == 0 {
        p.state = SRUN;
    }
}

// wake_role(): the IRQ line calls, every sleeping corpse of that role
// rises.
pub fn wake_role(role: u64) {
    for slot in 0..PROC_N {
        let p = proc_at(slot);
        if p.role == role && p.state == SSLEEP && p.alarm == 0 {
            p.state = SRUN;
        }
    }
}

// tick_wake(): clock() itself, the V6 scan over the alarms. Woken spans
// land in `spans` for the caller to announce.
pub fn tick_wake(now: u64, spans: &mut [u64; PROC_N]) -> usize {
    let mut woken = 0;
    for slot in 0..PROC_N {
        spans[slot] = 0;
        let p = proc_at(slot);
        if p.state == SSLEEP && p.alarm != 0 && now >= p.alarm {
            spans[slot] = p.span;
            p.alarm = 0;
            p.span = 0;
            p.state = SRUN;
            woken += 1;
        }
    }
    woken
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

pub fn advance_tick() -> u64 {
    TICKS.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn set_ticks(value: u64) {
    TICKS.store(value, Ordering::Relaxed);
}

// seal(): the phoenix's last read of the table, straight into the crypt.
pub fn seal(procs: &mut [CryptProc; PROC_N], c_current: &mut u64) {
    for i in 0..PROC_N {
        let p = proc_at(i);
        procs[i] = CryptProc {
            state: p.state,
            role: p.role,
            parent: p.parent,
            status: p.status,
            alarm: p.alarm,
            span: p.span,
            cr3: p.cr3,
            frame: p.frame,
        };
    }
    *c_current = current() as u64;
}

// amnesia(): the death. The table is erased to SNONE — no corpse, no role,
// no register survives.
pub fn amnesia() {
    for i in 0..PROC_N {
        *proc_at(i) = EMPTY_PROC;
    }
    unsafe {
        *core::ptr::addr_of_mut!(CURRENT).as_mut().unwrap() = 0;
        *core::ptr::addr_of_mut!(PENDING).as_mut().unwrap() = false;
    }
}

// resurrect(): the rise. The table walks again exactly as the dead kernel
// left it — same slots, same roles, same saved registers.
pub fn resurrect(procs: &[CryptProc; PROC_N], current: usize) {
    for i in 0..PROC_N {
        let p = proc_at(i);
        p.state = procs[i].state;
        p.role = procs[i].role;
        p.parent = procs[i].parent;
        p.status = procs[i].status;
        p.alarm = procs[i].alarm;
        p.span = procs[i].span;
        p.cr3 = procs[i].cr3;
        p.frame = procs[i].frame;
    }
    unsafe {
        *core::ptr::addr_of_mut!(CURRENT).as_mut().unwrap() = current;
        *core::ptr::addr_of_mut!(PENDING).as_mut().unwrap() = false;
    }
}

pub fn save(slot: usize, frame: &SwitchFrame) {
    let p = proc_at(slot);
    p.frame.gpr = frame.gpr;
    p.frame.rip = frame.rip;
    p.frame.cs = frame.cs;
    p.frame.rflags = frame.rflags;
    p.frame.rsp = frame.rsp;
    p.frame.ss = frame.ss;
}

pub fn frame_of(slot: usize) -> &'static SwitchFrame {
    &proc_at(slot).frame
}

// frame_mut(): the gates write the answer straight into the corpse's
// saved registers — rax for a spawn's child slot, rax and rdx for a
// wait's status and slot.
pub fn frame_mut(slot: usize) -> &'static mut SwitchFrame {
    &mut proc_at(slot).frame
}

// rund(): the V6 scan over the process table for a runnable corpse,
// round-robin from `after`. The chosen corpse becomes the current one —
// the next yield must land in ITS slot. Falls back to `after` itself when
// nothing else is runnable — a lone corpse keeps the CPU.
pub fn pick(after: usize) -> usize {
    for i in 1..=PROC_N {
        let s = (after + i) % PROC_N;
        if proc_at(s).state == SRUN {
            unsafe {
                *core::ptr::addr_of_mut!(CURRENT).as_mut().unwrap() = s;
            }
            return s;
        }
    }
    after
}

pub fn take_pending() -> bool {
    unsafe {
        let pending = core::ptr::addr_of_mut!(PENDING).as_mut().unwrap();
        let was = *pending;
        *pending = false;
        was
    }
}
