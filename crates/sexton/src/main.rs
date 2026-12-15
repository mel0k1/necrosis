#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

use charnel::Holes;
use seance::transport::{Board, SPAN_MSG};
use seance::{decode_request_tagged, encode_tagged, Dir, Message, Qid, VERSION_9P};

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
static mut HOLES: Holes<96> = Holes::new();
static mut SEEDED: bool = false;

unsafe impl GlobalAlloc for Heap {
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
            Some(at) => core::ptr::addr_of_mut!(POOL).cast::<u8>().add(at as usize),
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

const FID_CAP: usize = 64;
static mut FID_KEY: [u32; FID_CAP] = [0; FID_CAP];
static mut FID_FILE: [u8; FID_CAP] = [FILE_NONE; FID_CAP];
const IOUNIT: u32 = (SPAN_MSG - 32) as u32;

#[global_allocator]
static HEAP: Heap = Heap;

fn remember(fid: u32, file: u8) -> bool {
    unsafe {
        let keys = core::ptr::addr_of_mut!(FID_KEY).as_mut().unwrap();
        let files = core::ptr::addr_of_mut!(FID_FILE).as_mut().unwrap();
        let mut free = FID_CAP;
        for i in 0..FID_CAP {
            if keys[i] == fid && files[i] != FILE_NONE {
                files[i] = file;
                return true;
            }
            if files[i] == FILE_NONE && free == FID_CAP {
                free = i;
            }
        }
        if free == FID_CAP {
            return false;
        }
        keys[free] = fid;
        files[free] = file;
        true
    }
}

fn recall(fid: u32) -> u8 {
    unsafe {
        let keys = core::ptr::addr_of_mut!(FID_KEY).as_mut().unwrap();
        let files = core::ptr::addr_of_mut!(FID_FILE).as_mut().unwrap();
        for i in 0..FID_CAP {
            if keys[i] == fid && files[i] != FILE_NONE {
                return files[i];
            }
        }
        FILE_NONE
    }
}

fn forget(fid: u32) {
    unsafe {
        let keys = core::ptr::addr_of_mut!(FID_KEY).as_mut().unwrap();
        let files = core::ptr::addr_of_mut!(FID_FILE).as_mut().unwrap();
        for i in 0..FID_CAP {
            if keys[i] == fid && files[i] != FILE_NONE {
                files[i] = FILE_NONE;
            }
        }
    }
}

fn file_qid(file: u8) -> Qid {
    Qid {
        typ: 0,
        vers: 0,
        path: file as u64,
    }
}

fn file_dir(file: u8) -> Dir {
    let (name, length) = match file {
        FILE_EPITAPH => ("epitaph", EPITAPH.len() as u64),
        FILE_DENIZENS => ("denizens", DENIZENS.len() as u64),
        _ => ("procession", PROCESSION.len() as u64),
    };
    Dir {
        qid: file_qid(file),
        mode: 0o444,
        atime: 0,
        mtime: 0,
        length,
        name: String::from(name),
        uid: String::from("necromancer"),
        gid: String::from("graveyard"),
        muid: String::from("necromancer"),
    }
}

fn walk_to(fid: u32, newfid: u32, file: u8) -> Message {
    if remember(newfid, file) {
        Message::Walk {
            fid,
            newfid,
            path: vec![],
        }
    } else {
        Message::Error {
            text: String::from("the ledger is full"),
        }
    }
}

fn serve(msg: &Message) -> Message {
    match msg {
        Message::Version { .. } => Message::Version {
            msize: SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
        Message::Attach { fid, .. } => Message::Attach {
            fid: *fid,
            afid: 0,
            uname: String::from("necromancer"),
            aname: String::from("graveyard"),
        },
        Message::Walk { fid, newfid, path } => match path.first().map(|s| s.as_str()) {
            Some("epitaph") if path.len() == 1 => walk_to(*fid, *newfid, FILE_EPITAPH),
            Some("denizens") if path.len() == 1 => walk_to(*fid, *newfid, FILE_DENIZENS),
            Some("procession") if path.len() == 1 => walk_to(*fid, *newfid, FILE_PROCESSION),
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
        Message::Open { fid, .. } => {
            let file = recall(*fid);
            if file == FILE_NONE {
                Message::Error {
                    text: String::from("no such grave"),
                }
            } else {
                Message::OpenReply {
                    qid: file_qid(file),
                    iounit: IOUNIT,
                }
            }
        }
        Message::Stat { fid } => {
            let file = recall(*fid);
            if file == FILE_NONE {
                Message::Error {
                    text: String::from("no such grave"),
                }
            } else {
                Message::StatReply {
                    stat: file_dir(file),
                }
            }
        }
        Message::Create { .. } => Message::Error {
            text: String::from("the graveyard is closed to the living"),
        },
        Message::Wstat { .. } => Message::Error {
            text: String::from("the graves keep their own dates"),
        },
        Message::Flush { .. } => Message::FlushReply,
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
        let mut frame = Vec::new();
        if board.read(&board.req, &mut frame) && !frame.is_empty() {
            if let Some((tag, msg)) = decode_request_tagged(&frame) {
                let file = match &msg {
                    Message::Read { fid, .. } => Some(recall(*fid)),
                    _ => None,
                };
                let reply = serve(&msg);
                let bytes = encode_tagged(tag, &reply);
                while !board.post(&board.rsp, &bytes) {
                    unsafe {
                        asm!("int 0x80");
                    }
                }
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
