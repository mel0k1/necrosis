use core::arch::asm;
use crate::boot;

const PRESENT: u64 = 1;
const WRITABLE: u64 = 2;
const USER: u64 = 4;
const NOEXEC: u64 = 1 << 63;
pub const PT_ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

pub const BOARD_ADDR: u64 = 0x3000_0000;
pub const BOARD2_ADDR: u64 = 0x3100_0000;
pub const BOARD3_ADDR: u64 = 0x3300_0000;
pub const BOARD4_ADDR: u64 = 0x3600_0000;
pub const BOARD5_ADDR: u64 = 0x3700_0000;
pub const BOARD6_ADDR: u64 = 0x3800_0000;
pub const BOARD7_ADDR: u64 = 0x3900_0000;
// The driver's ground: handover page, then the virtqueue — 1024 entries,
// as the device sizes it — then the DMA slots. Every page sits under four
// gigabytes, where legacy virtio's 32-bit page frames can reach.
pub const DRIVER_ADDR: u64 = 0x3400_0000;
pub const DRIVER_PAGES: u64 = 20;
// The wire's ground, one clean megabyte above the driver's: handover page,
// two queue regions — receive and transmit — and the packet slots, every
// page still under four gigabytes for the legacy 32-bit frame numbers.
pub const NET_ADDR: u64 = 0x3420_0000;
pub const NET_PAGES: u64 = 24;
pub const OSSUARY_ADDR: u64 = 0x3200_0000;
pub const OSSUARY_PAGES: u64 = 16;
// The graft's ground: one page of handover — magic, framebuffer ground,
// geometry, channel masks — and, a megabyte above, the framebuffer itself
// mapped user-writable so the window painter in ring 3 can reach it.
pub const GRAFT_HAND_ADDR: u64 = 0x3A00_0000;
pub const GRAFT_HAND_PAGES: u64 = 1;
pub const GRAFT_FB_ADDR: u64 = 0x3B00_0000;
pub const GRAFT_FB_MAX_PAGES: u64 = 1280;
pub const STACK_TOP: u64 = 0x7000_0000;
pub const STACK2_TOP: u64 = 0x6000_0000;
pub const STACK3_TOP: u64 = 0x5000_0000;
pub const STACK4_TOP: u64 = 0x4800_0000;
pub const STACK5_TOP: u64 = 0x4400_0000;
pub const STACK_PAGES: u64 = 8;

static mut BUMP_TOP: u64 = 0;
static mut BUMP_PTR: u64 = 0;
static mut BUMP_FLOOR: u64 = 0;
static mut HHDM: u64 = 0;
static mut CR3: u64 = 0;

extern "C" {
    static __image_end: u8;
}

fn image_end_vma() -> u64 {
    unsafe { core::ptr::addr_of!(__image_end) as usize as u64 }
}

pub fn init() {
    unsafe {
        let hhdm = boot::hhdm().unwrap_or(0);
        HHDM = hhdm;
        CR3 = read_cr3() & PT_ADDR_MASK;
        if let Some(map) = boot::memmap() {
            let count = map.entry_count as usize;
            for i in (0..count).rev() {
                let entry = &*(*map.entries.add(i));
                if entry.kind != boot::MEMMAP_USABLE {
                    continue;
                }
                let end = entry.base + entry.length;
                let top = end & !0xfff;
                let bottom = ((entry.base + 0xfff) & !0xfff) + 0x1000_0000;
                if top > bottom {
                    BUMP_TOP = top;
                    BUMP_PTR = top - 0x20000;
                    BUMP_FLOOR = top - 0x100_0000;
                    if let Some((physical, vbase)) = boot::kernel_address() {
                        let end = physical + (image_end_vma() - vbase);
                        let end = (end + 0xfff) & !0xfff;
                        if end > BUMP_FLOOR && end < BUMP_TOP {
                            BUMP_FLOOR = end;
                        }
                    }
                    if BUMP_FLOOR > BUMP_PTR - 0x1_0000 {
                        BUMP_FLOOR = BUMP_TOP - 0x10_0000;
                    }
                    break;
                }
            }
        }
        let efer = msr_read(0xc000_0080);
        msr_write(0xc000_0080, efer | 1 << 11);
    }
}

