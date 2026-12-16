// Phoenix: marrow dies and rises over its living corpses.
//
// The restart is EROS's idea in shape only (the KeyKOS lineage, GPL — not a
// line crossed over, the morgue keeps them under [keykos-eros]): kernel
// state is small and disposable, userland is the treasure. At the bell
// marrow seals a snapshot into the crypt, erases every organ it owns —
// GDT, IDT, TSS, heap, process table, counters, console cursor — and
// rebuilds all of it from the crypt alone. The page tables, the boards,
// the vault and the corpses' pages are the graveyard's ground: the kernel
// dies on it, never of it. The corpses never wake.

use core::sync::atomic::Ordering;

use crate::boot;
use crate::cpu;
use crate::sched::{self, CryptProc};
use crate::{console, vm};

pub const CRYPT_ADDR: u64 = 0x2800_0000;
const CRYPT_MAGIC: u64 = 0x5048_4e58; // "PHNX"
pub const DEATH_N: usize = 8;

// One death, as the morgue's book keeps it: who rang, what the corpse was
// doing when it dropped, how many rises it had already served. The kernel
// is forbidden from keeping this in its own organs — the book lives in the
// crypt alone, so every autopsy reads it back from the graveyard's ground.
#[derive(Clone, Copy)]
pub struct Death {
    pub key: u64,
    pub bell: u64,
    pub step: u64,
    pub ossuary_step: u64,
    pub lich: u64,
    pub cursor: u64,
    pub rises: u64,
}

// Everything the risen marrow needs, and nothing else. Sealed at the bell,
// read after the ash.
#[repr(C)]
pub struct Crypt {
    pub magic: u64,
    pub rebirths: u64,
    pub hhdm: u64,
    pub cr3: u64,
    pub k_holes_n: u64,
    pub k_holes: [(u64, u64); 32],
    pub l_holes_n: u64,
    pub l_holes: [(u64, u64); 8],
    pub fb: u64,
    pub fb_rev: u64,
    pub gate_top: u64,
    pub board1: u64,
    pub board2: u64,
    pub board3: u64,
    pub board4: u64,
    pub board5: u64,
    pub step: u64,
    pub ossuary_step: u64,
    pub acolyte_step: u64,
    pub lich: u64,
    pub ticks: u64,
    pub score_a: [u8; 20],
    pub cursor: u64,
    pub current: u64,
    pub procs: [CryptProc; sched::PROC_N],
    pub deaths_n: u64,
    pub deaths: [Death; DEATH_N],
}

const _: () = assert!(core::mem::size_of::<Crypt>() <= 4096);

// init(): a fresh grave. At boot the crypt page must start empty — the
// machine leaves all kinds of things lying around, and the morgue's book
// must not read them as deaths. The rise never calls this: the book has
// to outlive the kernel that wrote it.
pub fn init() {
    let base = CRYPT_ADDR + crate::vm::hhdm();
    unsafe {
        core::ptr::write_bytes(base as *mut u8, 0, 0x1000);
    }
}

// The bell: the phantom rang it, the kernel dies in the middle of a
// dispatch — and finishes the very same dispatch as the new marrow.
pub fn toll(key: u8, bell: u64) {
    console::write(b"phoenix: the bell tolls, marrow dies\n");
    seal(key, bell);
    sched::amnesia();
    crate::wipe_statics();
    console::amnesia();
    cpu::amnesia();
    vm::amnesia();
    console::serial(b"phoenix: the marrow is ash\n");
    rise();
}

// seal(): the last breath. Everything rise() will need lands in the crypt
// before the first organ is erased — and the morgue's book gets one more
// line, written while the writer still exists.
fn seal(key: u8, bell: u64) {
    let c = unsafe { crypt_mut() };
    c.hhdm = vm::hhdm();
    c.cr3 = vm::cr3_value();
    let (kn, ln) = vm::seal_holes(&mut c.k_holes, &mut c.l_holes);
    c.k_holes_n = kn as u64;
    c.l_holes_n = ln as u64;
    c.cursor = console::cursor() as u64;
    sched::seal(&mut c.procs, &mut c.current);
    crate::seal_statics(c);
    let at = c.deaths_n as usize;
    if at < DEATH_N {
        c.deaths[at] = Death {
            key: key as u64,
            bell,
            step: c.step,
            ossuary_step: c.ossuary_step,
            lich: c.lich,
            cursor: c.cursor,
            rises: c.rebirths,
        };
        c.deaths_n += 1;
    }
    c.magic = CRYPT_MAGIC;
}

