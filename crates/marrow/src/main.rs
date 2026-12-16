#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use charnel::Holes;
use seance::transport::Board;
use seance::{encode_tagged, decode_reply_tagged, Message, VERSION_9P};

mod autopsy;
mod boot;
mod console;
mod cpu;
mod font;
mod pedigree;
mod phoenix;
mod sched;
mod vm;

static SEXTON: &[u8] = include_bytes!(env!("SEXTON_BIN_PATH"));
static PHANTOM: &[u8] = include_bytes!(env!("PHANTOM_BIN_PATH"));
static OSSUARY: &[u8] = include_bytes!(env!("OSSUARY_BIN_PATH"));
static GRAFT: &[u8] = include_bytes!(env!("GRAFT_BIN_PATH"));
static STEP: AtomicU64 = AtomicU64::new(1);
static BOARD_FRAME: AtomicU64 = AtomicU64::new(0);
static BOARD2_FRAME: AtomicU64 = AtomicU64::new(0);
static OSSUARY_STEP: AtomicU64 = AtomicU64::new(1);
static GRAFT_STEP: AtomicU64 = AtomicU64::new(1);
static GRAFT_GO: AtomicBool = AtomicBool::new(false);
static LICH: AtomicU64 = AtomicU64::new(0);
static GATE_TOP: AtomicU64 = AtomicU64::new(0);
static BOARD3_FRAME: AtomicU64 = AtomicU64::new(0);
static BOARD4_FRAME: AtomicU64 = AtomicU64::new(0);
static BOARD5_FRAME: AtomicU64 = AtomicU64::new(0);
static BOARD6_FRAME: AtomicU64 = AtomicU64::new(0);
static BOARD7_FRAME: AtomicU64 = AtomicU64::new(0);
static BOARD8_FRAME: AtomicU64 = AtomicU64::new(0);
static ACOLYTE_STEP: AtomicU64 = AtomicU64::new(1);
static REAPED: AtomicBool = AtomicBool::new(false);
// The helper's first question is asked once, not "while the wire looks
// quiet": a tick can catch the acolyte between eating the ask and
// posting the answer, and a quiet ring is not an unasked question.
static HELPER_ASKED: AtomicBool = AtomicBool::new(false);
// The sepulcher round: zero when idle, 1.. a burial in flight, 101.. an
// exhumation in flight. The phantom drives it, one VRPC at a time.
static SEP: AtomicU64 = AtomicU64::new(0);
static mut SEP_SCORE_A: [u8; 20] = [0; 20];
static mut SEP_SCORE_B: [u8; 20] = [0; 20];
// The swapper's yard: the page in flight, its chunks' scores, and the
// pit where faulted corpses wait for their ground to come home.
static mut SWAP_STAGE: [u8; 4096] = [0; 4096];
static mut SWAP_SCORES: [[u8; 20]; 3] = [[0; 20]; 3];
static mut SWAP_PAGE_SCORE: [u8; 20] = [0; 20];
static mut SWAP_SPACE: u64 = 0;
static mut SWAP_VADDR: u64 = 0;
static mut SWAP_FLAGS: u64 = 0;
static mut SWAP_FRAME: u64 = 0;
static mut SWAP_SLOT: usize = 0;
static mut SWAP_ENTRY: usize = 0;
const SWAP_Q_N: usize = 8;
static mut SWAP_Q: [(usize, u64, u64, usize); SWAP_Q_N] = [(0, 0, 0, 0); SWAP_Q_N];
static mut SWAP_Q_HEAD: usize = 0;
static mut SWAP_Q_TAIL: usize = 0;

fn ring_state(board: &Board) {
    write_num(board.req.head.load(Ordering::Acquire));
    console::write(b"/");
    write_num(board.req.tail.load(Ordering::Acquire));
    console::write(b"/");
    write_num(board.rsp.head.load(Ordering::Acquire));
    console::write(b"/");
    write_num(board.rsp.tail.load(Ordering::Acquire));
}
static mut OSSUARY_SCORE_A: [u8; 20] = [0; 20];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    boot::prepare();
    let mut attached = false;
    if let Some(framebuffer) = boot::framebuffer() {
        console::attach(framebuffer, boot::framebuffer_revision());
        attached = true;
    }
    console::write(b"necrosis 1.3.0 x86_64\n");
    console::write(b"requiem: the corpse breathes on its own\n");
    if !attached {
        console::write(b"no screen, the seance goes on voices only\n");
    }
    pedigree::manifest();
    vm::init();
    phoenix::init();
    cpu::init();
    cpu::init_pic();
    cpu::init_apic();
    cpu::init_pit();
    let frame = match vm::alloc_board(vm::BOARD_ADDR) {
        Some(frame) => frame,
        None => {
            console::serial(b"ouija: no page for the board\n");
            boot::halt();
        }
    };
    BOARD_FRAME.store(frame, Ordering::Release);
    unsafe {
        (*((frame + vm::hhdm()) as *mut Board)).init();
    }
    let board = unsafe { &*((frame + vm::hhdm()) as *const Board) };
    console::serial(b"ouija: board on a page in ring 3\n");
    // The sepulcher wires go up with the first one: the file board the
    // phantom serves, the VRPC board the kernel drives its rounds on, and
    // the vault board the keeper serves its cache round on. The key wire
    // stays the phantom's alone — a board is one conversation.
    for (addr, slot) in [
        (vm::BOARD4_ADDR, &BOARD4_FRAME),
        (vm::BOARD5_ADDR, &BOARD5_FRAME),
        (vm::BOARD6_ADDR, &BOARD6_FRAME),
        (vm::BOARD8_ADDR, &BOARD8_FRAME),
    ] {
        let wire = match vm::alloc_board(addr) {
            Some(wire) => wire,
            None => {
                console::serial(b"ouija: no page for the sepulcher wire\n");
                boot::halt();
            }
        };
        slot.store(wire, Ordering::Release);
        unsafe {
            (*((wire + vm::hhdm()) as *mut Board)).init();
        }
    }
    let entry = match vm::load_elf(SEXTON) {
        Some(entry) => entry,
        None => {
            console::serial(b"sexton: unreadable corpse\n");
            boot::halt();
        }
    };
    if !vm::alloc_stack_at(vm::STACK_TOP) {
        console::serial(b"sexton: no stack to rise on\n");
        boot::halt();
    }
    // The gate runs two corpses' handlers on one stack: give it four
    // pages. Frames descend from the ceiling now, so the last one is
    // the lowest and the stack opens exactly under its own four pages.
    let mut gate_base = 0u64;
    for _ in 0..4 {
        gate_base = match vm::alloc_frame() {
            Some(frame) => frame,
            None => {
                console::serial(b"cpu: no stack for the gate\n");
                boot::halt();
            }
        };
    }
    cpu::set_kernel_stack(gate_base + 0x4000 + vm::hhdm());
    GATE_TOP.store(gate_base + 0x4000 + vm::hhdm(), Ordering::Release);
    let call = encode_tagged(
        1,
        &Message::Version {
            msize: seance::transport::SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
    );
    sched::set_role(0, sched::ROLE_SEXTON);
    sched::summon(0, entry, vm::STACK_TOP, 0x202, vm::BOARD_ADDR);
    if !board.post(&board.req, &call) {
        console::serial(b"ouija: the first question would not land\n");
        boot::halt();
    }
    console::write(b"seance: calling the gravekeeper\n");
    cpu::enter_user(entry, vm::STACK_TOP, vm::BOARD_ADDR);
}

pub(crate) fn board2_ref() -> Option<&'static Board> {
    let frame_phys = BOARD2_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

pub(crate) fn board_ref() -> Option<&'static Board> {
    let frame_phys = BOARD_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

pub(crate) fn board3_ref() -> Option<&'static Board> {
    let frame_phys = BOARD3_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

pub(crate) fn board4_ref() -> Option<&'static Board> {
    let frame_phys = BOARD4_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

pub(crate) fn board5_ref() -> Option<&'static Board> {
    let frame_phys = BOARD5_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

pub(crate) fn board6_ref() -> Option<&'static Board> {
    let frame_phys = BOARD6_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

pub(crate) fn board7_ref() -> Option<&'static Board> {
    let frame_phys = BOARD7_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

pub(crate) fn board8_ref() -> Option<&'static Board> {
    let frame_phys = BOARD8_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

// summon_driver_ground(): twelve low pages under the phantom's future
// feet — handover, virtqueue, DMA slots — and the handover itself, so the
// driver knows where its ground lies in physical memory. The wire gets
// its own ground a megabyte above: handover page, two queue regions and
// the packet slots, laid out the same way for the same reason.
fn summon_driver_ground() {
    let base = match vm::alloc_region_low(vm::DRIVER_ADDR, vm::DRIVER_PAGES) {
        Some(base) => base,
        None => {
            console::serial(b"sepulcher: no ground for the driver\n");
            boot::halt();
        }
    };
    #[repr(C)]
    struct DriverHandover {
        magic: u32,
        queue_phys: u64,
        buf_phys: u64,
    }
    unsafe {
        let hand = (base + vm::hhdm()) as *mut DriverHandover;
        (*hand).magic = 0x3150_4553; // "SEP1"
        (*hand).queue_phys = base + 0x1000;
        (*hand).buf_phys = base + 0x9000;
    }
    let net = match vm::alloc_region_low(vm::NET_ADDR, vm::NET_PAGES) {
        Some(base) => base,
        None => {
            console::serial(b"cobweb: no ground for the wire\n");
            boot::halt();
        }
    };
    #[repr(C)]
    struct WireHandover {
        magic: u32,
        rx_queue_phys: u64,
        tx_queue_phys: u64,
        buf_phys: u64,
        done: u32,
    }
    unsafe {
        let hand = (net + vm::hhdm()) as *mut WireHandover;
        (*hand).magic = 0x3142_4557; // "WEB1"
        (*hand).rx_queue_phys = net + 0x1000;
        (*hand).tx_queue_phys = net + 0x9000;
        (*hand).buf_phys = net + 0x11000;
        (*hand).done = 0;
    }
}

