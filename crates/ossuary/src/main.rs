#![no_std]
#![no_main]

use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

use seance::transport::Board;
use seance::venti::{
    decode_venti, encode_venti, sha1, Score, VR_READ, VR_SYNC, VR_WRITE, REPLY_FLAG,
};

const BOARD_ADDR: usize = 0x3100_0000;
const ARENA_ADDR: usize = 0x3200_0000;
const ARENA_PAGES: usize = 16;
const ENTRY_CAP: usize = 8;
const ENTRY_BYTES: usize = 32;
const DATA_OFF: usize = 0x1000;

struct Heap;

const POOL_LEN: usize = 8192;
static mut POOL: [u8; POOL_LEN] = [0; POOL_LEN];
static mut POOL_AT: usize = 0;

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

#[no_mangle]
pub extern "C" fn _ossuary_entry(_arena: usize) -> ! {
    let board = unsafe { &*(BOARD_ADDR as *const Board) };
    let mut arena = unsafe { Arena::open() };
    loop {
        let frame = match board.peek(&board.req) {
            Some(frame) => frame.to_vec(),
            None => {
                unsafe {
                    asm!("int 0x80");
                }
                continue;
            }
        };
        board.take(&board.req);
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
                let reply = encode_venti(VR_WRITE | REPLY_FLAG, ask.btype, &score, &[]);
                board.post(&board.rsp, &reply);
            }
            VR_READ => {
                let body = unsafe { arena.exhume(&ask.score) };
                let reply = match body {
                    Some(body) => encode_venti(VR_READ | REPLY_FLAG, ask.btype, &ask.score, body),
                    None => encode_venti(VR_READ | REPLY_FLAG, ask.btype, &ask.score, &[]),
                };
                board.post(&board.rsp, &reply);
            }
            VR_SYNC => {
                let reply = encode_venti(VR_SYNC | REPLY_FLAG, ask.btype, &ask.score, &[]);
                board.post(&board.rsp, &reply);
            }
            _ => {}
        }
        unsafe {
            asm!("int 0x80");
        }
    }
}