// rise(): the rebirth. The higher-half base is the machine's constant, not
// the kernel's organ — the crypt is found through it, everything else is
// restored from the crypt alone. No TLB shadow of the dead kernel survives.
fn rise() {
    let hhdm = boot::hhdm().unwrap_or(0);
    let c = unsafe { ((CRYPT_ADDR + hhdm) as *mut Crypt).as_mut().unwrap() };
    if c.magic != CRYPT_MAGIC || c.hhdm != hhdm {
        console::serial(b"phoenix: the crypt lies, no rising\n");
        boot::halt();
    }
    let kn = c.k_holes_n as usize;
    let ln = c.l_holes_n as usize;
    vm::revive(c.hhdm, c.cr3, &c.k_holes[..kn], &c.l_holes[..ln]);
    cpu::init();
    cpu::init_pic();
    cpu::init_apic();
    cpu::init_pit();
    if c.fb == 0 {
        console::serial(b"phoenix: no screen in the crypt\n");
    } else {
        let fb = unsafe { &*(c.fb as *const boot::Framebuffer) };
        console::revive(fb, c.fb_rev, c.cursor as usize);
    }
    cpu::set_kernel_stack(c.gate_top);
    sched::resurrect(&c.procs, c.current as usize);
    crate::revive_statics(c);
    c.rebirths += 1;
    let mut buf = [0u8; 21];
    console::write(b"phoenix: rise ");
    console::write(decimal(c.rebirths, &mut buf));
    console::write(b", the corpses never woke\n");
    vault_report();
}

// The ground must have kept the vault: walk the surviving page tables and
// read the first buried block straight out of physical memory.
fn vault_report() {
    let pte = vm::dump_pte(vm::OSSUARY_ADDR + 0x1000);
    let phys = pte & vm::PT_ADDR_MASK;
    let kept = phys != 0
        && unsafe {
            let base = (phys + vm::hhdm()) as *const u8;
            let body = core::slice::from_raw_parts(base, crate::OSSUARY_BLOCK_A.len());
            body == crate::OSSUARY_BLOCK_A
        };
    if kept {
        console::write(b"phoenix: the vault kept its dead\n");
    } else {
        console::write(b"phoenix: the vault is ash, the graves are gone\n");
        boot::halt();
    }
}

// book_exit(): the morgue's book grows a line from inside a living corpse.
// exit() buries its own slot and writes the record here — the same ledger
// the phoenix seals its deaths into, the key says who died and why.
pub fn book_exit(status: u64) {
    let c = unsafe { crypt_mut() };
    let at = c.deaths_n as usize;
    if at >= DEATH_N {
        return;
    }
    c.deaths[at] = Death {
        key: b'x' as u64,
        bell: status,
        step: crate::STEP.load(Ordering::Relaxed),
        ossuary_step: crate::OSSUARY_STEP.load(Ordering::Relaxed),
        lich: crate::LICH.load(Ordering::Relaxed),
        cursor: crate::console::cursor() as u64,
        rises: c.rebirths,
    };
    c.deaths_n += 1;
}

// ledger(): the morgue's book, read by a living corpse — this is the
// autopsy's death history. The crypt outlived every kernel that died
// into it; the lines are still there.
pub fn ledger() -> (u64, [Death; DEATH_N]) {
    let c = unsafe {
        ((CRYPT_ADDR + crate::vm::hhdm()) as *const Crypt)
            .as_ref()
            .unwrap()
    };
    (c.deaths_n, c.deaths)
}

// rebirths(): how many times this body has already risen. A counter organ
// the autopsy shows with the rest.
pub fn rebirths() -> u64 {
    let c = unsafe {
        ((CRYPT_ADDR + crate::vm::hhdm()) as *const Crypt)
            .as_ref()
            .unwrap()
    };
    c.rebirths
}

fn decimal(mut v: u64, buf: &mut [u8; 21]) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    &buf[i..]
}

unsafe fn crypt_mut() -> &'static mut Crypt {
    ((CRYPT_ADDR + vm::hhdm()) as *mut Crypt).as_mut().unwrap()
}