// wire_done(): the driver raises this byte when its entry conversation is
// over — probe, gateway, echoes, all spoken or refused. While the byte is
// down, the wire demo owns the entry, and the sleep-guard must not bury
// the driver alive in the middle of its own wait.
fn wire_done() -> bool {
    unsafe {
        let hand = (vm::NET_ADDR + vm::hhdm()) as *const u32;
        hand.add(7).read_volatile() == 1
    }
}

// dispatch(): the Lich gate. The corpse's frame lands in its slot, its role
// decides who speaks, and the scheduler picks whoever walks next. The gate
// calls it at every yield, the clock calls it from the air at every tick —
// the flag says which, because some steps (the phantom's first nap) belong
// to a yield and not to an interruption.
#[unsafe(no_mangle)]
pub extern "C" fn dispatch(frame: *mut cpu::SwitchFrame) -> *const cpu::SwitchFrame {
    dispatch_inner(frame, true)
}

pub extern "C" fn dispatch_at_tick(frame: *mut cpu::SwitchFrame) -> *const cpu::SwitchFrame {
    dispatch_inner(frame, false)
}

fn dispatch_inner(frame: *mut cpu::SwitchFrame, gated: bool) -> *const cpu::SwitchFrame {
    let slot = sched::current();
    sched::save(slot, unsafe { &*frame });
    match sched::role_of(slot) {
        sched::ROLE_SEXTON => session_step(),
        sched::ROLE_OSSUARY => ossuary_step(),
        sched::ROLE_ACOLYTE => helper_step(),
        sched::ROLE_GRAFT => graft_step(),
        _ => phantom_step(gated),
    }
    sep_step();
    swap_step();
    schedule(slot)
}

// schedule(): the tail every gate shares. A pending summon outranks the
// round — the newborn runs on the next iret, on its own ground. Otherwise
// the V6 scan picks the next runnable corpse, and the kernel steps onto
// that corpse's ground before handing the CPU over.
fn schedule(saved: usize) -> *const cpu::SwitchFrame {
    if sched::take_pending() {
        let born = sched::current();
        vm::use_space(sched::cr3_of(born));
        return sched::frame_of(born);
    }
    loop {
        let next = sched::pick(saved);
        if sched::state_of(next) == sched::SRUN {
            vm::use_space(sched::cr3_of(next));
            return sched::frame_of(next);
        }
        unsafe {
            asm!("sti", "hlt", "cli", options(nostack));
        }
    }
}

// spawn_gate(): int 0x81 from ring 3, the Plan 9 rfork thought in our own
// shape — the corpse itself calls for a helper, marrow builds the newborn
// its own ground, lays the ELF out there, hands it a board and the first
// free slot, and the caller reads its child's slot in rax. The newborn
// runs on the very next iret, the parent waits its turn.
#[unsafe(no_mangle)]
pub extern "C" fn spawn_gate(frame: *mut cpu::SwitchFrame) -> *const cpu::SwitchFrame {
    let slot = sched::current();
    sched::save(slot, unsafe { &*frame });
    let kind = unsafe { (*frame).gpr[4] };
    let child = spawn_acolyte(kind, slot);
    sched::frame_mut(slot).gpr[0] = child as u64;
    schedule(slot)
}

fn spawn_acolyte(kind: u64, parent: usize) -> usize {
    if kind != 1 {
        console::serial(b"procession: no such kind\n");
        boot::halt();
    }
    let slot = match sched::find_free() {
        Some(slot) => slot,
        None => {
            console::serial(b"procession: the table is full\n");
            boot::halt();
        }
    };
    let prev = match vm::new_space() {
        Some(prev) => prev,
        None => {
            console::serial(b"procession: no ground for a new space\n");
            boot::halt();
        }
    };
    let entry = match vm::load_elf(SEXTON) {
        Some(entry) => entry,
        None => {
            console::serial(b"acolyte: unreadable corpse\n");
            boot::halt();
        }
    };
    if !vm::alloc_stack_at(vm::STACK3_TOP) {
        console::serial(b"acolyte: no stack to rise on\n");
        boot::halt();
    }
    let frame_phys = match vm::alloc_board(vm::BOARD3_ADDR) {
        Some(frame) => frame,
        None => {
            console::serial(b"ouija: no page for the acolyte's board\n");
            boot::halt();
        }
    };
    BOARD3_FRAME.store(frame_phys, Ordering::Release);
    unsafe {
        (*((frame_phys + vm::hhdm()) as *mut Board)).init();
    }
    HELPER_ASKED.store(false, Ordering::Relaxed);
    sched::set_role(slot, sched::ROLE_ACOLYTE);
    sched::summon(slot, entry, vm::STACK3_TOP, 0x202, vm::BOARD3_ADDR);
    sched::set_parent(slot, parent);
    vm::back_to(prev);
    console::write(b"procession: the acolyte rises in slot ");
    write_num(slot as u64);
    console::write(b"\n");
    slot
}

// exit_gate(): int 0x82. The corpse buries itself: SZOMB in its slot, its
// status where wait() will find it, one line in the morgue's book written
// from inside, the parent woken from its vigil. The gate never returns to
// the caller.
#[unsafe(no_mangle)]
pub extern "C" fn exit_gate(frame: *mut cpu::SwitchFrame) -> *const cpu::SwitchFrame {
    let slot = sched::current();
    sched::save(slot, unsafe { &*frame });
    let status = unsafe { (*frame).gpr[4] };
    sched::bury(slot, status);
    phoenix::book_exit(status);
    sched::wake_role(sched::ROLE_SEXTON);
    console::write(b"procession: slot ");
    write_num(slot as u64);
    console::write(b" is buried with status ");
    write_num(status);
    console::write(b"\n");
    schedule(slot)
}

// wait_gate(): int 0x83, the V6 wait(). A zombie of the caller's gives the
// caller its status in rax and its slot in rdx; none yet, and the parent
// sleeps the vigil — exit() wakes it.
#[unsafe(no_mangle)]
pub extern "C" fn wait_gate(frame: *mut cpu::SwitchFrame) -> *const cpu::SwitchFrame {
    let slot = sched::current();
    sched::save(slot, unsafe { &*frame });
    match sched::find_zombie(slot) {
        Some((child, status)) => {
            sched::reap(child);
            REAPED.store(true, Ordering::Relaxed);
            console::write(b"procession: slot ");
            write_num(slot as u64);
            console::write(b" reaps slot ");
            write_num(child as u64);
            console::write(b", status ");
            write_num(status);
            console::write(b"\n");
            sched::frame_mut(slot).gpr[0] = status;
            sched::frame_mut(slot).gpr[2] = child as u64;
            // The reaper takes the remains home: the board page goes back
            // to the low ground first, then the whole user half of the
            // child's space, tables included, the PML4 last.
            let space = sched::cr3_of(child);
            if space != 0 && space & vm::PT_ADDR_MASK != vm::cr3_value() & vm::PT_ADDR_MASK {
                vm::clear_leaf(space, vm::BOARD3_ADDR);
                let board3 = BOARD3_FRAME.swap(0, Ordering::AcqRel);
                if board3 != 0 {
                    vm::free_frame_low(board3);
                }
                let pages = vm::free_space(space);
                console::write(b"reap: the ground returns, ");
                write_num(pages);
                console::write(b" pages\n");
            }
        }
        None => {
            console::write(b"procession: slot ");
            write_num(slot as u64);
            console::write(b" stands vigil\n");
            sched::sleep(slot);
            // The vigil ends when exit() rings: come home empty-handed,
            // the parent retries on its next quiet pass.
            sched::frame_mut(slot).gpr[0] = 0;
            sched::frame_mut(slot).gpr[2] = 0;
        }
    }
    schedule(slot)
}

static NAP: AtomicBool = AtomicBool::new(true);
static DISK_SAID: AtomicBool = AtomicBool::new(false);
const KEYQ_LEN: usize = 32;
static mut KEYQ: [u8; KEYQ_LEN] = [0; KEYQ_LEN];
static mut KEYQ_HEAD: usize = 0;
static mut KEYQ_TAIL: usize = 0;

fn keyq_peek() -> Option<u8> {
    unsafe {
        let head = *core::ptr::addr_of_mut!(KEYQ_HEAD).as_mut().unwrap();
        let tail = *core::ptr::addr_of_mut!(KEYQ_TAIL).as_mut().unwrap();
        if head == tail {
            None
        } else {
            Some(core::ptr::addr_of_mut!(KEYQ).as_mut().unwrap()[tail % KEYQ_LEN])
        }
    }
}

fn keyq_pop() {
    unsafe {
        let tail = core::ptr::addr_of_mut!(KEYQ_TAIL).as_mut().unwrap();
        *tail += 1;
    }
}

// clock_tick(): the pulse. IRQ0 lands here straight from the air; the
// frame it interrupts belongs to whoever was walking, userland or the
// idle grave. A userland frame goes through the dispatcher, so the
// quantum is the tick now, and the dispatcher has seen a frame that no
// gate handed it.
#[unsafe(no_mangle)]
pub extern "C" fn clock_tick(frame: *mut cpu::SwitchFrame) -> *const cpu::SwitchFrame {
    cpu::eoi_master();
    let now = sched::advance_tick();
    if now % sched::TICK_HZ == 0 {
        console::write(b"clock: ");
        write_num(now);
        console::write(b" ticks\n");
    }
    let mut spans = [0u64; sched::PROC_N];
    if sched::tick_wake(now, &mut spans) > 0 {
        for span in spans {
            if span > 0 {
                console::write(b"clock: the sleeper woke after ");
                write_num(span);
                console::write(b" ticks\n");
            }
        }
    }
    if unsafe { (*frame).cs } == cpu::USER_CODE as u64 {
        dispatch_at_tick(frame)
    } else {
        core::ptr::null()
    }
}

// kbd_line(): IRQ1. The line speaks one scancode, the corpse that keeps
// the keyboard is woken, and nobody polls the ports for nothing.
#[unsafe(no_mangle)]
pub extern "C" fn kbd_line(_frame: *mut cpu::SwitchFrame) {
    cpu::eoi_master();
    if cpu::inb(0x64) & 1 == 0 {
        return;
    }
    let code = cpu::inb(0x60);
    unsafe {
        let head = *core::ptr::addr_of_mut!(KEYQ_HEAD).as_mut().unwrap();
        let tail = *core::ptr::addr_of_mut!(KEYQ_TAIL).as_mut().unwrap();
        if head - tail < KEYQ_LEN {
            core::ptr::addr_of_mut!(KEYQ).as_mut().unwrap()[head % KEYQ_LEN] = code;
            *core::ptr::addr_of_mut!(KEYQ_HEAD).as_mut().unwrap() = head + 1;
            sched::wake_role(sched::ROLE_PHANTOM);
        }
    }
}

