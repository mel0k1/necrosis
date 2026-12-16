// Autopsy: the living corpse opens itself and shows its organs.
//
// The idea — a kernel that can be cut open on request, mid-flight, while
// its processes keep walking — is Mach's (the morgue keeps it under
// [mach]); no dead system ever shipped the practice, so every line here
// is our own. The organs shown are the ones the kernel actually has: the
// V6 process table, the frozen frames, the page records, the boards, the
// counters — and, from the crypt, the morgue's book of deaths.

use core::sync::atomic::Ordering;

use seance::transport::Board;

use crate::console;
use crate::phoenix;
use crate::sched;
use crate::vm;

// The organs that live at known addresses. stack1/stack2 are the topmost
// allocated pages — the stacks grow downward from STACK_TOP/STACK2_TOP.
// sepulcher is the driver's ground: the handover page the phantom reads
// at birth, with the virtqueue and its DMA slots behind it.
const ORGAN_VAS: [(u64, &[u8]); 12] = [
    (0x40_0000, b"sexton"),
    (0x80_0000, b"phantom"),
    (0xC0_0000, b"ossuary"),
    (0x5fff_f000, b"stack2"),
    (0x6fff_f000, b"stack1"),
    (0x3000_0000, b"board1"),
    (0x3100_0000, b"board2"),
    (0x3200_0000, b"vault"),
    (0x3400_0000, b"sepulcher"),
    (0x3600_0000, b"board4"),
    (0x3700_0000, b"board5"),
    (0x3800_0000, b"board6"),
];

// open(): the incision. The kernel walks its own organs in place and
// reads the death history out of the crypt. Everything prints through the
// console — screen and COM1 — so the seance witnesses both see it.
pub fn open(key: u8, bell: u64) {
    console::clear();
    console::write(b"autopsy: the corpse opens itself, rung by ");
    let mut k = [0u8; 1];
    k[0] = key;
    console::write(&k);
    console::write(b":");
    put_num(bell);
    console::write(b"\n");
    organ_table();
    organ_pages();
    organ_boards();
    organ_counters(bell);
    organ_deaths();
    organ_graves();
}

fn state_name(state: u64) -> &'static [u8] {
    match state {
        sched::SNONE => b"none",
        sched::SRUN => b"run",
        sched::SSLEEP => b"sleep",
        sched::SZOMB => b"zomb",
        _ => b"none",
    }
}

fn role_name(role: u64) -> &'static [u8] {
    match role {
        sched::ROLE_SEXTON => b"sexton",
        sched::ROLE_OSSUARY => b"ossuary",
        sched::ROLE_PHANTOM => b"phantom",
        sched::ROLE_ACOLYTE => b"acolyte",
        sched::ROLE_GRAFT => b"graft",
        _ => b"none",
    }
}

// organ_table(): the V6 process table, read while it is alive — state and
// role per slot, then the frozen frame: where the corpse stands (rip,
// rsp) and what it carries (rax, rdi, rflags).
fn organ_table() {
    console::write(b"autopsy: the process table\n");
    for slot in 0..sched::PROC_N {
        let frame = sched::frame_of(slot);
        console::write(b"slot ");
        put_num(slot as u64);
        console::write(b": ");
        console::write(state_name(sched::state_of(slot)));
        console::write(b" ");
        console::write(role_name(sched::role_of(slot)));
        console::write(b" rip=");
        put_hex(frame.rip);
        console::write(b" rsp=");
        put_hex(frame.rsp);
        console::write(b"\n");
        console::write(b"slot ");
        put_num(slot as u64);
        console::write(b": rax=");
        put_hex(frame.gpr[0]);
        console::write(b" rdi=");
        put_hex(frame.gpr[4]);
        console::write(b" fl=");
        put_hex(frame.rflags);
        console::write(b"\n");
    }
}

// organ_pages(): the page records. Each known organ is looked up in the
// live page tables and its leaf entry shown — physical frame and the
// P/W/U/NX bits. An organ with no record reads "none".
fn organ_pages() {
    console::write(b"autopsy: page records\n");
    for (va, name) in ORGAN_VAS {
        console::write(b"ptes: ");
        console::write(name);
        console::write(b" va=");
        put_hex(va);
        let pte = vm::dump_pte(va);
        console::write(b" pa=");
        put_hex(pte & vm::PT_ADDR_MASK);
        console::write(b" fl=");
        if (pte >> 48) == 0xDEAD {
            console::write(b"none");
        } else {
            if pte & 1 != 0 {
                console::write(b"P");
            } else {
                console::write(b"-");
            }
            if pte & 2 != 0 {
                console::write(b"W");
            } else {
                console::write(b"-");
            }
            if pte & 4 != 0 {
                console::write(b"U");
            } else {
                console::write(b"-");
            }
            if pte & (1 << 63) != 0 {
                console::write(b"N");
            } else {
                console::write(b"x");
            }
        }
        console::write(b"\n");
    }
}

