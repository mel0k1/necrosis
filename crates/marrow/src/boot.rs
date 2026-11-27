use core::arch::asm;
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

use crate::console;

#[used]
#[link_section = ".limine_requests_start"]
static START_MARKER: [u64; 4] = [
    0xf6b8f4b39de7d1ae,
    0xfab91a6940fcb9cf,
    0x785c6ed015d3e316,
    0x181e920a7852b9d9,
];

#[used]
#[link_section = ".limine_requests"]
static BASE_REVISION: [AtomicU64; 3] = [
    AtomicU64::new(0xf9562b2d5c95a6c8),
    AtomicU64::new(0x6a7b384944536bdc),
    AtomicU64::new(6),
];

#[used]
#[link_section = ".limine_requests"]
static FRAMEBUFFER_REQUEST: FramebufferRequest = FramebufferRequest {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x9d5827dcd881dd75,
        0xa3148604f6fab11b,
    ],
    revision: 0,
    response: AtomicPtr::new(ptr::null_mut()),
};

#[used]
#[link_section = ".limine_requests_end"]
static END_MARKER: [u64; 2] = [0xadc0e0531bb10d03, 0x9572709f31764c62];

#[repr(C)]
pub struct FramebufferRequest {
    pub id: [u64; 4],
    pub revision: u64,
    pub response: AtomicPtr<FramebufferResponse>,
}

#[repr(C)]
pub struct FramebufferResponse {
    pub revision: u64,
    pub framebuffer_count: u64,
    pub framebuffers: *mut *mut Framebuffer,
}

#[repr(C)]
pub struct Framebuffer {
    pub address: *mut u8,
    pub width: u64,
    pub height: u64,
    pub pitch: u64,
    pub bpp: u16,
    pub memory_model: u8,
    pub red_mask_size: u8,
    pub red_mask_shift: u8,
    pub green_mask_size: u8,
    pub green_mask_shift: u8,
    pub blue_mask_size: u8,
    pub blue_mask_shift: u8,
    pub unused: [u8; 7],
    pub edid_size: u64,
    pub edid: *mut u8,
    pub mode_count: u64,
    pub modes: *mut u64,
    pub upright_rotation: u64,
}

pub fn prepare() {
    if BASE_REVISION[2].load(Ordering::Acquire) != 0 {
        halt();
    }
}

pub fn framebuffer() -> Option<&'static Framebuffer> {
    let response = FRAMEBUFFER_REQUEST.response.load(Ordering::Acquire);
    if response.is_null() {
        console::serial(b"boot: no framebuffer response\n");
        return None;
    }
    unsafe {
        if (*response).framebuffer_count == 0 {
            console::serial(b"boot: empty framebuffer list\n");
            return None;
        }
        let first = (*response).framebuffers.read();
        if first.is_null() {
            console::serial(b"boot: null framebuffer\n");
            return None;
        }
        Some(&*first)
    }
}

pub fn pause() {
    unsafe {
        asm!("hlt", options(nomem, nostack, preserves_flags));
    }
}

pub fn halt() -> ! {
    loop {
        pause();
    }
}
