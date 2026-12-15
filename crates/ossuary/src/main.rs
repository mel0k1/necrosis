#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use charnel::Holes;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

use seance::transport::Board;
use seance::venti::{
    decode_venti, encode_venti, sha1, Score, VR_BURY_DISK, VR_FAIL, VR_READ, VR_READ_DISK,
    VR_SYNC, VR_WRITE, REPLY_FLAG,
};
use seance::{decode_reply_tagged, encode_tagged, Message, VERSION_9P};

const BOARD6_ADDR: usize = 0x3800_0000;
const BOARD4_ADDR: usize = 0x3600_0000;
const BOARD5_ADDR: usize = 0x3700_0000;
const ARENA_ADDR: usize = 0x3200_0000;
const ARENA_PAGES: usize = 16;
const ENTRY_CAP: usize = 8;
const ENTRY_BYTES: usize = 32;
const DATA_OFF: usize = 0x1000;

// The tomb on the platter: sector 0 carries the book, sectors 1.. carry
// one body each. The book is small enough to travel in one seance frame.
const SECTOR: usize = 512;
const TOMB_MAGIC: &[u8; 4] = b"TOMB";
const TOMB_COUNT_CAP: usize = 8;
const CHUNK_CAP: usize = 200;

struct Heap;

const POOL_LEN: usize = 32768;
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

#[global_allocator]
static HEAP: Heap = Heap;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe {
            asm!("pause", options(nomem, nostack, preserves_flags));
        }
    }
}

struct Arena {
    entries: usize,
}

impl Arena {
    unsafe fn open() -> Arena {
        Arena { entries: 0 }
    }

    unsafe fn score_at(&self, i: usize) -> Score {
        let mut score = [0u8; 20];
        let base = (ARENA_ADDR + i * ENTRY_BYTES) as *const u8;
        score.copy_from_slice(core::slice::from_raw_parts(base, 20));
        score
    }

    unsafe fn len_at(&self, i: usize) -> usize {
        let base = (ARENA_ADDR + i * ENTRY_BYTES + 20 + 4) as *const u32;
        core::ptr::read_unaligned(base) as usize
    }

    unsafe fn write_entry(&mut self, i: usize, score: &Score, off: usize, len: usize) {
        let base = (ARENA_ADDR + i * ENTRY_BYTES) as *mut u8;
        core::ptr::copy_nonoverlapping(score.as_ptr(), base, 20);
        core::ptr::write_unaligned((ARENA_ADDR + i * ENTRY_BYTES + 20) as *mut u32, off as u32);
        core::ptr::write_unaligned(
            (ARENA_ADDR + i * ENTRY_BYTES + 20 + 4) as *mut u32,
            len as u32,
        );
    }

    unsafe fn data_used(&self) -> usize {
        let mut used = 0usize;
        for i in 0..self.entries {
            used += self.len_at(i);
        }
        used
    }

    unsafe fn data_ptr(&self, i: usize) -> *const u8 {
        let base = (ARENA_ADDR + i * ENTRY_BYTES + 20) as *const u32;
        let off = core::ptr::read_unaligned(base) as usize;
        (ARENA_ADDR + off) as *const u8
    }

    unsafe fn find(&self, score: &Score) -> Option<usize> {
        for i in 0..self.entries {
            if &self.score_at(i) == score {
                return Some(i);
            }
        }
        None
    }

    unsafe fn bury(&mut self, data: &[u8]) -> Score {
        let score = sha1(data);
        if self.find(&score).is_some() {
            return score;
        }
        if self.entries >= ENTRY_CAP {
            return score;
        }
        let used = self.data_used();
        if DATA_OFF + used + data.len() > ARENA_PAGES * 0x1000 {
            return score;
        }
        let i = self.entries;
        self.write_entry(i, &score, DATA_OFF + used, data.len());
        core::ptr::copy_nonoverlapping(
            data.as_ptr(),
            (ARENA_ADDR + DATA_OFF + used) as *mut u8,
            data.len(),
        );
        self.entries += 1;
        score
    }

