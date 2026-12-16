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

#[used]
#[link_section = ".limine_requests"]
static HHDM_REQUEST: U64Request = U64Request {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x48dcf1cb8ad2b852,
        0x63984e959a98244b,
    ],
    revision: 0,
    response: AtomicPtr::new(ptr::null_mut()),
};

#[used]
#[link_section = ".limine_requests"]
static MEMMAP_REQUEST: MemmapRequest = MemmapRequest {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x67cf3d9d378a806f,
        0xe304acdfc50c3c62,
    ],
    revision: 0,
    response: AtomicPtr::new(ptr::null_mut()),
};

#[used]
#[link_section = ".limine_requests"]
static KERNEL_ADDRESS_REQUEST: KernelAddressRequest = KernelAddressRequest {
    id: [
        0xc7b1dd30df4c8b88,
        0x0a82e883a194f07b,
        0x71ba76863cc55f63,
        0xb2644a48c516a487,
    ],
    revision: 0,
    response: AtomicPtr::new(ptr::null_mut()),
};

#[repr(C)]
struct U64Request {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<U64Response>,
}

#[repr(C)]
struct U64Response {
    revision: u64,
    value: u64,
}

#[repr(C)]
struct MemmapRequest {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<MemmapResponse>,
}

#[repr(C)]
struct KernelAddressRequest {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<KernelAddressResponse>,
}

#[repr(C)]
struct KernelAddressResponse {
    revision: u64,
    physical_base: u64,
    virtual_base: u64,
}

#[repr(C)]
pub struct MemmapResponse {
    pub revision: u64,
    pub entry_count: u64,
    pub entries: *mut *mut MemmapEntry,
}

#[repr(C)]
pub struct MemmapEntry {
    pub base: u64,
    pub length: u64,
    pub kind: u64,
}

pub const MEMMAP_USABLE: u64 = 0;

pub fn hhdm() -> Option<u64> {
    let response = HHDM_REQUEST.response.load(Ordering::Acquire);
    if response.is_null() {
        return None;
    }
    unsafe { Some((*response).value) }
}

pub fn kernel_address() -> Option<(u64, u64)> {
    let response = KERNEL_ADDRESS_REQUEST.response.load(Ordering::Acquire);
    if response.is_null() {
        return None;
    }
    unsafe {
        let r = &*response;
        Some((r.physical_base, r.virtual_base))
    }
}

pub fn memmap() -> Option<&'static MemmapResponse> {
    let response = MEMMAP_REQUEST.response.load(Ordering::Acquire);
    if response.is_null() {
        console::serial(b"boot: no memmap response\n");
        return None;
    }
    unsafe { Some(&*response) }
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

pub fn framebuffer_revision() -> u64 {
    let response = FRAMEBUFFER_REQUEST.response.load(Ordering::Acquire);
    if response.is_null() {
        return 0;
    }
    unsafe { (*response).revision }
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
