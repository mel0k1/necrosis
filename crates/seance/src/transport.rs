use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const BOARD_MAGIC: u64 = 0x4f55494a41;
pub const SLOT_COUNT: usize = 8;
pub const SLOT_BYTES: usize = 248;
pub const MAX_MSG: usize = SLOT_BYTES - 8;
pub const SPAN_MSG: usize = SLOT_COUNT * MAX_MSG;

const CONTINUES: u32 = 0x8000_0000;

#[repr(C)]
pub struct Slot {
    pub len: AtomicU32,
    pub _pad: u32,
    pub data: UnsafeCell<[u8; SLOT_BYTES - 8]>,
}

#[repr(C)]
pub struct Ring {
    pub head: AtomicU64,
    pub tail: AtomicU64,
    pub slots: [Slot; SLOT_COUNT],
}

#[repr(C)]
pub struct Board {
    pub magic: u64,
    pub req: Ring,
    pub rsp: Ring,
}

impl Board {
    pub fn init(&mut self) {
        self.magic = BOARD_MAGIC;
        self.req.head.store(0, Ordering::Relaxed);
        self.req.tail.store(0, Ordering::Relaxed);
        self.rsp.head.store(0, Ordering::Relaxed);
        self.rsp.tail.store(0, Ordering::Relaxed);
    }

    pub fn prove(&self) -> bool {
        self.magic == BOARD_MAGIC
    }

    pub fn post(&self, ring: &Ring, frame: &[u8]) -> bool {
        if frame.len() > SPAN_MSG {
            return false;
        }
        let chunks = ((frame.len() + MAX_MSG - 1) / MAX_MSG).max(1) as u64;
        let head = ring.head.load(Ordering::Relaxed);
        let tail = ring.tail.load(Ordering::Acquire);
        if head - tail + chunks > SLOT_COUNT as u64 {
            return false;
        }
        let mut at = 0usize;
        let mut i = 0u64;
        while at < frame.len() {
            let n = core::cmp::min(MAX_MSG, frame.len() - at);
            let slot = &ring.slots[((head + i) % SLOT_COUNT as u64) as usize];
            unsafe {
                let dst = slot.data.get() as *mut u8;
                core::ptr::copy_nonoverlapping(frame[at..].as_ptr(), dst, n);
            }
            let mut len = n as u32;
            if at + n < frame.len() {
                len |= CONTINUES;
            }
            slot.len.store(len, Ordering::Release);
            at += n;
            i += 1;
        }
        ring.head.store(head + chunks, Ordering::Release);
        true
    }

    pub fn read(&self, ring: &Ring, out: &mut Vec<u8>) -> bool {
        let tail = ring.tail.load(Ordering::Relaxed);
        let head = ring.head.load(Ordering::Acquire);
        if tail >= head {
            return false;
        }
        out.clear();
        let mut i = 0u64;
        loop {
            if i >= head - tail {
                return false;
            }
            let slot = &ring.slots[((tail + i) % SLOT_COUNT as u64) as usize];
            let len = slot.len.load(Ordering::Acquire);
            let n = (len & !CONTINUES) as usize;
            if n > MAX_MSG {
                return false;
            }
            unsafe {
                let src = slot.data.get() as *const u8;
                out.extend_from_slice(core::slice::from_raw_parts(src, n));
            }
            i += 1;
            if len & CONTINUES == 0 {
                break;
            }
        }
        ring.tail.store(tail + i, Ordering::Release);
        true
    }
}