fn write_num(mut v: u64) {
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

fn session_step() {
    let board = match board_ref() {
        Some(board) => board,
        None => return,
    };
    let mut bytes = Vec::new();
    if !board.read(&board.rsp, &mut bytes) {
        // The vigil is over only when the wait gate says so: the last
        // word of the procession, then the gravekeeper rests.
        if REAPED.load(Ordering::Relaxed) && STEP.load(Ordering::Relaxed) == 8 {
            console::write(b"procession: the helper is reaped, the grave is closed\n");
            sched::sleep(0);
        }
        return;
    }
    let reply = match decode_reply_tagged(&bytes) {
        Some((_, reply)) => reply,
        None => {
            console::serial(b"seance: the dead spoke nonsense\n");
            boot::halt();
        }
    };
    let step = STEP.load(Ordering::Relaxed);
    match (step, reply) {
        (
            1,
            Message::Version {
                msize: _,
                version,
            },
        ) => {
            console::write(b"seance: ");
            console::write(version.as_bytes());
            console::write(b"\n");
            ask(
                &board,
                2,
                &Message::Attach {
                    fid: 1,
                    afid: 0,
                    uname: String::from("necromancer"),
                    aname: String::from("graveyard"),
                },
            );
            STEP.store(2, Ordering::Relaxed);
        }
        (2, Message::Attach { .. }) => {
            console::write(b"seance: the graveyard is attached\n");
            ask(
                &board,
                3,
                &Message::Walk {
                    fid: 1,
                    newfid: 2,
                    path: vec![String::from("epitaph")],
                },
            );
            STEP.store(3, Ordering::Relaxed);
        }
        (3, Message::Walk { .. }) => {
            console::write(b"seance: the epitaph is found\n");
            ask(
                &board,
                4,
                &Message::Read {
                    fid: 2,
                    offset: 0,
                    count: 200,
                },
            );
            STEP.store(4, Ordering::Relaxed);
        }
        (4, Message::ReadReply { data }) => {
            console::write(&data);
            ask(&board, 5, &Message::Clunk { fid: 2 });
            STEP.store(5, Ordering::Relaxed);
        }
        (5, Message::Clunk { .. }) => {
            console::write(b"seance: the gravekeeper answered\n");
            if LICH.load(Ordering::Acquire) == 0 {
                sched::sleep(0);
                summon_ossuary();
            } else {
                console::write(b"seance: the procession is called\n");
                ask(
                    &board,
                    6,
                    &Message::Walk {
                        fid: 1,
                        newfid: 2,
                        path: vec![String::from("procession")],
                    },
                );
                STEP.store(6, Ordering::Relaxed);
            }
        }
        (6, Message::Walk { .. }) => {
            console::write(b"procession: the sexton walks to the procession\n");
            ask(
                &board,
                7,
                &Message::Read {
                    fid: 2,
                    offset: 0,
                    count: 64,
                },
            );
            STEP.store(7, Ordering::Relaxed);
        }
        (7, Message::ReadReply { data }) => {
            console::write(b"procession: ");
            console::write(&data);
            ask(&board, 8, &Message::Clunk { fid: 2 });
            STEP.store(8, Ordering::Relaxed);
        }
        (8, Message::Clunk { .. }) => {
            // No sleep here: the wait gate owns the vigil, and a sleep
            // after the exit's wake would swallow it whole.
            console::write(b"procession: the sexton keeps the vigil\n");
        }
        (_, Message::Error { text }) => {
            console::write(b"seance: ");
            console::write(text.as_bytes());
            console::write(b"\n");
            boot::halt();
        }
        (_, _) => {
            console::serial(b"seance: the dead said something else\n");
            boot::halt();
        }
    }
}

// helper_step(): the seance with the acolyte. The kernel client drives the
// same five exchanges the gravekeeper serves, on the acolyte's own board —
// the watch that ends with the acolyte's self-burial.
fn helper_step() {
    let board = match board3_ref() {
        Some(board) => board,
        None => return,
    };
    let mut bytes = Vec::new();
    if !board.read(&board.rsp, &mut bytes) {
        if ACOLYTE_STEP.load(Ordering::Relaxed) == 1
            && !HELPER_ASKED.swap(true, Ordering::Relaxed)
        {
            let call = encode_tagged(
                1,
                &Message::Version {
                    msize: seance::transport::SPAN_MSG as u32,
                    version: String::from(VERSION_9P),
                },
            );
            if !board.post(&board.req, &call) {
                console::serial(b"ouija: the acolyte's first question would not land\n");
                boot::halt();
            }
        }
        return;
    }
    let reply = match decode_reply_tagged(&bytes) {
        Some((_, reply)) => reply,
        None => {
            console::serial(b"procession: the acolyte spoke nonsense\n");
            boot::halt();
        }
    };
    let kind = match &reply {
        Message::Version { .. } => 1,
        Message::Attach { .. } => 2,
        Message::Walk { .. } => 3,
        Message::ReadReply { .. } => 4,
        Message::WriteReply { .. } => 5,
        Message::Clunk { .. } => 6,
        Message::FlushReply => 7,
        Message::OpenReply { .. } => 8,
        Message::CreateReply { .. } => 9,
        Message::StatReply { .. } => 10,
        Message::WstatReply => 11,
        Message::Error { .. } => 12,
        _ => 0,
    };
    let step = ACOLYTE_STEP.load(Ordering::Relaxed);
    match (step, reply) {
        (
            1,
            Message::Version {
                msize: _,
                version,
            },
        ) => {
            console::write(b"procession: the acolyte answers ");
            console::write(version.as_bytes());
            console::write(b"\n");
            ask(
                &board,
                2,
                &Message::Attach {
                    fid: 1,
                    afid: 0,
                    uname: String::from("acolyte"),
                    aname: String::from("graveyard"),
                },
            );
            ACOLYTE_STEP.store(2, Ordering::Relaxed);
        }
        (2, Message::Attach { .. }) => {
            console::write(b"procession: the acolyte is attached\n");
            ask(
                &board,
                3,
                &Message::Walk {
                    fid: 1,
                    newfid: 2,
                    path: vec![String::from("epitaph")],
                },
            );
            ACOLYTE_STEP.store(3, Ordering::Relaxed);
        }
        (3, Message::Walk { .. }) => {
            console::write(b"procession: the acolyte finds the epitaph\n");
            ask(
                &board,
                4,
                &Message::Read {
                    fid: 2,
                    offset: 0,
                    count: 200,
                },
            );
            ACOLYTE_STEP.store(4, Ordering::Relaxed);
        }
        (4, Message::ReadReply { data: _ }) => {
            console::write(b"procession: the acolyte reads the epitaph\n");
            ask(&board, 5, &Message::Clunk { fid: 2 });
            ACOLYTE_STEP.store(5, Ordering::Relaxed);
        }
        (5, Message::Clunk { .. }) => {
            console::write(b"procession: the acolyte served its watch\n");
            ACOLYTE_STEP.store(6, Ordering::Relaxed);
        }
        (_, Message::Error { text }) => {
            console::write(b"procession: ");
            console::write(text.as_bytes());
            console::write(b"\n");
            boot::halt();
        }
        (_, _) => {
            console::serial(b"procession: the acolyte said something else at step ");
            console::serial_num(ACOLYTE_STEP.load(Ordering::Relaxed));
            console::serial(b" kind ");
            console::serial_num(kind);
            console::serial(b"\n");
            boot::halt();
        }
    }
}

pub(crate) const OSSUARY_BLOCK_A: &[u8] = b"requiem: the corpse breathes on its own";
const OSSUARY_BLOCK_B: &[u8] = b"necrosis: requiem 1.3";

fn write_score_hex(score: &[u8; 20]) {
    let hex = seance::venti::score_hex(score);
    console::write(&hex);
}

fn ossuary_score_of(frame: &seance::venti::VentiFrame) -> [u8; 20] {
    let mut score = [0u8; 20];
    score.copy_from_slice(&frame.score);
    score
}

fn ossuary_step() {
    let board = match board6_ref() {
        Some(board) => board,
        None => return,
    };
    // The dance put a question on the file wire: the driver must wake and
    // serve it, or the keeper waits on a sleeping phantom.
    if board4_ref()
        .map(|b| b.req.head.load(Ordering::Acquire) != b.req.tail.load(Ordering::Acquire))
        .unwrap_or(false)
    {
        sched::wakeup(1);
    }
    // A swap round owns the vault wire while it flies: the keeper must
    // not eat the swapper's chunk replies as vault history.
    if SEP.load(Ordering::Acquire) != 0 {
        return;
    }
    let mut bytes = Vec::new();
    if !board.read(&board.rsp, &mut bytes) {
        return;
    }
    let reply = match seance::venti::decode_venti(&bytes) {
        Some(reply) => reply,
        None => {
            console::serial(b"ossuary: the keeper spoke nonsense\n");
            boot::halt();
        }
    };
    if reply.op & seance::venti::REPLY_FLAG == 0 {
        console::serial(b"ossuary: the keeper did not reply\n");
        boot::halt();
    }
    let step = OSSUARY_STEP.load(Ordering::Acquire);
    match step {
        1 => {
            let score = ossuary_score_of(&reply);
            console::write(b"ossuary: grave ");
            write_score_hex(&score);
            console::write(b"\n");
            unsafe {
                core::ptr::addr_of_mut!(OSSUARY_SCORE_A)
                    .as_mut()
                    .unwrap()
                    .copy_from_slice(&score);
            }
            let ask = seance::venti::encode_venti(
                seance::venti::VR_WRITE,
                seance::venti::VT_DATA,
                &[0; 20],
                OSSUARY_BLOCK_A,
            );
            if !board.post(&board.req, &ask) {
                console::serial(b"ouija: the second body would not land\n");
                boot::halt();
            }
            OSSUARY_STEP.store(2, Ordering::Relaxed);
        }
        2 => {
            let score = ossuary_score_of(&reply);
            let buried = unsafe { core::ptr::addr_of!(OSSUARY_SCORE_A).as_ref().unwrap() };
            if score != *buried {
                console::write(b"ossuary: two graves for one body, the vault lies\n");
                boot::halt();
            }
            console::write(b"ossuary: the same body, the same grave\n");
            let ask = seance::venti::encode_venti(
                seance::venti::VR_WRITE,
                seance::venti::VT_DATA,
                &[0; 20],
                OSSUARY_BLOCK_B,
            );
            if !board.post(&board.req, &ask) {
                console::serial(b"ouija: the second corpse would not land\n");
                boot::halt();
            }
            OSSUARY_STEP.store(3, Ordering::Relaxed);
        }
        3 => {
            console::write(b"ossuary: a second grave for the second corpse\n");
            let mut score = [0u8; 20];
            unsafe {
                score.copy_from_slice(core::ptr::addr_of!(OSSUARY_SCORE_A).as_ref().unwrap());
            }
            let ask = seance::venti::encode_venti(
                seance::venti::VR_READ,
                seance::venti::VT_DATA,
                &score,
                &[],
            );
            if !board.post(&board.req, &ask) {
                console::serial(b"ouija: the exhume would not land\n");
                boot::halt();
            }
            OSSUARY_STEP.store(4, Ordering::Relaxed);
        }
        4 => {
            if reply.data != OSSUARY_BLOCK_A {
                console::write(b"ossuary: the corpse came back wrong\n");
                boot::halt();
            }
            console::write(b"ossuary: the corpse returned as it was buried\n");
            let ask = seance::venti::encode_venti(
                seance::venti::VR_SYNC,
                seance::venti::VT_DATA,
                &reply.score,
                &[],
            );
            if !board.post(&board.req, &ask) {
                console::serial(b"ouija: the seal would not land\n");
                boot::halt();
            }
            OSSUARY_STEP.store(5, Ordering::Relaxed);
        }
        5 => {
            console::write(b"ossuary: the vault is sealed, 3 bodies in 2 graves\n");
            summon_phantom_and_lich();
        }
        _ => {}
    }
}

fn summon_ossuary() {
    let frame_phys = match vm::alloc_board(vm::BOARD2_ADDR) {
        Some(frame) => frame,
        None => {
            console::serial(b"ouija: no page for the second board\n");
            boot::halt();
        }
    };
    BOARD2_FRAME.store(frame_phys, Ordering::Release);
    unsafe {
        (*((frame_phys + vm::hhdm()) as *mut Board)).init();
    }
    if !vm::alloc_region(vm::OSSUARY_ADDR, vm::OSSUARY_PAGES) {
        console::serial(b"ossuary: no ground for the vault\n");
        boot::halt();
    }
    let entry = match vm::load_elf(OSSUARY) {
        Some(entry) => entry,
        None => {
            console::serial(b"ossuary: unreadable corpse\n");
            boot::halt();
        }
    };
    if !vm::alloc_stack_at(vm::STACK2_TOP) {
        console::serial(b"ossuary: no stack to rise on\n");
        boot::halt();
    }
    // The keeper keeps its own slot now — the procession gave the table
    // eight of them, and a keeper that dies with its slot cannot watch a
    // disk.
    sched::set_role(2, sched::ROLE_OSSUARY);
    sched::summon(2, entry, vm::STACK2_TOP, 0x202, vm::OSSUARY_ADDR);
    console::write(b"seance: calling the ossuary keeper\n");
    let ask = seance::venti::encode_venti(
        seance::venti::VR_WRITE,
        seance::venti::VT_DATA,
        &[0; 20],
        OSSUARY_BLOCK_A,
    );
    {
        let board = board6_ref().unwrap();
        if !board.post(&board.req, &ask) {
            console::serial(b"ouija: the first body would not land\n");
            boot::halt();
        }
    }
}

// The Lich itself: the keeper stays in its own slot, the phantom rises in
// a free one, the sexton wakes for a second seance — three corpses and
// the acolyte after it, all walking at once. Every board is live.
fn summon_phantom_and_lich() {
    let frame_phys = BOARD2_FRAME.load(Ordering::Acquire);
    unsafe {
        (*((frame_phys + vm::hhdm()) as *mut Board)).init();
    }
    let pentry = match vm::load_elf(PHANTOM) {
        Some(entry) => entry,
        None => {
            console::serial(b"phantom: unreadable corpse\n");
            boot::halt();
        }
    };
    summon_driver_ground();
    // A fresh gravekeeper rises for the second seance: new frame, new
    // registers — the old one's watch is over.
    let sentry = match vm::load_elf(SEXTON) {
        Some(entry) => entry,
        None => {
            console::serial(b"sexton: unreadable corpse\n");
            boot::halt();
        }
    };
    if !vm::alloc_stack_at(vm::STACK4_TOP) {
        console::serial(b"phantom: no stack to rise on\n");
        boot::halt();
    }
    sched::set_role(1, sched::ROLE_PHANTOM);
    sched::summon(1, pentry, vm::STACK4_TOP, 0x3202, vm::BOARD2_ADDR);
    console::write(b"phantom: listening to the keys\n");
    sched::set_role(0, sched::ROLE_SEXTON);
    sched::summon(0, sentry, vm::STACK_TOP, 0x202, vm::BOARD_ADDR);

    let board = match board_ref() {
        Some(board) => board,
        None => {
            console::serial(b"ouija: the first board is gone\n");
            boot::halt();
        }
    };
    unsafe {
        (*((BOARD_FRAME.load(Ordering::Acquire) + vm::hhdm()) as *mut Board)).init();
    }
    STEP.store(1, Ordering::Relaxed);
    sched::wakeup(0);
    LICH.store(1, Ordering::Release);
    console::write(b"lich: two corpses walk at once\n");
    let call = encode_tagged(
        1,
        &Message::Version {
            msize: seance::transport::SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
    );
    if !board.post(&board.req, &call) {
        console::serial(b"ouija: the second question would not land\n");
        boot::halt();
    }
    console::write(b"seance: calling the gravekeeper again\n");
    summon_graft();
}

// summon_graft(): the fourth corpse rises. Its board is live, its ELF is
// laid on the kernel's tables, and the first question of the rio seance —
// a version handshake — is already on the wire when it takes its first
// breath. The handover page tells the painter where the screen lives:
// magic GFT1, then the framebuffer mapped user-writable, then geometry
// and the channel masks, so graft lays its frames with the same ink the
// console writes with.
fn summon_graft() {
    let frame_phys = match vm::alloc_board(vm::BOARD7_ADDR) {
        Some(frame) => frame,
        None => {
            console::serial(b"ouija: no page for the graft board\n");
            boot::halt();
        }
    };
    BOARD7_FRAME.store(frame_phys, Ordering::Release);
    unsafe {
        (*((frame_phys + vm::hhdm()) as *mut Board)).init();
    }
    let hand_phys = match vm::alloc_region_low(vm::GRAFT_HAND_ADDR, vm::GRAFT_HAND_PAGES) {
        Some(base) => base,
        None => {
            console::serial(b"graft: no ground for the handover\n");
            boot::halt();
        }
    };
    let mut fb_virt: u64 = 0;
    let mut hand: [u64; 9] = [0; 9];
    if let Some(fb) = boot::framebuffer() {
        if fb.memory_model == 1 && fb.bpp == 32 {
            let phys = (fb.address as u64).saturating_sub(vm::hhdm());
            let bytes = fb.pitch.saturating_mul(fb.height);
            let pages = bytes.saturating_add(0xfff) / 0x1000;
            if pages > 0 && pages <= vm::GRAFT_FB_MAX_PAGES {
                let mut page = 0;
                let mut ok = true;
                while page < pages {
                    if !vm::map_shared(
                        vm::GRAFT_FB_ADDR + page * 0x1000,
                        phys + page * 0x1000,
                        true,
                    ) {
                        ok = false;
                        break;
                    }
                    page += 1;
                }
                if ok {
                    fb_virt = vm::GRAFT_FB_ADDR;
                    hand[1] = fb_virt;
                    hand[2] = fb.pitch;
                    hand[3] = fb.width;
                    hand[4] = fb.height;
                    hand[5] = if boot::framebuffer_revision() >= 2 {
                        fb.upright_rotation
                    } else {
                        0
                    };
                    hand[6] = fb.red_mask_size as u64 | ((fb.red_mask_shift as u64) << 8);
                    hand[7] = fb.green_mask_size as u64 | ((fb.green_mask_shift as u64) << 8);
                    hand[8] = fb.blue_mask_size as u64 | ((fb.blue_mask_shift as u64) << 8);
                }
            }
        }
    }
    hand[0] = 0x3154_4647; // "GFT1"
    unsafe {
        let base = (hand_phys + vm::hhdm()) as *mut u64;
        for (i, word) in hand.iter().enumerate() {
            core::ptr::write_volatile(base.add(i), *word);
        }
    }
    if fb_virt == 0 {
        console::serial(b"graft: no screen handed over\n");
    } else {
        console::serial(b"graft: the screen is handed over\n");
    }
    let entry = match vm::load_elf(GRAFT) {
        Some(entry) => entry,
        None => {
            console::serial(b"graft: unreadable corpse\n");
            boot::halt();
        }
    };
    if !vm::alloc_stack_at(vm::STACK5_TOP) {
        console::serial(b"graft: no stack to rise on\n");
        boot::halt();
    }
    sched::set_role(4, sched::ROLE_GRAFT);
    sched::summon(4, entry, vm::STACK5_TOP, 0x202, vm::BOARD7_ADDR);
    console::write(b"graft: listening on the tree\n");
    let call = encode_tagged(
        1,
        &Message::Version {
            msize: seance::transport::SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
    );
    let board = match board7_ref() {
        Some(board) => board,
        None => {
            console::serial(b"ouija: the graft board is gone\n");
            boot::halt();
        }
    };
    if !board.post(&board.req, &call) {
        console::serial(b"ouija: the graft question would not land\n");
        boot::halt();
    }
}

// graft_step(): the kernel's side of the rio seance. The graft serves the
// tree, the kernel drives it: new windows, a read of the list, the
// current light moved, a window hidden and buried. Every answer is
// checked against what the rio book says must stand. The talk starts
// only after the wire has finished its own piece — the graft sleeps
// until that bell, because a corpse that spins in place steals
// rotations from the session that must finish before the phantom wakes.
fn graft_step() {
    let slot = sched::current();
    if !GRAFT_GO.load(Ordering::Acquire) {
        sched::sleep(slot);
        return;
    }
    let board = match board7_ref() {
        Some(board) => board,
        None => return,
    };
    let mut bytes = Vec::new();
    if !board.read(&board.rsp, &mut bytes) {
        return;
    }
    let (_tag, reply) = match decode_reply_tagged(&bytes) {
        Some(found) => found,
        None => {
            console::serial(b"graft: the tree spoke nonsense\n");
            boot::halt();
        }
    };
    let step = GRAFT_STEP.load(Ordering::Acquire);
    match step {
        1 => match reply {
            Message::Version { .. } => {
                console::write(b"graft: the windows are files\n");
                ask(
                    board,
                    2,
                    &Message::Attach {
                        fid: 1,
                        afid: 0,
                        uname: String::from("necromancer"),
                        aname: String::from("rio"),
                    },
                );
                GRAFT_STEP.store(2, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        2 => match reply {
            Message::Attach { .. } => {
                ask(board, 3, &Message::Walk {
                    fid: 1,
                    newfid: 2,
                    path: vec![String::from("wctl")],
                });
                GRAFT_STEP.store(3, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        3 => match reply {
            Message::Walk { .. } => {
                console::write(b"graft: wctl walks, the rio verbs answer\n");
                ask(board, 4, &Message::Write {
                    fid: 2,
                    offset: 0,
                    data: Vec::from(&b"new -r 100 100 420 300\n"[..]),
                });
                GRAFT_STEP.store(4, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        4 => match reply {
            Message::WriteReply { count: 23 } => {
                console::write(b"graft: the first window rises, 320 by 200\n");
                ask(board, 5, &Message::Write {
                    fid: 2,
                    offset: 0,
                    data: Vec::from(&b"new -r 500 120 760 280\n"[..]),
                });
                GRAFT_STEP.store(5, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        5 => match reply {
            Message::WriteReply { .. } => {
                console::write(b"graft: a second window rises beside it\n");
                ask(board, 6, &Message::Read { fid: 2, offset: 0, count: 200 });
                GRAFT_STEP.store(6, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        6 => match reply {
            Message::ReadReply { data } => {
                if !two_windows_stand(&data, 2) {
                    graft_lies();
                }
                console::write(b"graft: two windows walk, the second is current\n");
                ask(board, 7, &Message::Write {
                    fid: 2,
                    offset: 0,
                    data: Vec::from(&b"current -id 1\n"[..]),
                });
                GRAFT_STEP.store(7, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        7 => match reply {
            Message::WriteReply { .. } => {
                ask(board, 8, &Message::Read { fid: 2, offset: 0, count: 200 });
                GRAFT_STEP.store(8, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        8 => match reply {
            Message::ReadReply { data } => {
                if !two_windows_stand(&data, 1) {
                    graft_lies();
                }
                console::write(b"graft: the current moved to the first window\n");
                ask(board, 9, &Message::Write {
                    fid: 2,
                    offset: 0,
                    data: Vec::from(&b"hide -id 2\n"[..]),
                });
                GRAFT_STEP.store(9, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        9 => match reply {
            Message::WriteReply { .. } => {
                ask(board, 10, &Message::Read { fid: 2, offset: 0, count: 200 });
                GRAFT_STEP.store(10, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        10 => match reply {
            Message::ReadReply { data } => {
                if !window_hidden(&data, 2) {
                    graft_lies();
                }
                console::write(b"graft: the second window hides\n");
                ask(board, 11, &Message::Write {
                    fid: 2,
                    offset: 0,
                    data: Vec::from(&b"delete -id 2\n"[..]),
                });
                GRAFT_STEP.store(11, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        11 => match reply {
            Message::WriteReply { .. } => {
                ask(board, 12, &Message::Read { fid: 2, offset: 0, count: 200 });
                GRAFT_STEP.store(12, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        12 => match reply {
            Message::ReadReply { data } => {
                if !one_window_left(&data) {
                    graft_lies();
                }
                console::write(b"graft: the second window is buried, one walks\n");
                // the picture part of the seance begins: two more windows
                // rise for the frames, and the console falls silent — the
                // screen belongs to the painter now, the log keeps talking
                console::mute(true);
                ask(board, 13, &Message::Write {
                    fid: 2,
                    offset: 0,
                    data: Vec::from(&b"new -r 520 320 840 480\n"[..]),
                });
                GRAFT_STEP.store(13, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        13 => match reply {
            Message::WriteReply { count: 23 } => {
                console::write(b"graft: a third window rises beside the first\n");
                ask(board, 14, &Message::Write {
                    fid: 2,
                    offset: 0,
                    data: Vec::from(&b"new -r 180 380 480 600\n"[..]),
                });
                GRAFT_STEP.store(14, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        14 => match reply {
            Message::WriteReply { .. } => {
                console::write(b"graft: a fourth follows, the light goes with it\n");
                ask(board, 15, &Message::Read { fid: 2, offset: 0, count: 400 });
                GRAFT_STEP.store(15, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        15 => match reply {
            Message::ReadReply { data } => {
                if !three_windows_stand(&data) {
                    graft_lies();
                }
                console::write(b"graft: three windows stand, the fourth holds the light\n");
                // wind.c part of the seance: the first window takes a page
                // of twenty-six lines — more than its paper holds — and the
                // read must show the climb, not the fall
                ask(board, 16, &Message::Walk {
                    fid: 2,
                    newfid: 3,
                    path: Vec::from([String::from("wsys"), String::from("1"), String::from("cons")]),
                });
                GRAFT_STEP.store(16, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        16 => match reply {
            Message::Walk { .. } => {
                ask(board, 17, &Message::Write {
                    fid: 3,
                    offset: 0,
                    data: scroll_lines(),
                });
                GRAFT_STEP.store(17, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        17 => match reply {
            Message::WriteReply { count: 198 } => {
                ask(board, 18, &Message::Read { fid: 3, offset: 0, count: 1200 });
                GRAFT_STEP.store(18, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        18 => match reply {
            Message::ReadReply { data } => {
                // twenty-two rows of paper, twenty-six lines of words: the
                // first four must have climbed off, "line 5" tops the page
                let up: Vec<&[u8]> = data.split(|c| *c == b'\n').filter(|l| !l.is_empty()).collect();
                if up.len() != 22
                    || !up[0].starts_with(b"line 5")
                    || !data.ends_with(b"line 26")
                    || data.starts_with(b"line 1")
                {
                    graft_lies();
                }
                console::write(b"graft: the first window scrolls, five climbs to the top\n");
                ask(board, 19, &Message::Walk {
                    fid: 2,
                    newfid: 4,
                    path: Vec::from([String::from("wsys"), String::from("4"), String::from("cons")]),
                });
                GRAFT_STEP.store(19, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        19 => match reply {
            Message::Walk { .. } => {
                ask(board, 20, &Message::Write {
                    fid: 4,
                    offset: 0,
                    data: Vec::from(&b"the dead speak\nin their frames\n"[..]),
                });
                GRAFT_STEP.store(20, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        20 => match reply {
            Message::WriteReply { count: 31 } => {
                ask(board, 21, &Message::Read { fid: 4, offset: 0, count: 400 });
                GRAFT_STEP.store(21, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        21 => match reply {
            Message::ReadReply { data } => {
                if data != Vec::from(&b"the dead speak\nin their frames"[..]) {
                    graft_lies();
                }
                console::write(b"graft: the fourth window speaks in its frame\n");
                ask(board, 22, &Message::Clunk { fid: 2 });
                GRAFT_STEP.store(22, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        22 => match reply {
            Message::Clunk { .. } => {
                console::write(b"graft: the seance closes, the tree stands\n");
                GRAFT_STEP.store(23, Ordering::Relaxed);
            }
            _ => graft_lies(),
        },
        _ => {}
    }
}

// scroll_lines(): "line 1" through "line 26", one per row of words, no
// trailing newline — the last line ends mid-row on the last paper row, so
// nothing climbs off on its own. Nine short and seventeen long, one
// hundred ninety-eight bytes of paper.
fn scroll_lines() -> Vec<u8> {
    let mut out = Vec::new();
    let mut n = 1;
    while n <= 26 {
        if n > 1 {
            out.push(b'\n');
        }
        out.extend_from_slice(b"line ");
        if n >= 10 {
            out.push(b'0' + (n / 10) as u8);
        }
        out.push(b'0' + (n % 10) as u8);
        n += 1;
    }
    out
}

// three_windows_stand(): the final list must name exactly the survivors —
// ids 1, 3 and 4 — with the newest wearing the light.
fn three_windows_stand(data: &[u8]) -> bool {
    let lines: Vec<&[u8]> = data.split(|c| *c == b'\n').filter(|l| !l.is_empty()).collect();
    if lines.len() != 3 {
        return false;
    }
    let cols: Vec<Vec<u32>> = lines.iter().map(|l| col_nums(l)).collect();
    let ids: Vec<u32> = cols.iter().filter_map(|c| c.first().copied()).collect();
    if ids != vec![1, 3, 4] {
        return false;
    }
    let current = cols.iter().position(|c| c.get(3) == Some(&1));
    current == Some(2)
}

fn col_nums(line: &[u8]) -> Vec<u32> {
    let mut out = Vec::new();
    for token in line.split(|c| *c == b' ') {
        if token.is_empty() {
            continue;
        }
        if token.iter().all(|c| c.is_ascii_digit()) {
            let mut v: u32 = 0;
            for c in token {
                v = v * 10 + (c - b'0') as u32;
            }
            out.push(v);
        }
    }
    out
}

fn graft_lies() -> ! {
    console::write(b"graft: the tree lies\n");
    boot::halt();
}

// two_windows_stand(): the wctl read must name both windows, each with
// its rectangle, and the named id must be the one wearing the light.
fn two_windows_stand(data: &[u8], current: u32) -> bool {
    let lines: Vec<&[u8]> = data.split(|c| *c == b'\n').filter(|l| !l.is_empty()).collect();
    if lines.len() != 2 {
        return false;
    }
    let first = cols(lines[0]);
    let second = cols(lines[1]);
    if first.is_empty() || second.is_empty() {
        return false;
    }
    let ids = (first[0], second[0]);
    if ids != (1, 2) {
        return false;
    }
    // the wctl line: id hidden real current minx miny maxx maxy name
    let cur = if current == 1 { &first } else { &second };
    let other = if current == 1 { &second } else { &first };
    cur[3] == 1 && other[3] == 0
}

fn window_hidden(data: &[u8], id: u32) -> bool {
    for line in data.split(|c| *c == b'\n').filter(|l| !l.is_empty()) {
        let cols = cols(line);
        if cols.len() >= 8 && cols[0] == id {
            return cols[1] == 1 && cols[2] == 0;
        }
    }
    false
}

fn one_window_left(data: &[u8]) -> bool {
    let lines: Vec<&[u8]> = data.split(|c| *c == b'\n').filter(|l| !l.is_empty()).collect();
    lines.len() == 1 && cols(lines[0]).first() == Some(&1)
}

fn cols(line: &[u8]) -> Vec<u32> {
    let mut out = Vec::new();
    for token in line.split(|c| *c == b' ') {
        if token.is_empty() {
            continue;
        }
        if token.iter().all(|c| c.is_ascii_digit()) {
            let mut v: u32 = 0;
            for c in token {
                v = v * 10 + (c - b'0') as u32;
            }
            out.push(v);
        }
    }
    out
}

fn phantom_step(gated: bool) {
    let slot = sched::current();

    let board = match board2_ref() {
        Some(board) => board,
        None => return,
    };
    // The disk report comes out before the nap: the driver spoke at its
    // entry, and the first dispatch prints what it said.
    let mut frame = Vec::new();
    board.read(&board.rsp, &mut frame);
    if !frame.is_empty() {
        if frame[0] == b'D' {
            DISK_SAID.store(true, Ordering::Release);
            let sectors = bell_of(&frame);
            console::write(b"sepulcher: ");
            if sectors == 0 {
                console::write(b"no disk on the bus\n");
            } else {
                console::write(b"the disk answers, ");
                write_num(sectors);
                console::write(b" sectors\n");
            }
        } else if frame[0] == b'W' {
            // The wire speaks at the driver's entry, before the nap: probe,
            // gateway, echoes — each line a frame the driver posted and the
            // gate prints. Keys never ring a capital W. The last echo is
            // also the graft's starting bell: the rio seance waits until
            // the wire has said its piece, so the two talks never tangle.
            console::write(b"cobweb: ");
            console::write(&frame[1..]);
            console::write(b"\n");
            if frame[1..].starts_with(b"3 echoes") {
                GRAFT_GO.store(true, Ordering::Release);
                sched::wakeup(4);
            }
        } else {
            console::write(b"phantom hears: ");
            console::write(&frame);
            console::write(b"\n");
            // The bell is 'p': the phoenix rings, marrow dies in mid-dispatch and
            // finishes the very same dispatch risen. The incision is 'a': the
            // autopsy opens the living corpse on the spot. The count after the
            // colon is the phantom's own — the kernel reads it, never keeps it.
            if frame[0] == b'p' {
                phoenix::toll(frame[0], bell_of(&frame));
            }
            if frame[0] == b'a' {
                autopsy::open(frame[0], bell_of(&frame));
            }
            if frame[0] == b'b' && SEP.load(Ordering::Acquire) == 0 {
                sep_ask(
                    seance::venti::VR_BURY_DISK,
                    &[0; 20],
                    OSSUARY_BLOCK_A,
                );
                SEP.store(1, Ordering::Relaxed);
                sched::wakeup(2);
            }
            if frame[0] == b'x' && SEP.load(Ordering::Acquire) == 0 {
                let score = seance::venti::sha1(OSSUARY_BLOCK_A);
                sep_ask(seance::venti::VR_READ_DISK, &score, &[]);
                SEP.store(101, Ordering::Relaxed);
                sched::wakeup(2);
            }
            // The incision 's': the necromancer names the victim, one page
            // of the phantom's rest goes to the vault, and the corpse
            // misses it on its very next breath.
            if frame[0] == b's' && SEP.load(Ordering::Acquire) == 0 {
                swap_command();
            }
        }
    }
    // The first shift is a nap: the CI counts five ticks of pulse across
    // it, and the sepulcher rounds start only after the wake. A yield owns
    // the nap, a tick does not — a tick once caught the corpse in the
    // middle of its driver's probe and put it to sleep halfway through.
    if gated && NAP.swap(false, Ordering::Relaxed) {
        console::write(b"clock: the phantom naps 300 ticks\n");
        sched::sleep_ticks(slot, 5 * sched::TICK_HZ);
        return;
    }
    while let Some(code) = keyq_peek() {
        if !board.post(&board.req, &[code]) {
            break;
        }
        keyq_pop();
    }
    // The keeper answered the disk wire: the ossuary may sleep no longer.
    if board4_ref()
        .map(|b| b.rsp.head.load(Ordering::Acquire) != b.rsp.tail.load(Ordering::Acquire))
        .unwrap_or(false)
    {
        sched::wakeup(2);
    }
    // Sleep only after the disk has spoken. A tick can catch the probe
    // halfway through, and the voice that would wake the sleeper is the
    // probe's own report — sleeping before it lands buries the driver
    // alive, with no key ever coming to dig it out.
    if DISK_SAID.load(Ordering::Acquire)
        && wire_done()
        && board.req.head.load(Ordering::Acquire) == board.req.tail.load(Ordering::Acquire)
        && board.rsp.head.load(Ordering::Acquire) == board.rsp.tail.load(Ordering::Acquire)
        && keyq_peek().is_none()
        && SEP.load(Ordering::Acquire) == 0
    {
        sched::sleep(slot);
    }
}

fn sep_ask(op: u8, score: &[u8; 20], body: &[u8]) {
    let board = match board5_ref() {
        Some(board) => board,
        None => {
            console::serial(b"sepulcher: the wire is gone\n");
            boot::halt();
        }
    };
    let ask = seance::venti::encode_venti(op, seance::venti::VT_DATA, score, body);
    if !board.post(&board.req, &ask) {
        console::serial(b"sepulcher: the question would not land\n");
        boot::halt();
    }
}

// sep_step(): the kernel's side of the sepulcher round. One VRPC at a time
// over the fifth board; the phantom keeps yielding while a round is in
// flight, so the ossuary's dance and the driver's queue both move.
fn sep_step() {
    let step = SEP.load(Ordering::Acquire);
    if step == 0 {
        return;
    }
    let board = match step {
        20..=32 => board6_ref(),
        _ => board5_ref(),
    };
    let board = match board {
        Some(board) => board,
        None => return,
    };
    let mut bytes = Vec::new();
    if !board.read(&board.rsp, &mut bytes) {
        return;
    }
    let reply = match seance::venti::decode_venti(&bytes) {
        Some(reply) => reply,
        None => {
            console::serial(b"sepulcher: the keeper spoke nonsense\n");
            boot::halt();
        }
    };
    let refused =
        reply.op == seance::venti::VR_FAIL | seance::venti::REPLY_FLAG;
    match step {
        1 => {
            if refused {
                sep_refused(&reply);
            }
            let score = reply.score;
            console::write(b"sepulcher: buried ");
            write_score_hex(&score);
            console::write(b"\n");
            unsafe {
                core::ptr::addr_of_mut!(SEP_SCORE_A)
                    .as_mut()
                    .unwrap()
                    .copy_from_slice(&score);
            }
            sep_ask(
                seance::venti::VR_BURY_DISK,
                &[0; 20],
                OSSUARY_BLOCK_A,
            );
            SEP.store(2, Ordering::Relaxed);
        }
        2 => {
            if refused {
                sep_refused(&reply);
            }
            let score = reply.score;
            let buried = unsafe { core::ptr::addr_of!(SEP_SCORE_A).as_ref().unwrap() };
            if score != *buried {
                console::write(b"sepulcher: two graves for one body, the disk lies\n");
                boot::halt();
            }
            console::write(b"sepulcher: the same grave, ");
            write_score_hex(&score);
            console::write(b"\n");
            sep_ask(
                seance::venti::VR_BURY_DISK,
                &[0; 20],
                OSSUARY_BLOCK_B,
            );
            SEP.store(3, Ordering::Relaxed);
        }
        3 => {
            if refused {
                sep_refused(&reply);
            }
            let score = reply.score;
            console::write(b"sepulcher: buried ");
            write_score_hex(&score);
            console::write(b"\n");
            unsafe {
                core::ptr::addr_of_mut!(SEP_SCORE_B)
                    .as_mut()
                    .unwrap()
                    .copy_from_slice(&score);
            }
            console::write(b"sepulcher: the crypt is on the disk, 2 bodies\n");
            SEP.store(0, Ordering::Relaxed);
        }
        101 | 102 => {
            if refused {
                sep_refused(&reply);
            }
            let body: &[u8] = match step {
                101 => OSSUARY_BLOCK_A,
                _ => OSSUARY_BLOCK_B,
            };
            let hash = seance::venti::sha1(body);
            if reply.data != body || hash != reply.score {
                console::write(b"sepulcher: the dead came back wrong\n");
                boot::halt();
            }
            console::write(b"sepulcher: ");
            write_score_hex(&hash);
            console::write(b" rose byte-equal\n");
            let next_score = match step {
                101 => seance::venti::sha1(OSSUARY_BLOCK_B),
                _ => seance::venti::sha1(b"nobody"),
            };
            sep_ask(seance::venti::VR_READ_DISK, &next_score, &[]);
            SEP.store(step + 1, Ordering::Relaxed);
        }
        103 => {
            if !refused {
                console::write(b"sepulcher: a stranger rose from an empty grave\n");
                boot::halt();
            }
            console::write(b"sepulcher: the crypt refuses: ");
            console::write(&reply.data);
            console::write(b"\n");
            console::write(b"sepulcher: the dead rose, 2 bodies byte-equal\n");
            SEP.store(0, Ordering::Relaxed);
        }
        20..=22 => {
            if refused {
                sep_refused(&reply);
            }
            let chunk = (step - 20) as usize;
            let entry = unsafe { *core::ptr::addr_of!(SWAP_ENTRY).as_ref().unwrap() };
            if !vm::swap_set_score(entry, chunk, &reply.score) {
                console::serial(b"swap: the ledger lost the burying\n");
                boot::halt();
            }
            if step < 22 {
                let at = match chunk {
                    0 => 1366,
                    _ => 2732,
                };
                let take = match chunk {
                    0 => 1366,
                    _ => 1364,
                };
                let body = unsafe {
                    core::slice::from_raw_parts(
                        core::ptr::addr_of!(SWAP_STAGE).as_ref().unwrap().as_ptr().add(at),
                        take,
                    )
                };
                let vault = match board6_ref() {
                    Some(vault) => vault,
                    None => {
                        console::serial(b"swap: the vault wire is gone\n");
                        boot::halt();
                    }
                };
                let ask = seance::venti::encode_venti(
                    seance::venti::VR_WRITE,
                    seance::venti::VT_DATA,
                    &[0; 20],
                    body,
                );
                if !vault.post(&vault.req, &ask) {
                    console::serial(b"swap: a chunk would not land\n");
                    boot::halt();
                }
                SEP.store(step + 1, Ordering::Relaxed);
                sched::wakeup(2);
                return;
            }
            let frame = unsafe { *core::ptr::addr_of!(SWAP_FRAME).as_ref().unwrap() };
            vm::free_frame(frame);
            console::write(b"swap: the page went to the vault ");
            unsafe {
                write_score_hex(&*core::ptr::addr_of!(SWAP_PAGE_SCORE).as_ref().unwrap());
            }
            console::write(b"\n");
            SEP.store(0, Ordering::Relaxed);
        }
        30..=32 => {
            if refused {
                sep_refused(&reply);
            }
            let chunk = (step - 30) as usize;
            let take = match chunk {
                2 => 1364,
                _ => 1366,
            };
            if reply.data.len() != take {
                console::serial(b"swap: a chunk came back the wrong size\n");
                boot::halt();
            }
            unsafe {
                let stage = core::ptr::addr_of_mut!(SWAP_STAGE).as_mut().unwrap();
                let at = match chunk {
                    0 => 0,
                    1 => 1366,
                    _ => 2732,
                };
                stage[at..at + take].copy_from_slice(&reply.data);
            }
            if step < 32 {
                let scores = unsafe { *core::ptr::addr_of!(SWAP_SCORES).as_ref().unwrap() };
                let vault = match board6_ref() {
                    Some(vault) => vault,
                    None => {
                        console::serial(b"swap: the vault wire is gone\n");
                        boot::halt();
                    }
                };
                let ask = seance::venti::encode_venti(
                    seance::venti::VR_READ,
                    seance::venti::VT_DATA,
                    &scores[chunk + 1],
                    &[],
                );
                if !vault.post(&vault.req, &ask) {
                    console::serial(b"swap: an exhume would not land\n");
                    boot::halt();
                }
                SEP.store(step + 1, Ordering::Relaxed);
                sched::wakeup(2);
                return;
            }
            let frame = match vm::alloc_frame() {
                Some(frame) => frame,
                None => {
                    console::serial(b"swap: no frame for the returning page\n");
                    boot::halt();
                }
            };
            unsafe {
                let dst = (frame + vm::hhdm()) as *mut u8;
                let stage = core::ptr::addr_of!(SWAP_STAGE).as_ref().unwrap();
                core::ptr::copy_nonoverlapping(stage.as_ptr(), dst, 4096);
            }
            let space = unsafe { *core::ptr::addr_of!(SWAP_SPACE).as_ref().unwrap() };
            let vaddr = unsafe { *core::ptr::addr_of!(SWAP_VADDR).as_ref().unwrap() };
            let flags = unsafe { *core::ptr::addr_of!(SWAP_FLAGS).as_ref().unwrap() };
            if !vm::install_page(space, vaddr, frame, flags) {
                console::serial(b"swap: the page would not sit back down\n");
                boot::halt();
            }
            let slot = unsafe { *core::ptr::addr_of!(SWAP_SLOT).as_ref().unwrap() };
            sched::wakeup(slot);
            let stage = unsafe { *core::ptr::addr_of!(SWAP_STAGE).as_ref().unwrap() };
            let page_score = seance::venti::sha1(&stage);
            let space = unsafe { *core::ptr::addr_of!(SWAP_SPACE).as_ref().unwrap() };
            let vaddr = unsafe { *core::ptr::addr_of!(SWAP_VADDR).as_ref().unwrap() };
            if let Some(idx) = vm::swap_lookup(space, vaddr) {
                vm::swap_take(idx);
            }
            console::write(b"swap: the page came back ");
            write_score_hex(&page_score);
            console::write(b"\n");
            SEP.store(0, Ordering::Relaxed);
        }
        _ => {}
    }
}

fn sep_refused(reply: &seance::venti::VentiFrame) {
    console::write(b"sepulcher: the crypt refuses: ");
    console::write(&reply.data);
    console::write(b"\n");
    boot::halt();
}

// swap_command(): the 's' key. One page of the phantom's rest goes dark
// first, the ledger entry stands at once (a miss mid-bury must find it),
// and the page rides the vault wire in eight pieces; the frame comes
// back to the holes when the last score lands.
fn swap_command() {
    let pte = vm::dump_pte(vm::PHANTOM_STACK_PAGE);
    if pte >= 0xDEAD_0000_0000_0000 || pte & 1 == 0 {
        console::write(b"swap: nothing to bury on the phantom's rest\n");
        return;
    }
    let frame = pte & vm::PT_ADDR_MASK;
    let flags = pte & 0xfff | pte & (1 << 63);
    vm::swap_clear(vm::PHANTOM_STACK_PAGE);
    unsafe {
        let stage = core::ptr::addr_of_mut!(SWAP_STAGE).as_mut().unwrap();
        let src = (frame + vm::hhdm()) as *const u8;
        core::ptr::copy_nonoverlapping(src, stage.as_mut_ptr(), 4096);
        *core::ptr::addr_of_mut!(SWAP_PAGE_SCORE).as_mut().unwrap() = seance::venti::sha1(stage);
        *core::ptr::addr_of_mut!(SWAP_SPACE).as_mut().unwrap() = vm::cr3_value() & vm::PT_ADDR_MASK;
        *core::ptr::addr_of_mut!(SWAP_VADDR).as_mut().unwrap() = vm::PHANTOM_STACK_PAGE;
        *core::ptr::addr_of_mut!(SWAP_FLAGS).as_mut().unwrap() = flags;
        *core::ptr::addr_of_mut!(SWAP_FRAME).as_mut().unwrap() = frame;
    }
    let empty = [[0u8; 20]; 3];
    let space = unsafe { *core::ptr::addr_of!(SWAP_SPACE).as_ref().unwrap() };
    let vaddr = unsafe { *core::ptr::addr_of!(SWAP_VADDR).as_ref().unwrap() };
    let idx = match vm::swap_remember(space, vaddr, flags, &empty) {
        Some(idx) => idx,
        None => {
            console::serial(b"swap: the ledger is full, the page stays home\n");
            boot::halt();
        }
    };
    unsafe {
        *core::ptr::addr_of_mut!(SWAP_ENTRY).as_mut().unwrap() = idx;
    }
    let stage = unsafe { core::ptr::addr_of!(SWAP_STAGE).as_ref().unwrap() };
    let vault = match board6_ref() {
        Some(vault) => vault,
        None => {
            console::serial(b"swap: the vault wire is gone\n");
            boot::halt();
        }
    };
    let ask = seance::venti::encode_venti(seance::venti::VR_WRITE, seance::venti::VT_DATA, &[0; 20], &stage[0..1366]);
    if !vault.post(&vault.req, &ask) {
        console::serial(b"swap: the first chunk would not land\n");
        boot::halt();
    }
    SEP.store(20, Ordering::Relaxed);
    sched::wakeup(2);
}

// swap_step(): the pit. A faulted corpse waits here for its ground;
// when the wire is free, the first sleeper's page starts its ride home.
fn swap_step() {
    if SEP.load(Ordering::Acquire) != 0 {
        return;
    }
    let head = unsafe { *core::ptr::addr_of!(SWAP_Q_HEAD).as_ref().unwrap() };
    let tail = unsafe { *core::ptr::addr_of!(SWAP_Q_TAIL).as_ref().unwrap() };
    if head == tail {
        return;
    }
    let (slot, space, vaddr, idx) =
        unsafe { core::ptr::addr_of!(SWAP_Q).as_ref().unwrap()[tail % SWAP_Q_N] };
    let (scores, flags) = match vm::swap_scores(idx) {
        Some(found) => found,
        None => {
            unsafe {
                *core::ptr::addr_of_mut!(SWAP_Q_TAIL).as_mut().unwrap() = tail + 1;
            }
            return;
        }
    };
    unsafe {
        *core::ptr::addr_of_mut!(SWAP_SCORES).as_mut().unwrap() = scores;
        *core::ptr::addr_of_mut!(SWAP_FLAGS).as_mut().unwrap() = flags;
        *core::ptr::addr_of_mut!(SWAP_SPACE).as_mut().unwrap() = space;
        *core::ptr::addr_of_mut!(SWAP_VADDR).as_mut().unwrap() = vaddr;
        *core::ptr::addr_of_mut!(SWAP_SLOT).as_mut().unwrap() = slot;
        *core::ptr::addr_of_mut!(SWAP_Q_TAIL).as_mut().unwrap() = tail + 1;
    }
    let vault = match board6_ref() {
        Some(vault) => vault,
        None => {
            console::serial(b"swap: the vault wire is gone\n");
            boot::halt();
        }
    };
    let ask = seance::venti::encode_venti(seance::venti::VR_READ, seance::venti::VT_DATA, &scores[0], &[]);
    if !vault.post(&vault.req, &ask) {
        console::serial(b"swap: the first exhume would not land\n");
        boot::halt();
    }
    SEP.store(30, Ordering::Relaxed);
    sched::wakeup(2);
}

fn swap_queued(slot: usize, page: u64) -> bool {
    unsafe {
        let head = *core::ptr::addr_of!(SWAP_Q_HEAD).as_ref().unwrap();
        let tail = *core::ptr::addr_of!(SWAP_Q_TAIL).as_ref().unwrap();
        for i in tail..head {
            let (s, _, v, _) = core::ptr::addr_of!(SWAP_Q).as_ref().unwrap()[i % SWAP_Q_N];
            if s == slot && v == page {
                return true;
            }
        }
        false
    }
}

fn swap_push(slot: usize, space: u64, page: u64, idx: usize) {
    unsafe {
        let head = *core::ptr::addr_of_mut!(SWAP_Q_HEAD).as_mut().unwrap();
        let tail = *core::ptr::addr_of!(SWAP_Q_TAIL).as_ref().unwrap();
        if head - tail >= SWAP_Q_N {
            console::serial(b"swap: the pit is crowded, a sleeper is lost\n");
            boot::halt();
        }
        core::ptr::addr_of_mut!(SWAP_Q).as_mut().unwrap()[head % SWAP_Q_N] =
            (slot, space, page, idx);
        *core::ptr::addr_of_mut!(SWAP_Q_HEAD).as_mut().unwrap() = head + 1;
    }
}

// page_fault_gate(): vector 14. A corpse missed its page. A page the
// swapper buried comes back from the vault; the sleeper hands the
// machine to whoever walks next, and the keeper is woken to serve the
// ride. A miss the ledger never heard of stops the seance — a corpse
// walking on nothing is a lie the kernel will not tell.
#[unsafe(no_mangle)]
pub extern "C" fn page_fault_gate(frame: *mut cpu::SwitchFrame) -> u64 {
    let cr2: u64;
    unsafe {
        asm!("mov {}, cr2", out(reg) cr2, options(nostack, preserves_flags));
    }
    if cr2 >= 0x8000_0000 {
        console::serial(b"vm: the kernel dug into shadow at ");
        console::serial_num(cr2);
        console::serial(b"\n");
        boot::halt();
    }
    if unsafe { (*frame).cs } != crate::cpu::USER_CODE as u64 {
        console::serial(b"vm: the kernel itself missed a page at rip ");
        console::serial_num(unsafe { (*frame).rip });
        console::serial(b"\n");
        boot::halt();
    }
    let slot = sched::current();
    if slot == 2 {
        console::serial(b"vm: the keeper's own page is out, no one serves\n");
        boot::halt();
    }
    let space = sched::cr3_of(slot) & vm::PT_ADDR_MASK;
    let page = cr2 & !0xfff;
    let idx = match vm::swap_lookup(space, page) {
        Some(idx) => idx,
        None => {
            console::serial(b"vm: no ground under the corpse cr2 ");
            console::serial_num(cr2);
            console::serial(b" slot ");
            console::serial_num(slot as u64);
            console::serial(b" role ");
            console::serial_num(sched::role_of(slot));
            console::serial(b" rip ");
            console::serial_num(unsafe { (*frame).rip });
            console::serial(b"\n");
            boot::halt();
        }
    };
    if !swap_queued(slot, page) {
        swap_push(slot, space, page, idx);
    }
    sched::save(slot, unsafe { &*frame });
    sched::sleep(slot);
    sched::wakeup(2);
    let next = sched::pick(slot);
    if sched::state_of(next) == sched::SRUN {
        vm::use_space(sched::cr3_of(next));
        return core::ptr::from_ref(sched::frame_of(next)) as u64;
    }
    console::serial(b"vm: no one to walk while the page is out\n");
    boot::halt();
}

// bell_of(): the phantom signs every echo with its own count — p:7, a:8.
fn bell_of(frame: &[u8]) -> u64 {
    if frame.len() < 3 || frame[1] != b':' {
        return 0;
    }
    let mut v = 0u64;
    for &b in &frame[2..] {
        if !b.is_ascii_digit() {
            break;
        }
        v = v * 10 + (b - b'0') as u64;
    }
    v
}

fn ask(board: &Board, tag: u16, msg: &Message) {
    let bytes = encode_tagged(tag, msg);
    if !board.post(&board.req, &bytes) {
        console::serial(b"ouija: the question would not land\n");
        boot::halt();
    }
}

// organ_counters(): the counters the autopsy shows, straight from the
// statics — read at the moment of the cut.
pub(crate) fn organ_counters() -> (u64, u64, u64) {
    (
        STEP.load(Ordering::Relaxed),
        OSSUARY_STEP.load(Ordering::Acquire),
        LICH.load(Ordering::Acquire),
    )
}

// seal_statics(): the phoenix's last read of marrow's own organs —
// counters, boards, screen pointer, gate stack.
pub(crate) fn seal_statics(c: &mut phoenix::Crypt) {
    c.step = STEP.load(Ordering::Relaxed);
    c.ossuary_step = OSSUARY_STEP.load(Ordering::Acquire);
    c.lich = LICH.load(Ordering::Acquire);
    c.board1 = BOARD_FRAME.load(Ordering::Acquire);
    c.board2 = BOARD2_FRAME.load(Ordering::Acquire);
    c.fb = boot::framebuffer().map_or(0, |f| core::ptr::from_ref(f) as u64);
    c.fb_rev = boot::framebuffer_revision();
    c.gate_top = GATE_TOP.load(Ordering::Acquire);
    c.ticks = sched::ticks();
    c.board3 = BOARD3_FRAME.load(Ordering::Acquire);
    c.board4 = BOARD4_FRAME.load(Ordering::Acquire);
    c.board5 = BOARD5_FRAME.load(Ordering::Acquire);
    c.acolyte_step = ACOLYTE_STEP.load(Ordering::Relaxed);
    unsafe {
        c.score_a = *core::ptr::addr_of!(OSSUARY_SCORE_A).as_ref().unwrap();
    }
}

// wipe_statics(): the death. Counters to zero, the heap to ash — every
// static the dead kernel owned is erased.
pub(crate) fn wipe_statics() {
    STEP.store(0, Ordering::Relaxed);
    OSSUARY_STEP.store(0, Ordering::Relaxed);
    LICH.store(0, Ordering::Relaxed);
    BOARD_FRAME.store(0, Ordering::Relaxed);
    BOARD2_FRAME.store(0, Ordering::Relaxed);
    BOARD3_FRAME.store(0, Ordering::Relaxed);
    BOARD4_FRAME.store(0, Ordering::Relaxed);
    BOARD5_FRAME.store(0, Ordering::Relaxed);
    GATE_TOP.store(0, Ordering::Relaxed);
    ACOLYTE_STEP.store(0, Ordering::Relaxed);
    // A dead kernel's sepulcher round is dead: the disk keeps the bodies,
    // a risen kernel starts the round over if the key comes again.
    SEP.store(0, Ordering::Relaxed);
    DISK_SAID.store(false, Ordering::Relaxed);
    sched::set_ticks(0);
    unsafe {
        core::ptr::write_bytes(
            core::ptr::addr_of_mut!(OSSUARY_SCORE_A).as_mut().unwrap(),
            0,
            1,
        );
        core::ptr::write_bytes(core::ptr::addr_of_mut!(POOL).cast::<u8>(), 0, POOL_LEN);
        *core::ptr::addr_of_mut!(SEEDED).as_mut().unwrap() = false;
        core::ptr::addr_of_mut!(HOLES).as_mut().unwrap().restore(&[]);
        *core::ptr::addr_of_mut!(SWAP_Q_HEAD).as_mut().unwrap() = 0;
        *core::ptr::addr_of_mut!(SWAP_Q_TAIL).as_mut().unwrap() = 0;
    }
}

// revive_statics(): the rise. The organs walk back from the crypt exactly
// as the dead kernel left them.
pub(crate) fn revive_statics(c: &phoenix::Crypt) {
    STEP.store(c.step, Ordering::Relaxed);
    OSSUARY_STEP.store(c.ossuary_step, Ordering::Relaxed);
    LICH.store(c.lich, Ordering::Relaxed);
    BOARD_FRAME.store(c.board1, Ordering::Relaxed);
    BOARD2_FRAME.store(c.board2, Ordering::Relaxed);
    BOARD3_FRAME.store(c.board3, Ordering::Relaxed);
    BOARD4_FRAME.store(c.board4, Ordering::Relaxed);
    BOARD5_FRAME.store(c.board5, Ordering::Relaxed);
    GATE_TOP.store(c.gate_top, Ordering::Relaxed);
    ACOLYTE_STEP.store(c.acolyte_step, Ordering::Relaxed);
    sched::set_ticks(c.ticks);
    unsafe {
        core::ptr::addr_of_mut!(OSSUARY_SCORE_A)
            .as_mut()
            .unwrap()
            .copy_from_slice(&c.score_a);
    }
}

struct Marrow;

const POOL_LEN: usize = 131072;
static mut POOL: [u8; POOL_LEN] = [0; POOL_LEN];
static mut HOLES: Holes<96> = Holes::new();
static mut SEEDED: bool = false;

unsafe impl GlobalAlloc for Marrow {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() == 0 {
            return core::ptr::null_mut();
        }
        let holes = core::ptr::addr_of_mut!(HOLES).as_mut().unwrap();
        if !*core::ptr::addr_of_mut!(SEEDED).as_mut().unwrap() {
            holes.seed(
                core::ptr::addr_of_mut!(POOL).cast::<u8>() as u64,
                POOL_LEN as u64,
            );
            *core::ptr::addr_of_mut!(SEEDED).as_mut().unwrap() = true;
        }
        match holes.take(layout.size() as u64, layout.align() as u64) {
            Some(at) => at as usize as *mut u8,
            None => core::ptr::null_mut(),
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        core::ptr::addr_of_mut!(HOLES)
            .as_mut()
            .unwrap()
            .give(ptr as u64, layout.size() as u64);
    }
}

#[global_allocator]
static HEAP: Marrow = Marrow;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    console::write(b"marrow panic: ");
    if let Some(loc) = info.location() {
        console::write(loc.file().as_bytes());
    }
    console::write(b"\n");
    boot::halt();
}