    unsafe fn exhume(&self, score: &Score) -> Option<&'static [u8]> {
        let i = self.find(score)?;
        let len = self.len_at(i);
        Some(core::slice::from_raw_parts(self.data_ptr(i), len))
    }
}

// The dance: one 9P session on the file board per disk question. The state
// lives in statics, not the heap — the bump allocator never frees, and a
// morgue that leaks on every grave is no morgue at all.
static mut DANCE_OP: u8 = 0; // zero when idle, else the VRPC op that raised it
static mut DANCE_BTYPE: u8 = 0;
static mut DANCE_PHASE: u8 = 0;
static mut DANCE_POSTED: bool = false;
static mut DANCE_SCORE: Score = [0; 20];
static mut DANCE_LEN: usize = 0;
static mut DANCE_DONE: usize = 0;
static mut DANCE_SECTOR: u32 = 0;
static mut DANCE_HDR: [u8; SECTOR] = [0; SECTOR];
static mut DANCE_BODY: [u8; SECTOR] = [0; SECTOR];
static mut DANCE_COUNT: usize = 0;
static mut DANCE_FOUND: bool = false;
static mut DANCE_BODY_N: usize = 0;

// Phases of the dance. Even phases post a request, odd phases read the
// reply; the walk of a bury or an exhume branches at the book.
const P_VERSION: u8 = 0;
const P_ATTACH: u8 = 2;
const P_WALK: u8 = 4;
const P_BOOK_READ: u8 = 6;
const P_BODY_WRITE: u8 = 8;
const P_BODY_READ: u8 = 10;
const P_BOOK_WRITE: u8 = 12;
const P_CLUNK: u8 = 14;
const P_DONE: u8 = 16;

fn dance_active() -> bool {
    unsafe { *core::ptr::addr_of!(DANCE_OP).as_ref().unwrap() != 0 }
}

fn dance_fail(board5: &Board, btype: u8, score: &Score, reason: &[u8]) {
    let reply = encode_venti(VR_FAIL | REPLY_FLAG, btype, score, reason);
    while !board5.post(&board5.rsp, &reply) {}
}

fn tomb_count(hdr: &[u8; SECTOR]) -> usize {
    if &hdr[0..4] != TOMB_MAGIC {
        return 0;
    }
    u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize
}

fn tomb_score(hdr: &[u8; SECTOR], i: usize) -> Score {
    let mut score = [0u8; 20];
    score.copy_from_slice(&hdr[8 + i * 24..8 + i * 24 + 20]);
    score
}

fn tomb_sector(hdr: &[u8; SECTOR], i: usize) -> u32 {
    let at = 8 + i * 24 + 20;
    u32::from_le_bytes([hdr[at], hdr[at + 1], hdr[at + 2], hdr[at + 3]])
}

// dance_start(): a disk question came from the kernel. The cache is never
// asked: a disk answer must come from the disk, or the reset proof proves
// nothing.
unsafe fn dance_start(op: u8, btype: u8, score: &Score, body: &[u8]) {
    *core::ptr::addr_of_mut!(DANCE_OP).as_mut().unwrap() = op;
    *core::ptr::addr_of_mut!(DANCE_BTYPE).as_mut().unwrap() = btype;
    *core::ptr::addr_of_mut!(DANCE_SCORE).as_mut().unwrap() = *score;
    *core::ptr::addr_of_mut!(DANCE_LEN).as_mut().unwrap() = body.len();
    *core::ptr::addr_of_mut!(DANCE_DONE).as_mut().unwrap() = 0;
    *core::ptr::addr_of_mut!(DANCE_BODY_N).as_mut().unwrap() = 0;
    let dst = core::ptr::addr_of_mut!(DANCE_BODY).as_mut().unwrap();
    (*dst)[..body.len()].copy_from_slice(body);
    *core::ptr::addr_of_mut!(DANCE_PHASE).as_mut().unwrap() = P_VERSION;
    *core::ptr::addr_of_mut!(DANCE_POSTED).as_mut().unwrap() = false;
}

