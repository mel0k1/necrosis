#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

use seance::transport::{Board, MAX_MSG};
use seance::{decode_request_tagged, encode_tagged, Message, VERSION_9P};

const EPITAPH: &str = "necrosis requiem 1.3\nthe corpse breathes on its own\nmarrow speaks with the dead in 9P2000\nsexton keeps the graveyard\n";
const DENIZENS: &str = "marrow the kernel\nseance the messenger\nsexton the gravekeeper\n";
const PROCESSION: &str = "the procession is formed\n";

const FILE_NONE: u8 = 0;
const FILE_EPITAPH: u8 = 1;
const FILE_DENIZENS: u8 = 2;
const FILE_PROCESSION: u8 = 3;

// The ground the first corpse serves on. A corpse spawned by the
// procession gate gets another board, and the address is how it knows
// which watch is its own.
const BOARD_ADDR: u64 = 0x3000_0000;

static mut REPLIES: usize = 0;
static mut CHILD: usize = 0;

struct Heap;

const POOL_LEN: usize = 65536;
static mut POOL: [u8; POOL_LEN] = [0; POOL_LEN];
static mut POOL_AT: usize = 0;
static mut FIDS: [u8; 16] = [FILE_NONE; 16];

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() == 0 {
            return core::ptr::null_mut();
        }
        let at = core::ptr::addr_of_mut!(POOL_AT).as_mut().unwrap();
        let spot = (*at + layout.align() - 1) & !(layout.align() - 1);
        if spot + layout.size() > POOL_LEN {
            return core::ptr::null_mut();
        }
        *at = spot + layout.size();
        core::ptr::addr_of_mut!(POOL).cast::<u8>().add(spot)
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {}
}

#[global_allocator]
static HEAP: Heap = Heap;

fn remember(fid: u32, file: u8) {
    unsafe {
        let fids = core::ptr::addr_of_mut!(FIDS).as_mut().unwrap();
        fids[(fid % 16) as usize] = file;
    }
}

fn recall(fid: u32) -> u8 {
    unsafe {
        let fids = core::ptr::addr_of_mut!(FIDS).as_mut().unwrap();
        fids[(fid % 16) as usize]
    }
}

fn forget(fid: u32) {
    remember(fid, FILE_NONE);
}

fn serve(msg: &Message) -> Message {
    match msg {
        Message::Version { .. } => Message::Version {
            msize: MAX_MSG as u32,
            version: String::from(VERSION_9P),
        },
        Message::Attach { fid, .. } => Message::Attach {
            fid: *fid,
            afid: 0,
            uname: String::from("necromancer"),
            aname: String::from("graveyard"),
        },
        Message::Walk { fid, newfid, path } => match path.first().map(|s| s.as_str()) {
            Some("epitaph") if path.len() == 1 => {
                remember(*newfid, FILE_EPITAPH);
                Message::Walk {
                    fid: *fid,
                    newfid: *newfid,
                    path: vec![],
                }
            }
            Some("denizens") if path.len() == 1 => {
                remember(*newfid, FILE_DENIZENS);
                Message::Walk {
                    fid: *fid,
                    newfid: *newfid,
                    path: vec![],
                }
            }
            Some("procession") if path.len() == 1 => {
                remember(*newfid, FILE_PROCESSION);
                Message::Walk {
                    fid: *fid,
                    newfid: *newfid,
                    path: vec![],
                }
            }
            _ => Message::Error {
                text: String::from("no such grave"),
            },
        },
        Message::Read {
            fid,
            offset,
            count,
        } => {
            let file = recall(*fid);
            let source = match file {
                FILE_EPITAPH => EPITAPH.as_bytes(),
                FILE_DENIZENS => DENIZENS.as_bytes(),
                FILE_PROCESSION => PROCESSION.as_bytes(),
                _ => {
                    return Message::Error {
                        text: String::from("open a grave before reading it"),
                    }
                }
            };
            let from = (*offset as usize).min(source.len());
            let upto = from.saturating_add(*count as usize).min(source.len());
            Message::ReadReply {
                data: source[from..upto].to_vec(),
            }
        }
        Message::Clunk { fid } => {
            forget(*fid);
            Message::Clunk { fid: *fid }
        }
        _ => Message::Error {
            text: String::from("the grave is silent"),
        },
    }
}

#[no_mangle]
pub extern "C" fn _sexton_entry(board_addr: usize) -> ! {
    unsafe {
        asm!(
            "mov ds, ax",
            "mov es, ax",
            in("ax") 0x23u16,
            options(nostack, preserves_flags)
        );
    }
    let board = unsafe { &*(board_addr as *const Board) };
    let is_helper = board_addr as u64 != BOARD_ADDR;
    loop {
        let frame = match board.peek(&board.req) {
            Some(frame) => frame.to_vec(),
            None => vec![],
        };
        if !frame.is_empty() {
            if let Some((tag, msg)) = decode_request_tagged(&frame) {
                let file = match &msg {
                    Message::Read { fid, .. } => Some(recall(*fid)),
                    _ => None,
                };
                let reply = serve(&msg);
                let bytes = encode_tagged(tag, &reply);
                if board.post(&board.rsp, &bytes) {
                    board.take(&board.req);
                    unsafe {
                        *core::ptr::addr_of_mut!(REPLIES).as_mut().unwrap() += 1;
                    }
                    // The procession read is the gravekeeper's own bell: the
                    // corpse calls the spawn gate from ring 3 and reads its
                    // child's slot in rax.
                    if file == Some(FILE_PROCESSION) {
                        let child: u64;
                        unsafe {
                            asm!("int 0x81", out("rax") child, in("rdi") 1u64);
                        }
                        unsafe {
                            *core::ptr::addr_of_mut!(CHILD).as_mut().unwrap() = child as usize;
                        }
                    }
                }
            } else {
                board.take(&board.req);
            }
        } else {
            let replies = unsafe { *core::ptr::addr_of!(REPLIES).as_ref().unwrap() };
            let child = unsafe { *core::ptr::addr_of!(CHILD).as_ref().unwrap() };
            if is_helper && replies >= 5 {
                // The watch is served and witnessed: the acolyte buries
                // itself, and the exit gate never returns.
                unsafe {
                    asm!("int 0x82", in("rdi") replies as u64, options(noreturn));
                }
            }
            if !is_helper && child != 0 {
                // The V6 wait: blocks in the gate while the child walks,
                // comes home with its status in rax and its slot in rdx.
                // Both are the kernel's story to tell; the corpse only
                // needs the registers not to lie afterwards.
                unsafe {
                    asm!("int 0x83", out("rax") _, lateout("rdx") _);
                }
            }
        }
        unsafe {
            asm!("int 0x80");
        }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe {
            asm!("pause", options(nomem, nostack, preserves_flags));
        }
    }
}
