// The Lich scheduler: two corpses walking at once.
//
// Ported in shape from Unix V6, /usr/sys/ken/sched.c — the scan over the
// process table for a RUNNABLE corpse, the RUN/SLEEP states, and
// sleep()/wakeup() as the only ways a corpse rests or rises. V6 called the
// scan rund(); our equal-share choice of the first runnable slot replaces
// its nice() priority arithmetic, noted here so nobody mistakes it for
// upstream. The quantum is the gate itself: every int 0x80 hands the CPU
// to the next runnable corpse, so no process ever spins unseen.
// Unix V6 is BSD-licensed since the 2002 Caldera letter; the morgue keeps
// it in donors.toml under [unix-v6].

use crate::cpu::SwitchFrame;

pub const PROC_N: usize = 2;

// V6 proc states, verbatim numbers from /usr/sys/proc.h.
pub const SNONE: u64 = 0; // empty slot
pub const SRUN: u64 = 1; // running or runnable
pub const SSLEEP: u64 = 3; // sleeping, waiting for its board

// Roles a corpse serves. Slot 0 holds the board1 process, slot 1 the board2
// process; the ossuary leaves its role behind when the phantom takes the slot.
pub const ROLE_SEXTON: u64 = 1;
pub const ROLE_OSSUARY: u64 = 2;
pub const ROLE_PHANTOM: u64 = 3;

#[derive(Clone, Copy)]
pub struct Proc {
    pub state: u64, // p_stat in V6
    pub role: u64,
    pub frame: SwitchFrame, // the corpse's interrupted state
}

static mut PROC: [Proc; PROC_N] = [Proc {
    state: SNONE,
    role: 0,
    frame: SwitchFrame {
        gpr: [0; 15],
        rip: 0,
        cs: 0,
        rflags: 0,
        rsp: 0,
        ss: 0,
    },
}; PROC_N];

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

pub fn set_role(slot: usize, role: u64) {
    proc_at(slot).role = role;
}

// summon(): build a fresh interrupt frame for a corpse and mark it runnable.
// The newborn runs on the very next iret (PENDING tells dispatch).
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
    unsafe {
        *core::ptr::addr_of_mut!(CURRENT).as_mut().unwrap() = slot;
        *core::ptr::addr_of_mut!(PENDING).as_mut().unwrap() = true;
    }
}

// sleep(): the V6 way for a corpse to rest until its board calls.
pub fn sleep(slot: usize) {
    proc_at(slot).state = SSLEEP;
}

// wakeup(): the V6 way for a rested corpse to rise.
pub fn wakeup(slot: usize) {
    proc_at(slot).state = SRUN;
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