fn read_cr3() -> u64 {
    let value: u64;
    unsafe {
        asm!("mov {}, cr3", out(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}

fn msr_read(msr: u32) -> u64 {
    let low: u32;
    let high: u32;
    unsafe {
        asm!("rdmsr", out("eax") low, out("edx") high, in("ecx") msr, options(nomem, nostack, preserves_flags));
    }
    (high as u64) << 32 | low as u64
}

fn msr_write(msr: u32, value: u64) {
    unsafe {
        asm!("wrmsr", in("eax") value as u32, in("edx") (value >> 32) as u32, in("ecx") msr, options(nostack, preserves_flags));
    }
}

// amnesia(): the death. The address-space bookkeeping is gone — frames,
// tables, the allocator's own pointer.
pub fn amnesia() {
    unsafe {
        HHDM = 0;
        CR3 = 0;
        BUMP_PTR = 0;
        BUMP_TOP = 0;
        BUMP_FLOOR = 0;
        LOW_PTR = 0;
    }
}

// revive(): the rise. The statics walk back from the crypt, then CR3 is
// loaded in earnest — the new marrow must not inherit the dead one's TLB
// shadows. NXE is armed again, as at birth.
pub fn revive(hhdm: u64, cr3: u64, bump_ptr: u64, bump_top: u64, bump_floor: u64, low_ptr: u64) {
    unsafe {
        HHDM = hhdm;
        CR3 = cr3;
        BUMP_PTR = bump_ptr;
        BUMP_TOP = bump_top;
        BUMP_FLOOR = bump_floor;
        LOW_PTR = low_ptr;
        asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
        let efer = msr_read(0xc000_0080);
        msr_write(0xc000_0080, efer | 1 << 11);
    }
}

pub fn cr3_value() -> u64 {
    unsafe { CR3 }
}

// new_space(): the procession's ground for a newborn. A fresh PML4 with
// the kernel's higher half shared in — the corpse and everything it needs
// to see of marrow — and the user half empty, so the newborn's ELF, board
// and stack land on its own pages instead of over a living corpse's.
// Returns the space the caller came from.
pub fn new_space() -> Option<u64> {
    let pml4 = alloc_frame()?;
    unsafe {
        let old = (CR3 + HHDM) as *const u64;
        let fresh = (pml4 + HHDM) as *mut u64;
        for i in 256..512usize {
            fresh.add(i).write_volatile(old.add(i).read_volatile());
        }
        let prev = CR3;
        CR3 = pml4;
        asm!("mov cr3, {}", in(reg) pml4, options(nostack, preserves_flags));
        Some(prev)
    }
}

// back_to(): the procession is done building, the kernel walks home.
pub fn back_to(prev: u64) {
    unsafe {
        CR3 = prev;
        asm!("mov cr3, {}", in(reg) prev, options(nostack, preserves_flags));
    }
}

// use_space(): put the dispatcher's chosen corpse under its own ground.
// The switch is skipped when the kernel already stands there.
pub fn use_space(cr3: u64) {
    unsafe {
        if CR3 != cr3 && cr3 != 0 {
            CR3 = cr3;
            asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
        }
    }
}

pub fn allocator() -> (u64, u64, u64, u64) {
    unsafe { (BUMP_PTR, BUMP_TOP, BUMP_FLOOR, LOW_PTR) }
}

pub fn alloc_frame() -> Option<u64> {
    unsafe {
        let next = BUMP_PTR.checked_sub(0x1000)?;
        let floor = if BUMP_FLOOR == 0 {
            BUMP_TOP - 0x10_0000
        } else {
            BUMP_FLOOR
        };
        if next < floor {
            return None;
        }
        BUMP_PTR = next;
        let base = (HHDM + next) as *mut u8;
        core::ptr::write_bytes(base, 0, 0x1000);
        Some(next)
    }
}

pub fn hhdm() -> u64 {
    unsafe { HHDM }
}

unsafe fn table_slot(level_base: u64, index: u64, create: bool) -> Option<*mut u64> {
    let entry_addr = (level_base + index * 8) as *mut u64;
    let entry = entry_addr.read_volatile();
    if entry & PRESENT != 0 {
        return Some(((entry & PT_ADDR_MASK) + HHDM) as *mut u64);
    }
    if !create {
        return None;
    }
    let frame = alloc_frame()?;
    entry_addr.write_volatile(frame | PRESENT | WRITABLE | USER);
    Some((frame + HHDM) as *mut u64)
}

pub fn map(vaddr: u64, paddr: u64, flags: u64) -> bool {
    unsafe {
        let pml4 = CR3 + HHDM;
        let pdpt = match table_slot(pml4, (vaddr >> 39) & 511, true) {
            Some(t) => t,
            None => return false,
        };
        let pd = match table_slot(pdpt as u64, (vaddr >> 30) & 511, true) {
            Some(t) => t,
            None => return false,
        };
        let pt = match table_slot(pd as u64, (vaddr >> 21) & 511, true) {
            Some(t) => t,
            None => return false,
        };
        let pte_addr = (pt as u64 + ((vaddr >> 12) & 511) * 8) as *mut u64;
        pte_addr.write_volatile(paddr & PT_ADDR_MASK | flags | PRESENT | USER);
        core::arch::asm!("invlpg [{addr}]", addr = in(reg) vaddr, options(nostack, preserves_flags));
    }
    true
}

struct Segment {
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
    flags: u64,
}

fn segments(image: &[u8]) -> Option<(u64, alloc::vec::Vec<Segment>)> {
    if image.len() < 64 || image[0..4] != [0x7f, b'E', b'L', b'F'] || image[4] != 2 {
        return None;
    }
    let entry = read_u64(image, 24)?;
    let phoff = read_u64(image, 32)?;
    let phentsize = read_u16(image, 54)? as u64;
    let phnum = read_u16(image, 56)? as u64;
    let mut list = alloc::vec::Vec::new();
    for i in 0..phnum {
        let base = phoff.checked_add(i.checked_mul(phentsize)?)? as usize;
        if image.len() < base + 56 {
            return None;
        }
        let kind = read_u32(image, base)?;
        if kind != 1 {
            continue;
        }
        let p_flags = read_u32(image, base + 4)?;
        let offset = read_u64(image, base + 8)?;
        let vaddr = read_u64(image, base + 16)?;
        let filesz = read_u64(image, base + 32)?;
        let memsz = read_u64(image, base + 40)?;
        if offset.checked_add(filesz)? as usize > image.len() {
            return None;
        }
        let mut flags = PRESENT | USER;
        if p_flags & 2 != 0 {
            flags |= WRITABLE;
        }
        if p_flags & 1 == 0 {
            flags |= NOEXEC;
        }
        list.push(Segment {
            offset,
            vaddr,
            filesz,
            memsz,
            flags,
        });
    }
    if list.is_empty() {
        return None;
    }
    Some((entry, list))
}

fn read_u16(image: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([
        *image.get(at)?,
        *image.get(at + 1)?,
    ]))
}

fn read_u32(image: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *image.get(at)?,
        *image.get(at + 1)?,
        *image.get(at + 2)?,
        *image.get(at + 3)?,
    ]))
}

