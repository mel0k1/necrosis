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
use seance::venti::{
    decode_venti, encode_venti, EV_ARP, EV_NOTE, EV_PUT9P, EV_SERVE9P, EV_UDP_ECHO, REPLY_FLAG,
    Score, VR_FAIL,
};
use seance::{decode_request_tagged, encode_tagged, Dir, Message, Qid, VERSION_9P};

const EPITAPH: &str = "necrosis requiem 1.3\nthe corpse breathes on its own\nmarrow speaks with the dead in 9P2000\nsexton keeps the graveyard\n";
const DENIZENS: &str = "marrow the kernel\nseance the messenger\nsexton the gravekeeper\n";
const PROCESSION: &str = "the procession is formed\n";

const FILE_NONE: u8 = 0;
const FILE_EPITAPH: u8 = 1;
const FILE_DENIZENS: u8 = 2;
const FILE_PROCESSION: u8 = 3;
// the /net tree (1.8): the wire shown as files, as Plan 9 shows a network
const FILE_NET_DIR: u8 = 4;
const FILE_NET_ARP: u8 = 5;
const FILE_UDP_DIR: u8 = 6;
const FILE_NET_UDP_ECHO: u8 = 7;

// the wire's errands ride the eighth board: the fifth belongs to the
// sepulcher's rounds, and a stolen page robs two graves at once
const ETHER_ADDR: u64 = 0x3A00_0000;

