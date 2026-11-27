#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use core::alloc::{GlobalAlloc, Layout};
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU64, Ordering};

use seance::transport::Board;
use seance::{encode_tagged, decode_reply_tagged, Message, VERSION_9P};

mod boot;
mod console;
mod cpu;
mod font;
#[allow(dead_code)]
mod sched;
mod vm;

static SEXTON: &[u8] = include_bytes!(env!("SEXTON_BIN_PATH"));
static PHANTOM: &[u8] = include_bytes!(env!("PHANTOM_BIN_PATH"));
static STEP: AtomicU64 = AtomicU64::new(1);
static BOARD_FRAME: AtomicU64 = AtomicU64::new(0);
static BOARD2_FRAME: AtomicU64 = AtomicU64::new(0);
static MODE: AtomicU64 = AtomicU64::new(0);

const MODE_SEXTON: u64 = 0;
const MODE_PHANTOM: u64 = 1;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    boot::prepare();
    let mut attached = false;
    if let Some(framebuffer) = boot::framebuffer() {
        console::attach(framebuffer, boot::framebuffer_revision());
        attached = true;
    }
    console::write(b"necrosis 0.4.0 x86_64\n");
    console::write(b"requiem: the corpse breathes on its own\n");
    if !attached {
        console::write(b"no screen, the seance goes on voices only\n");
    }
    vm::init();
    cpu::init();
    let shared = match vm::alloc_board(vm::BOARD_ADDR) {
        Some(frame) => (frame, vm::BOARD_ADDR),
        None => {
            console::serial(b"ouija: no page for the board\n");
            boot::halt();
        }
    };
    BOARD_FRAME.store(shared.0, Ordering::Release);
    unsafe {
        (*((shared.0 + vm::hhdm()) as *mut Board)).init();
    }
    let board = unsafe { &*((shared.0 + vm::hhdm()) as *const Board) };
    console::serial(b"ouija: board on a page in ring 3\n");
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
    let gate_stack = match vm::alloc_frame() {
        Some(frame) => frame + 0x1000 + vm::hhdm(),
        None => {
            console::serial(b"cpu: no stack for the gate\n");
            boot::halt();
        }
    };
    cpu::set_kernel_stack(gate_stack);
    let call = encode_tagged(
        1,
        &Message::Version {
            msize: seance::transport::MAX_MSG as u32,
            version: String::from(VERSION_9P),
        },
    );
    if !board.post(&board.req, &call) {
        console::serial(b"ouija: the first question would not land\n");
        boot::halt();
    }
    console::write(b"seance: calling the gravekeeper\n");
    cpu::enter_user(entry, vm::STACK_TOP, vm::BOARD_ADDR);
}

fn board2_ref() -> Option<&'static Board> {
    let frame_phys = BOARD2_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

fn board_ref() -> Option<&'static Board> {
    let frame_phys = BOARD_FRAME.load(Ordering::Acquire);
    if frame_phys == 0 {
        return None;
    }
    Some(unsafe { &*((frame_phys + vm::hhdm()) as *const Board) })
}

#[unsafe(no_mangle)]
pub extern "C" fn session_step() -> u64 {
    if MODE.load(Ordering::Acquire) == MODE_PHANTOM {
        return phantom_step();
    }
    let board = match board_ref() {
        Some(board) => board,
        None => return 0,
    };
    let bytes = match board.peek(&board.rsp) {
        Some(bytes) => bytes.to_vec(),
        None => return 0,
    };
    board.take(&board.rsp);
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
            return summon_phantom();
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
    0
}

fn phantom_step() -> u64 {
    let board = match board2_ref() {
        Some(board) => board,
        None => return 0,
    };
    let frame = match board.peek(&board.rsp) {
        Some(frame) => frame.to_vec(),
        None => return 0,
    };
    board.take(&board.rsp);
    if !frame.is_empty() {
        console::write(&frame);
    }
    0
}

fn summon_phantom() -> u64 {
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
    let entry = match vm::load_elf(PHANTOM) {
        Some(entry) => entry,
        None => {
            console::serial(b"phantom: unreadable corpse\n");
            boot::halt();
        }
    };
    if !vm::alloc_stack_at(vm::STACK2_TOP) {
        console::serial(b"phantom: no stack to rise on\n");
        boot::halt();
    }
    MODE.store(MODE_PHANTOM, Ordering::Release);
    console::write(b"phantom: listening to the keys\n");
    cpu::request_switch(entry, vm::STACK2_TOP, 0x3002, vm::BOARD2_ADDR)
}

fn ask(board: &Board, tag: u16, msg: &Message) {
    let bytes = encode_tagged(tag, msg);
    if !board.post(&board.req, &bytes) {
        console::serial(b"ouija: the question would not land\n");
        boot::halt();
    }
}

struct Marrow;

static mut POOL: [u8; 131072] = [0; 131072];
static mut POOL_AT: usize = 0;

unsafe impl GlobalAlloc for Marrow {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() == 0 {
            return core::ptr::null_mut();
        }
        let at = core::ptr::addr_of_mut!(POOL_AT).as_mut().unwrap();
        let spot = (*at + layout.align() - 1) & !(layout.align() - 1);
        if spot + layout.size() > POOL.len() {
            return core::ptr::null_mut();
        }
        *at = spot + layout.size();
        core::ptr::addr_of_mut!(POOL).cast::<u8>().add(spot)
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {}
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
