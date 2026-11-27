use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const BOARD_MAGIC: u64 = 0x4f55494a41;
pub const SLOT_COUNT: usize = 8;
pub const SLOT_BYTES: usize = 248;
pub const MAX_MSG: usize = SLOT_BYTES - 8;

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
        if frame.len() > MAX_MSG {
            return false;
        }
        let head = ring.head.load(Ordering::Relaxed);
        let tail = ring.tail.load(Ordering::Acquire);
        if head - tail >= SLOT_COUNT as u64 {
            return false;
        }
        let slot = &ring.slots[(head % SLOT_COUNT as u64) as usize];
        unsafe {
            let dst = slot.data.get() as *mut u8;
            core::ptr::copy_nonoverlapping(frame.as_ptr(), dst, frame.len());
        }
        slot.len.store(frame.len() as u32, Ordering::Release);
        ring.head.store(head + 1, Ordering::Release);
        true
    }

    pub fn peek(&self, ring: &Ring) -> Option<&[u8]> {
        let tail = ring.tail.load(Ordering::Relaxed);
        let head = ring.head.load(Ordering::Acquire);
        if tail >= head {
            return None;
        }
        let slot = &ring.slots[(tail % SLOT_COUNT as u64) as usize];
        let len = slot.len.load(Ordering::Acquire) as usize;
        if len > MAX_MSG {
            return None;
        }
        let data = unsafe { &*slot.data.get() };
        Some(&data[..len])
    }

    pub fn take(&self, ring: &Ring) {
        let tail = ring.tail.load(Ordering::Relaxed);
        ring.tail.store(tail + 1, Ordering::Release);
    }
}