// dance_post(): the request the current phase calls for.
unsafe fn dance_post(board4: &Board) -> bool {
    let phase = *core::ptr::addr_of!(DANCE_PHASE).as_ref().unwrap();
    let ask: Message = match phase {
        P_VERSION => Message::Version {
            msize: seance::transport::SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
        P_ATTACH => Message::Attach {
            fid: 1,
            afid: 0,
            uname: String::from("ossuary"),
            aname: String::from("sepulcher"),
        },
        P_WALK => Message::Walk {
            fid: 1,
            newfid: 2,
            path: alloc::vec![String::from("sepulcher")],
        },
        P_BOOK_READ => Message::Read {
            fid: 2,
            offset: 0,
            count: CHUNK_CAP as u32,
        },
        P_BODY_WRITE => Message::Write {
            fid: 2,
            offset: (*core::ptr::addr_of!(DANCE_SECTOR).as_ref().unwrap() as u64)
                * SECTOR as u64
                + *core::ptr::addr_of!(DANCE_DONE).as_ref().unwrap() as u64,
            data: {
                let body = core::ptr::addr_of!(DANCE_BODY).as_ref().unwrap();
                let done = *core::ptr::addr_of!(DANCE_DONE).as_ref().unwrap();
                let len = *core::ptr::addr_of!(DANCE_LEN).as_ref().unwrap();
                let take = CHUNK_CAP.min(len - done);
                body[done..done + take].to_vec()
            },
        },
        P_BODY_READ => Message::Read {
            fid: 2,
            offset: (*core::ptr::addr_of!(DANCE_SECTOR).as_ref().unwrap() as u64)
                * SECTOR as u64
                + *core::ptr::addr_of!(DANCE_DONE).as_ref().unwrap() as u64,
            count: ((*core::ptr::addr_of!(DANCE_LEN).as_ref().unwrap()
                - *core::ptr::addr_of!(DANCE_DONE).as_ref().unwrap())
            .min(CHUNK_CAP)) as u32,
        },
        P_BOOK_WRITE => Message::Write {
            fid: 2,
            offset: 0,
            data: {
                let hdr = core::ptr::addr_of!(DANCE_HDR).as_ref().unwrap();
                hdr[..tomb_count(hdr) * 24 + 8].to_vec()
            },
        },
        P_CLUNK => Message::Clunk { fid: 2 },
        _ => return false,
    };
    let tag = match phase {
        P_VERSION => 1,
        P_ATTACH => 2,
        P_WALK => 3,
        P_BOOK_READ => 4,
        P_BODY_WRITE | P_BODY_READ => 5,
        P_BOOK_WRITE => 6,
        _ => 7,
    };
    board4.post(&board4.req, &encode_tagged(tag, &ask))
}

// dance_step(): one heartbeat of the dance. Posts the phase's request when
// the wire is free, eats the reply when it lands, moves the phase along.
unsafe fn dance_step(board4: &Board, board5: &Board, arena: &mut Arena) {
    let phase = *core::ptr::addr_of!(DANCE_PHASE).as_ref().unwrap();
    if phase == P_DONE {
        return;
    }
    if !*core::ptr::addr_of!(DANCE_POSTED).as_ref().unwrap() {
        if dance_post(board4) {
            *core::ptr::addr_of_mut!(DANCE_POSTED).as_mut().unwrap() = true;
        }
        return;
    }
    let mut bytes = Vec::new();
    if !board4.read(&board4.rsp, &mut bytes) {
        return;
    }
    let (tag, reply) = match decode_reply_tagged(&bytes) {
        Some(found) => found,
        None => return,
    };
    let _ = tag;
    match (phase, reply) {
        (P_VERSION, Message::Version { .. }) => next(P_ATTACH),
        (P_ATTACH, Message::Attach { .. }) => next(P_WALK),
        (P_WALK, Message::Walk { .. }) => next(P_BOOK_READ),
        (P_BOOK_READ, Message::ReadReply { data }) => {
            let hdr = core::ptr::addr_of_mut!(DANCE_HDR).as_mut().unwrap();
            (*hdr)[..data.len()].copy_from_slice(&data);
            let count = tomb_count(hdr);
            *core::ptr::addr_of_mut!(DANCE_COUNT).as_mut().unwrap() = count;
            let score = *core::ptr::addr_of!(DANCE_SCORE).as_ref().unwrap();
            let op = *core::ptr::addr_of!(DANCE_OP).as_ref().unwrap();
            if op == VR_BURY_DISK {
                let mut hit = false;
                for i in 0..count {
                    if tomb_score(hdr, i) == score {
                        hit = true;
                        break;
                    }
                }
                if hit {
                    // The disk already keeps this body: the cache answers,
                    // the tomb stands.
                    let btype = *core::ptr::addr_of!(DANCE_BTYPE).as_ref().unwrap();
                    let reply = encode_venti(VR_BURY_DISK | REPLY_FLAG, btype, &score, &[]);
                    while !board5.post(&board5.rsp, &reply) {}
                    next(P_CLUNK);
                    return;
                }
                if count >= TOMB_COUNT_CAP {
                    let btype = *core::ptr::addr_of!(DANCE_BTYPE).as_ref().unwrap();
                    dance_fail(board5, btype, &score, b"the crypt is full");
                    next(P_CLUNK);
                    return;
                }
                *core::ptr::addr_of_mut!(DANCE_SECTOR).as_mut().unwrap() = (count + 1) as u32;
                next(P_BODY_WRITE);
            } else {
                let mut found = false;
                for i in 0..count {
                    if tomb_score(hdr, i) == score {
                        *core::ptr::addr_of_mut!(DANCE_SECTOR)
                            .as_mut()
                            .unwrap() = tomb_sector(hdr, i);
                        found = true;
                        break;
                    }
                }
                *core::ptr::addr_of_mut!(DANCE_FOUND).as_mut().unwrap() = found;
                if found {
                    // The length prefix and the body fit the first chunk:
                    // bodies stay under the wire, the sector keeps the rest
                    // of its space quiet.
                    *core::ptr::addr_of_mut!(DANCE_LEN).as_mut().unwrap() = CHUNK_CAP;
                    next(P_BODY_READ);
                } else {
                    let btype = *core::ptr::addr_of!(DANCE_BTYPE).as_ref().unwrap();
                    dance_fail(board5, btype, &score, b"no such body");
                    next(P_CLUNK);
                }
            }
        }
        (P_BODY_WRITE, Message::WriteReply { .. }) => {
            let len = *core::ptr::addr_of!(DANCE_LEN).as_ref().unwrap();
            let done = *core::ptr::addr_of!(DANCE_DONE).as_ref().unwrap()
                + CHUNK_CAP.min(len - *core::ptr::addr_of!(DANCE_DONE).as_ref().unwrap());
            *core::ptr::addr_of_mut!(DANCE_DONE).as_mut().unwrap() = done;
            if done < len {
                next(P_BODY_WRITE);
            } else {
                // The body lies in its sector: append the book line.
                let hdr = core::ptr::addr_of_mut!(DANCE_HDR).as_mut().unwrap();
                let count = *core::ptr::addr_of!(DANCE_COUNT).as_ref().unwrap();
                let score = *core::ptr::addr_of!(DANCE_SCORE).as_ref().unwrap();
                let sector = *core::ptr::addr_of!(DANCE_SECTOR).as_ref().unwrap();
                hdr[0..4].copy_from_slice(TOMB_MAGIC);
                hdr[4..8].copy_from_slice(&((count + 1) as u32).to_le_bytes());
                hdr[8 + count * 24..8 + count * 24 + 20].copy_from_slice(&score);
                let at = 8 + count * 24 + 20;
                hdr[at..at + 4].copy_from_slice(&sector.to_le_bytes());
                next(P_BOOK_WRITE);
            }
        }
        (P_BODY_READ, Message::ReadReply { data }) => {
            let body = core::ptr::addr_of_mut!(DANCE_BODY).as_mut().unwrap();
            let done = *core::ptr::addr_of!(DANCE_DONE).as_ref().unwrap();
            (*body)[done..done + data.len()].copy_from_slice(&data);
            let done = done + data.len();
            *core::ptr::addr_of_mut!(DANCE_DONE).as_mut().unwrap() = done;
            let seen = *core::ptr::addr_of!(DANCE_BODY_N).as_ref().unwrap();
            if seen == 0 {
                let n = u32::from_le_bytes([(*body)[0], (*body)[1], (*body)[2], (*body)[3]])
                    as usize;
                if n + 4 > SECTOR {
                    let score = *core::ptr::addr_of!(DANCE_SCORE).as_ref().unwrap();
                    let btype = *core::ptr::addr_of!(DANCE_BTYPE).as_ref().unwrap();
                    dance_fail(board5, btype, &score, b"the grave lies about its length");
                    next(P_CLUNK);
                    return;
                }
                *core::ptr::addr_of_mut!(DANCE_BODY_N).as_mut().unwrap() = n;
                *core::ptr::addr_of_mut!(DANCE_LEN).as_mut().unwrap() = n + 4;
            }
            let len = *core::ptr::addr_of!(DANCE_LEN).as_ref().unwrap();
            if done < len {
                next(P_BODY_READ);
            } else {
                // The length prefix names the body's end: hand exactly the
                // body to the kernel, keep a copy in the cache.
                let score = *core::ptr::addr_of!(DANCE_SCORE).as_ref().unwrap();
                let btype = *core::ptr::addr_of!(DANCE_BTYPE).as_ref().unwrap();
                let body = core::ptr::addr_of!(DANCE_BODY).as_ref().unwrap();
                let n = *core::ptr::addr_of!(DANCE_BODY_N).as_ref().unwrap();
                let reply = encode_venti(
                    VR_READ_DISK | REPLY_FLAG,
                    btype,
                    &score,
                    &body[4..4 + n],
                );
                while !board5.post(&board5.rsp, &reply) {}
                arena.bury(&body[4..4 + n]);
                next(P_CLUNK);
            }
        }
        (P_BOOK_WRITE, Message::WriteReply { .. }) => {
            // The book remembers: the cache follows the disk, and the
            // kernel gets its buried score — an answer, not silence.
            let body = core::ptr::addr_of!(DANCE_BODY).as_ref().unwrap();
            let len = *core::ptr::addr_of!(DANCE_LEN).as_ref().unwrap();
            arena.bury(&body[..len]);
            let score = *core::ptr::addr_of!(DANCE_SCORE).as_ref().unwrap();
            let btype = *core::ptr::addr_of!(DANCE_BTYPE).as_ref().unwrap();
            let reply = encode_venti(VR_BURY_DISK | REPLY_FLAG, btype, &score, &[]);
            while !board5.post(&board5.rsp, &reply) {}
            next(P_CLUNK);
        }
        (P_CLUNK, Message::Clunk { .. }) => {
            *core::ptr::addr_of_mut!(DANCE_PHASE).as_mut().unwrap() = P_DONE;
            *core::ptr::addr_of_mut!(DANCE_OP).as_mut().unwrap() = 0;
        }
        (_, Message::Error { text }) => {
            dance_fail(
                board5,
                *core::ptr::addr_of!(DANCE_BTYPE).as_ref().unwrap(),
                core::ptr::addr_of!(DANCE_SCORE).as_ref().unwrap(),
                text.as_bytes(),
            );
            next(P_CLUNK);
        }
        (_, _) => {
            next(P_CLUNK);
        }
    }
}

unsafe fn next(phase: u8) {
    *core::ptr::addr_of_mut!(DANCE_PHASE).as_mut().unwrap() = phase;
    *core::ptr::addr_of_mut!(DANCE_POSTED).as_mut().unwrap() = false;
}

// disk_vrpc(): the sepulcher wire. Bury goes through the cache first — a
// cache hit is a body the disk already keeps; a miss opens a dance. Exhume
// always dances: the disk itself must speak.
unsafe fn disk_vrpc(board5: &Board, frame: &[u8]) {
    let ask = match decode_venti(frame) {
        Some(ask) => ask,
        None => return,
    };
    match ask.op {
        VR_BURY_DISK => {
            // Write-through, always: the disk answers from its own book,
            // the cache follows it — a cache that answers instead of the
            // disk is a crypt that lies.
            let score = sha1(&ask.data);
            if ask.data.len() + 4 > SECTOR {
                dance_fail(board5, ask.btype, &score, b"the body does not fit a grave");
                return;
            }
            // The grave keeps the body behind its own length: four bytes
            // of count, then the body itself — the reader never has to
            // guess where a body ends.
            let mut framed = alloc::vec![0u8; ask.data.len() + 4];
            framed[..4].copy_from_slice(&(ask.data.len() as u32).to_le_bytes());
            framed[4..].copy_from_slice(&ask.data);
            dance_start(VR_BURY_DISK, ask.btype, &score, &framed);
        }
        VR_READ_DISK => {
            dance_start(VR_READ_DISK, ask.btype, &ask.score, &[]);
        }
        _ => {
            dance_fail(board5, ask.btype, &ask.score, b"not a disk question");
        }
    }
}

#[no_mangle]
pub extern "C" fn _ossuary_entry(_arena_addr: usize) -> ! {
    let board = unsafe { &*(BOARD6_ADDR as *const Board) };
    let board4 = unsafe { &*(BOARD4_ADDR as *const Board) };
    let board5 = unsafe { &*(BOARD5_ADDR as *const Board) };
    let mut arena = unsafe { Arena::open() };
    loop {
        if dance_active() {
            unsafe {
                dance_step(board4, board5, &mut arena);
            }
        } else {
            let mut frame = Vec::new();
            if board5.read(&board5.req, &mut frame) {
                unsafe {
                    disk_vrpc(board5, &frame);
                }
            } else {
                let mut frame = Vec::new();
                if board.read(&board.req, &mut frame) {
                    let ask = match decode_venti(&frame) {
                        Some(ask) => ask,
                        None => {
                            unsafe {
                                asm!("int 0x80");
                            }
                            continue;
                        }
                    };
                    match ask.op {
                        VR_WRITE => {
                            let score = unsafe { arena.bury(&ask.data) };
                            let reply =
                                encode_venti(VR_WRITE | REPLY_FLAG, ask.btype, &score, &[]);
                            board.post(&board.rsp, &reply);
                        }
                        VR_READ => {
                            let body = unsafe { arena.exhume(&ask.score) };
                            let reply = match body {
                                Some(body) => {
                                    encode_venti(VR_READ | REPLY_FLAG, ask.btype, &ask.score, body)
                                }
                                None => {
                                    encode_venti(VR_FAIL | REPLY_FLAG, ask.btype, &ask.score, b"no such body")
                                }
                            };
                            board.post(&board.rsp, &reply);
                        }
                        VR_SYNC => {
                            let reply =
                                encode_venti(VR_SYNC | REPLY_FLAG, ask.btype, &ask.score, &[]);
                            board.post(&board.rsp, &reply);
                        }
                        _ => {}
                    }
                }
            }
        }
        unsafe {
            asm!("int 0x80");
        }
    }
}