fn read_u64(image: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes([
        *image.get(at)?,
        *image.get(at + 1)?,
        *image.get(at + 2)?,
        *image.get(at + 3)?,
        *image.get(at + 4)?,
        *image.get(at + 5)?,
        *image.get(at + 6)?,
        *image.get(at + 7)?,
    ]))
}

pub fn load_elf(image: &[u8]) -> Option<u64> {
    let (entry, list) = segments(image)?;
    for seg in &list {
        let start = seg.vaddr & !0xfff;
        let end = seg.vaddr.checked_add(seg.memsz)?.checked_add(0xfff)? & !0xfff;
        let mut page = start;
        while page < end {
            let frame = alloc_frame()?;
            let page_end = page + 0x1000;
            let src_lo = page.saturating_sub(seg.vaddr).min(seg.filesz);
            let src_hi = page_end
                .saturating_sub(seg.vaddr)
                .min(seg.filesz);
            if src_hi > src_lo {
                unsafe {
                    let dst =
                        (frame + HHDM + (seg.vaddr + src_lo - page)) as *mut u8;
                    let src = (image.as_ptr() as u64 + seg.offset + src_lo) as *const u8;
                    core::ptr::copy_nonoverlapping(src, dst, (src_hi - src_lo) as usize);
                }
            }
            if !map(page, frame, seg.flags) {
                return None;
            }
            page = page_end;
        }
    }
    Some(entry)
}