// the wire's discipline, one writer per ring: the gravekeeper writes
// every ask on req, the driver writes every answer on rsp. WAIT says
// what was asked and is still owed: 1 — a stranger's frame was pulled
// for, 2 — a dance answer (the arp dump or the echo bell) is on its way.
static mut WAIT: u8 = 0;
// the dance in flight: (net kind, 9p tag, write count, for a stranger)
static mut DANCE: Option<(u8, u16, u32, bool)> = None;
static mut STRANGER_SERVED: usize = 0;
// the keeper's pulse: an idle count, one beat every quarter million
static mut HEART: u32 = 0;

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
    let (name, length, mode, typ) = match file {
        FILE_EPITAPH => ("epitaph", EPITAPH.len() as u64, 0o444, 0),
        FILE_DENIZENS => ("denizens", DENIZENS.len() as u64, 0o444, 0),
        FILE_PROCESSION => ("procession", PROCESSION.len() as u64, 0o444, 0),
        FILE_NET_DIR => ("net", 0, 0o555, 0x80),
        FILE_NET_ARP => ("arp", 0, 0o444, 0),
        FILE_UDP_DIR => ("udp", 0, 0o555, 0x80),
        _ => ("echo", 0, 0o200, 0),
    };
    Dir {
        qid: Qid {
            typ,
            vers: 0,
            path: file as u64,
        },
        mode,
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
            Some("net") if path.len() == 1 => walk_to(*fid, *newfid, FILE_NET_DIR),
            Some("net") if path.len() == 2 && path[1].as_str() == "arp" => {
                walk_to(*fid, *newfid, FILE_NET_ARP)
            }
            Some("net") if path.len() == 2 && path[1].as_str() == "udp" => {
                walk_to(*fid, *newfid, FILE_UDP_DIR)
            }
            Some("net")
                if path.len() == 3
                    && path[1].as_str() == "udp"
                    && path[2].as_str() == "echo" =>
            {
                walk_to(*fid, *newfid, FILE_NET_UDP_ECHO)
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
            if file == FILE_NET_ARP {
                // the arp table lives on the wire: the caller's loop
                // dances for it, this arm only guards the walk
                return Message::ReadReply { data: Vec::new() };
            }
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

// dance_start(): a /net read or write leaves the graveyard and walks the
// wire. The ask goes on req, the tag waits in DANCE, and the answer
// comes back one breath later through dance_step. The letter's address
// rides the score slot: ip in the first four bytes, the port big-endian
// in the next two.
fn dance_start(msg: &Message, tag: u16, ether: &Board, stranger: bool) -> bool {
    let zero: Score = [0u8; 20];
    match msg {
        Message::Read { fid, .. } if recall(*fid) == FILE_NET_ARP => {
            let ask = encode_venti(EV_ARP, 0, &zero, &[]);
            while !ether.post(&ether.req, &ask) {
                unsafe {
                    asm!("int 0x80");
                }
            }
            unsafe {
                *core::ptr::addr_of_mut!(DANCE).as_mut().unwrap() = Some((1, tag, 0, stranger));
                *core::ptr::addr_of_mut!(WAIT).as_mut().unwrap() = 2;
            }
            true
        }
        Message::Write {
            fid,
            offset: _,
            data,
        } if recall(*fid) == FILE_NET_UDP_ECHO => {
            // the wire's letter: "ip port payload"
            let first = match data.iter().position(|b| *b == b' ') {
                Some(at) => at,
                None => return false,
            };
            let rest = &data[first + 1..];
            let second = match rest.iter().position(|b| *b == b' ') {
                Some(at) => at,
                None => return false,
            };
            if first != 7 || data[3] != b'.' || data[7] != b'.' || data[9] != b'.' {
                return false;
            }
            let mut octets = [0u8; 4];
            for (i, piece) in data[..first].split(|b| *b == b'.').enumerate() {
                if i >= 4 {
                    return false;
                }
                octets[i] = num_of(piece) as u8;
            }
            let port = num_of(&rest[..second]);
            let mut score: Score = [0u8; 20];
            score[..4].copy_from_slice(&octets);
            score[4] = (port >> 8) as u8;
            score[5] = port as u8;
            let ask = encode_venti(EV_UDP_ECHO, 0, &score, &rest[second + 1..]);
            while !ether.post(&ether.req, &ask) {
                unsafe {
                    asm!("int 0x80");
                }
            }
            unsafe {
                *core::ptr::addr_of_mut!(DANCE).as_mut().unwrap() =
                    Some((2, tag, data.len() as u32, stranger));
                *core::ptr::addr_of_mut!(WAIT).as_mut().unwrap() = 2;
            }
            true
        }
        _ => false,
    }
}

fn num_text(mut v: u32, out: &mut Vec<u8>) {
    if v == 0 {
        out.push(b'0');
        return;
    }
    let mut digits = [0u8; 10];
    let mut i = digits.len();
    while v > 0 {
        i -= 1;
        digits[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    out.extend_from_slice(&digits[i..]);
}

fn num_of(digits: &[u8]) -> u16 {
    let mut v = 0u16;
    for d in digits {
        if *d >= b'0' && *d <= b'9' {
            v = v * 10 + (*d - b'0') as u16;
        }
    }
    v
}

// dance_step(): the wire spoke back; finish the 9P reply it was carrying
// and hand it where it belongs — down the wire for a stranger, onto the
// local board for a session of the house
fn dance_step(board: &Board, ether: &Board) {
    let pending = unsafe { *core::ptr::addr_of!(DANCE).as_ref().unwrap() };
    let (kind, tag, count, stranger) = match pending {
        Some(p) => p,
        None => {
            unsafe {
                *core::ptr::addr_of_mut!(WAIT).as_mut().unwrap() = 0;
            }
            return;
        }
    };
    let mut reply = Vec::new();
    if !ether.read(&ether.rsp, &mut reply) || reply.is_empty() {
        return;
    }
    if decode_venti(&reply).is_none() {
        // a knock, not an answer: it is ours no longer, the dance waits
        return;
    }
    unsafe {
        *core::ptr::addr_of_mut!(WAIT).as_mut().unwrap() = 0;
        *core::ptr::addr_of_mut!(DANCE).as_mut().unwrap() = None;
    }
    let answer = match decode_venti(&reply) {
        Some(frame) if frame.op == EV_ARP | REPLY_FLAG && kind == 1 => {
            Message::ReadReply { data: frame.data }
        }
        Some(frame) if frame.op == EV_UDP_ECHO | REPLY_FLAG && kind == 2 => {
            Message::WriteReply { count }
        }
        Some(_) => Message::Error {
            text: String::from("the wire refused the errand"),
        },
        None => Message::Error {
            text: String::from("the wire mumbled"),
        },
    };
    let bytes = encode_tagged(tag, &answer);
    if stranger {
        // the stranger's answer rides the wire, not the local board
        let zero: Score = [0u8; 20];
        let put = encode_venti(EV_PUT9P, 0, &zero, &bytes);
        while !ether.post(&ether.req, &put) {
            unsafe {
                asm!("int 0x80");
            }
        }
    } else {
        while !board.post(&board.rsp, &bytes) {
            unsafe {
                asm!("int 0x80");
            }
        }
        unsafe {
            *core::ptr::addr_of_mut!(REPLIES).as_mut().unwrap() += 1;
        }
    }
}

// ether_step(): the gravekeeper's side of the wire, tended every pass.
// Idle, it listens for a knock — the driver's way of saying a stranger's
// 9P frame is waiting — pulls the frame, serves it like any local one,
// and hands the answer back for the wire. A dance in flight comes first.
fn ether_step(board: &Board, ether: &Board) {
    unsafe {
        match *core::ptr::addr_of!(WAIT) {
            2 => dance_step(board, ether),
            1 => {
                // the pull is out; the answer carries a stranger's frame
                let mut reply = Vec::new();
                if !ether.read(&ether.rsp, &mut reply) || reply.is_empty() {
                    return;
                }
                let frame = match decode_venti(&reply) {
                    Some(f) if f.op == EV_SERVE9P | REPLY_FLAG => f,
                    _ => return, // a knock or a mumble: keep waiting
                };
                *core::ptr::addr_of_mut!(WAIT).as_mut().unwrap() = 0;
                if frame.data.is_empty() {
                    return; // nobody at the door after all
                }
                let (tag, msg) = match decode_request_tagged(&frame.data) {
                    Some(pair) => pair,
                    None => return,
                };
                let kind = match &msg {
                    Message::Read { fid, .. } if recall(*fid) == FILE_NET_ARP => Some(1u8),
                    Message::Write { fid, .. } if recall(*fid) == FILE_NET_UDP_ECHO => Some(2u8),
                    _ => None,
                };
                if kind.is_some() && dance_start(&msg, tag, ether, true) {
                    return; // the answer walks the wire first
                }
                let answer = serve(&msg);
                let zero: Score = [0u8; 20];
                let put = encode_venti(EV_PUT9P, 0, &zero, &encode_tagged(tag, &answer));
                while !ether.post(&ether.req, &put) {
                    asm!("int 0x80");
                }
                *core::ptr::addr_of_mut!(STRANGER_SERVED).as_mut().unwrap() += 1;
            }
            _ => {
                // idle: a knock says someone is at the door — four zero
                // bytes, never a verb, only a call to pull
                let mut notice = Vec::new();
                if ether.read(&ether.rsp, &mut notice) && !notice.is_empty() {
                    if decode_venti(&notice).is_none() {
                        let zero: Score = [0u8; 20];
                        let heard = encode_venti(
                            EV_NOTE,
                            0,
                            &zero,
                            &Vec::from(&b"ether: the keeper heard the knock"[..]),
                        );
                        while !ether.post(&ether.req, &heard) {
                            asm!("int 0x80");
                        }
                        let ask = encode_venti(EV_SERVE9P, 0, &zero, &[]);
                        while !ether.post(&ether.req, &ask) {
                            asm!("int 0x80");
                        }
                        *core::ptr::addr_of_mut!(WAIT).as_mut().unwrap() = 1;
                    }
                }
            }
        }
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
    let ether = unsafe { &*(ETHER_ADDR as *const Board) };
    let is_helper = board_addr as u64 != BOARD_ADDR;
    loop {
        // the pulse at the loop's mouth: every pass of the house counts,
        // the first beat early, so the wire can tell whether the keeper
        // walks at all
        unsafe {
            let heart = core::ptr::addr_of_mut!(HEART).as_mut().unwrap();
            *heart = heart.wrapping_add(1);
            let beat_at = if *heart == 4096 { 4096 } else if *heart % (1 << 18) == 0 { *heart } else { 0 };
            if beat_at != 0 && !is_helper {
                let zero: Score = [0u8; 20];
                let mut text = Vec::from(&b"ether: the keeper's heart beats, pass "[..]);
                num_text(*heart, &mut text);
                let pulse = encode_venti(EV_NOTE, 0, &zero, &text);
                while !ether.post(&ether.req, &pulse) {
                    asm!("int 0x80");
                }
            }
        }
        // the wire never sleeps — but only for the keeper of the house:
        // a helper's ground carries its own board alone, no ether page,
        // and the wire's rings would fault under its feet
        if !is_helper {
            ether_step(board, ether);
        }
        let mut frame = Vec::new();
        if board.read(&board.req, &mut frame) && !frame.is_empty() {
            if let Some((tag, msg)) = decode_request_tagged(&frame) {
                // the /net files do not answer from the shelf: their tags
                // go walking on the wire first
                let net_kind = match &msg {
                    Message::Read { fid, .. } if recall(*fid) == FILE_NET_ARP => Some(1u8),
                    Message::Write { fid, .. } if recall(*fid) == FILE_NET_UDP_ECHO => Some(2u8),
                    _ => None,
                };
                if net_kind.is_some() && dance_start(&msg, tag, ether, false) {
                    unsafe {
                        asm!("int 0x80");
                    }
                    continue;
                }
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