// organ_boards(): all ouija boards with their ring cursors — where the
// questions and answers stand right now.
fn organ_boards() {
    console::write(b"autopsy: the boards\n");
    board_line(1, crate::board_ref());
    board_line(2, crate::board2_ref());
    board_line(3, crate::board3_ref());
    board_line(4, crate::board4_ref());
    board_line(5, crate::board5_ref());
    board_line(6, crate::board6_ref());
    board_line(7, crate::board7_ref());
    board_line(8, crate::board8_ref());
}

fn board_line(n: u64, board: Option<&Board>) {
    console::write(b"board ");
    put_num(n);
    match board {
        Some(board) => {
            console::write(b": req ");
            put_num(board.req.head.load(Ordering::Acquire));
            console::write(b"/");
            put_num(board.req.tail.load(Ordering::Acquire));
            console::write(b" rsp ");
            put_num(board.rsp.head.load(Ordering::Acquire));
            console::write(b"/");
            put_num(board.rsp.tail.load(Ordering::Acquire));
        }
        // A reaped board's page went back to the holes; the slot itself
        // stays on the table, shown as the zeros it honestly holds.
        None => console::write(b": req 0/0 rsp 0/0 (the page is gone)"),
    }
    console::write(b"\n");
}

// organ_counters(): the counters as the corpse holds them at the moment
// of the cut, plus how many rises it has already served.
fn organ_counters(bell: u64) {
    let (step, ossuary_step, lich) = crate::organ_counters();
    console::write(b"autopsy: counters step=");
    put_num(step);
    console::write(b" ossuary=");
    put_num(ossuary_step);
    console::write(b" lich=");
    put_num(lich);
    console::write(b" rises=");
    put_num(phoenix::rebirths());
    console::write(b" current=");
    put_num(sched::current() as u64);
    console::write(b" cursor=");
    put_num(console::cursor() as u64);
    console::write(b" bells=");
    put_num(bell);
    console::write(b" ticks=");
    put_num(sched::ticks());
    console::write(b"\n");
}

// organ_deaths(): the history of deaths, read out of the crypt. This is
// the organ the kernel does not own — it died into that ground, the
// ground kept the book.
fn organ_deaths() {
    let (n, deaths) = phoenix::ledger();
    if n == 0 {
        console::write(b"autopsy: deaths: none on record\n");
        return;
    }
    console::write(b"autopsy: deaths: ");
    put_num(n);
    console::write(b" on record\n");
    let shown = n.min(phoenix::DEATH_N as u64);
    for i in 0..shown {
        let d = deaths[i as usize];
        console::write(b"death ");
        put_num(i + 1);
        console::write(b": bell=");
        let mut k = [0u8; 1];
        k[0] = d.key as u8;
        console::write(&k);
        console::write(b":");
        put_num(d.bell);
        console::write(b" step=");
        put_num(d.step);
        console::write(b" ossuary=");
        put_num(d.ossuary_step);
        console::write(b" lich=");
        put_num(d.lich);
        console::write(b" rises=");
        put_num(d.rises);
        console::write(b" cursor=");
        put_num(d.cursor);
        console::write(b"\n");
    }
}

// organ_graves(): the donors, read from the book compiled into the
// kernel. The corpse names every grave it was dug out from — the last
// section of the autopsy, and the whole point of 1.0.
fn organ_graves() {
    console::write(b"autopsy: the graves\n");
    crate::pedigree::graves();
}

fn put_hex(v: u64) {
    let mut buf = [0u8; 16];
    let mut i = buf.len();
    let mut v = v;
    if v == 0 {
        i -= 1;
        buf[i] = b'0';
    }
    while v != 0 {
        i -= 1;
        let digit = (v & 15) as usize;
        buf[i] = if digit < 10 {
            b'0' + digit as u8
        } else {
            b'a' + (digit - 10) as u8
        };
        v >>= 4;
    }
    console::write(b"0x");
    console::write(&buf[i..]);
}

fn put_num(mut v: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    if v == 0 {
        i -= 1;
        buf[i] = b'0';
    }
    while v != 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    console::write(&buf[i..]);
}