pub fn map_shared(vaddr: u64, paddr: u64, writable: bool) -> bool {
    let mut flags = PRESENT | USER | NOEXEC;
    if writable {
        flags |= WRITABLE;
    }
    map(vaddr, paddr, flags)
}

// Diagnostic: walk the tables read-only and return the leaf PTE for a VA.
pub fn dump_pte(vaddr: u64) -> u64 {
    unsafe {
        let pml4 = CR3 + HHDM;
        let pdpt = match table_slot(pml4, (vaddr >> 39) & 511, false) {
            Some(t) => t,
            None => return 0xDEAD_0000_0000_0001,
        };
        let pd = match table_slot(pdpt as u64, (vaddr >> 30) & 511, false) {
            Some(t) => t,
            None => return 0xDEAD_0000_0000_0002,
        };
        let pt = match table_slot(pd as u64, (vaddr >> 21) & 511, false) {
            Some(t) => t,
            None => return 0xDEAD_0000_0000_0003,
        };
        let pte_addr = (pt as u64 + ((vaddr >> 12) & 511) * 8) as *mut u64;
        pte_addr.read_volatile()
    }
}

// Boards live in low RAM, far from the kernel's own high pages: the
// graveyard keeps its ouija on known-quiet ground.
static mut LOW_PTR: u64 = 0x20_0000;

pub fn alloc_frame_low() -> Option<u64> {
    unsafe {
        let next = LOW_PTR;
        LOW_PTR = next + 0x1000;
        let base = (HHDM + next) as *mut u8;
        core::ptr::write_bytes(base, 0, 0x1000);
        Some(next)
    }
}

pub fn alloc_board(addr: u64) -> Option<u64> {
    let frame = alloc_frame_low()?;
    map_shared(addr, frame, true);
    Some(frame)
}

pub fn alloc_region(addr: u64, pages: u64) -> bool {
    let mut page = addr;
    for _ in 0..pages {
        let frame = match alloc_frame() {
            Some(frame) => frame,
            None => return false,
        };
        if !map_shared(page, frame, true) {
            return false;
        }
        page += 0x1000;
    }
    true
}

// alloc_region_low(): the same, on low ground — the pages the DMA of
// legacy virtio can address. Returns the first physical frame.
pub fn alloc_region_low(addr: u64, pages: u64) -> Option<u64> {
    let mut page = addr;
    let mut first = None;
    for _ in 0..pages {
        let frame = alloc_frame_low()?;
        if first.is_none() {
            first = Some(frame);
        }
        if !map_shared(page, frame, true) {
            return None;
        }
        page += 0x1000;
    }
    first
}

pub fn alloc_stack_at(top: u64) -> bool {
    match top.checked_sub(STACK_PAGES * 0x1000) {
        Some(page) => alloc_region(page, STACK_PAGES),
        None => false,
    }
}
