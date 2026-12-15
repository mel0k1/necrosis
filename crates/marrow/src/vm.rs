use charnel::Holes;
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

static mut HHDM: u64 = 0;
static mut CR3: u64 = 0;
// The frames live in holes now, MINIX 1's mm/alloc.c shape: the first
// hole that fits is carved from its bottom, every return merges. The
// kernel window sits under the top of memory, the low window under
// sixteen megabytes, where legacy DMA can still reach.
const HOLE_CAP: usize = 32;
const LOW_HOLE_CAP: usize = 8;
static mut FRAMES: Holes<HOLE_CAP> = Holes::new();
static mut LOW_FRAMES: Holes<LOW_HOLE_CAP> = Holes::new();
const LOW_LIMIT: u64 = 0x100_0000;

extern "C" {
    static __image_end: u8;
}

fn image_end_vma() -> u64 {
    core::ptr::addr_of!(__image_end) as usize as u64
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
                    let mut floor = top - 0x100_0000;
                    if let Some((physical, vbase)) = boot::kernel_address() {
                        let end = physical + (image_end_vma() - vbase);
                        let end = (end + 0xfff) & !0xfff;
                        if end > floor && end < top {
                            floor = end;
                        }
                    }
                    let hole_top = top - 0x20000;
                    if floor < hole_top {
                        FRAMES.seed(floor, hole_top - floor);
                        crate::console::serial(b"vm: the frames walk down from ");
                        crate::console::serial_num(hole_top);
                        crate::console::serial(b", the fence stands at ");
                        crate::console::serial_num(floor);
                        crate::console::serial(b"\n");
                    }
                    LOW_FRAMES.seed(0x20_0000, LOW_LIMIT - 0x20_0000);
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

// amnesia(): the death. The address-space bookkeeping is gone — holes,
// tables, the allocator's own ground.
pub fn amnesia() {
    unsafe {
        HHDM = 0;
        CR3 = 0;
        FRAMES.restore(&[]);
        LOW_FRAMES.restore(&[]);
        swap_amnesia();
    }
}

// revive(): the rise. The statics walk back from the crypt, then CR3 is
// loaded in earnest — the new marrow must not inherit the dead one's TLB
// shadows. NXE is armed again, as at birth.
pub fn revive(hhdm: u64, cr3: u64, k: &[(u64, u64)], l: &[(u64, u64)]) {
    unsafe {
        HHDM = hhdm;
        CR3 = cr3;
        FRAMES.restore(k);
        LOW_FRAMES.restore(l);
        asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
        let efer = msr_read(0xc000_0080);
        msr_write(0xc000_0080, efer | 1 << 11);
    }
}

// seal_holes(): the phoenix's read of both hole lists, straight into the
// crypt — the risen marrow continues exactly the free ground the dead
// one left.
pub fn seal_holes(k: &mut [(u64, u64)], l: &mut [(u64, u64)]) -> (usize, usize) {
    unsafe {
        let kn = FRAMES.snapshot(k);
        let ln = LOW_FRAMES.snapshot(l);
        (kn, ln)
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

// alloc_frame(): a page of the kernel window, zeroed on the way out.
// The carve descends from the hole's ceiling: the ground just under the
// memmap's top is the only stretch every boot has proven empty, and the
// image fence below is belt over braces.
pub fn alloc_frame() -> Option<u64> {
    unsafe {
        let frame = FRAMES.take_high(0x1000, 0x1000)?;
        let base = (HHDM + frame) as *mut u8;
        core::ptr::write_bytes(base, 0, 0x1000);
        Some(frame)
    }
}

// free_frame(): the bone goes back on the list, merged with its
// neighbours. A hole list that cannot take it stops the seance — a
// silently lost frame is a leak wearing a smile.
pub fn free_frame(frame: u64) -> bool {
    if !unsafe { FRAMES.give(frame, 0x1000) } {
        crate::console::serial(b"vm: the hole list choked, a bone is lost\n");
        crate::boot::halt();
    }
    true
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
pub fn alloc_frame_low() -> Option<u64> {
    unsafe {
        let frame = LOW_FRAMES.take(0x1000, 0x1000)?;
        let base = (HHDM + frame) as *mut u8;
        core::ptr::write_bytes(base, 0, 0x1000);
        Some(frame)
    }
}

pub fn free_frame_low(frame: u64) -> bool {
    if !unsafe { LOW_FRAMES.give(frame, 0x1000) } {
        crate::console::serial(b"vm: the low holes choked, a bone is lost\n");
        crate::boot::halt();
    }
    true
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

// free_space(): the reaper's walk. Every leaf under the space's user
// half comes back, then the tables themselves, the PML4 last of all.
// The higher half is the kernel's own ground and is left standing.
pub fn free_space(space: u64) -> u64 {
    let mut freed = 0u64;
    unsafe {
        let pml4 = (space & PT_ADDR_MASK) + HHDM;
        for pdpt_i in 0..256usize {
            let pdpt_v = ((pml4 + pdpt_i as u64 * 8) as *const u64).read_volatile();
            if pdpt_v & PRESENT == 0 {
                continue;
            }
            let pdpt = (pdpt_v & PT_ADDR_MASK) + HHDM;
            for pd_i in 0..512usize {
                let pd_v = ((pdpt + pd_i as u64 * 8) as *const u64).read_volatile();
                if pd_v & PRESENT == 0 {
                    continue;
                }
                let pd = (pd_v & PT_ADDR_MASK) + HHDM;
                for pt_i in 0..512usize {
                    let pt_v = ((pd + pt_i as u64 * 8) as *const u64).read_volatile();
                    if pt_v & PRESENT == 0 {
                        continue;
                    }
                    let pt = (pt_v & PT_ADDR_MASK) + HHDM;
                    for pte_i in 0..512usize {
                        let v = ((pt + pte_i as u64 * 8) as *const u64).read_volatile();
                        if v & PRESENT != 0 && free_frame(v & PT_ADDR_MASK) {
                            freed += 1;
                        }
                    }
                    if free_frame(pt_v & PT_ADDR_MASK) {
                        freed += 1;
                    }
                }
                if free_frame(pd_v & PT_ADDR_MASK) {
                    freed += 1;
                }
            }
            if free_frame(pdpt_v & PT_ADDR_MASK) {
                freed += 1;
            }
        }
        if free_frame(space & PT_ADDR_MASK) {
            freed += 1;
        }
    }
    freed
}

// clear_leaf(): one leaf goes dark in a space the CPU is not walking —
// the reaper's courtesy, so a shared page is freed exactly once.
pub fn clear_leaf(space: u64, vaddr: u64) {
    unsafe {
        let pml4 = (space & PT_ADDR_MASK) + HHDM;
        let pdpt = match table_slot(pml4, (vaddr >> 39) & 511, false) {
            Some(t) => t,
            None => return,
        };
        let pd = match table_slot(pdpt as u64, (vaddr >> 30) & 511, false) {
            Some(t) => t,
            None => return,
        };
        let pt = match table_slot(pd as u64, (vaddr >> 21) & 511, false) {
            Some(t) => t,
            None => return,
        };
        let pte_addr = (pt as u64 + ((vaddr >> 12) & 511) * 8) as *mut u64;
        pte_addr.write_volatile(0);
    }
}

// The swapper's ledger: pages that went to the vault, the space they
// belong to, the leaf flags they wore, and the eight scores their
// chunks found in the ossuary. The ledger lives inside one kernel
// life: a death wipes it, and pages still out in the vault stay there
// until the vault itself forgets them.
pub const SWAP_N: usize = 16;
const SWAP_CHUNKS: usize = 8;
// The necromancer's swap command names its victim: one page of the
// phantom's rest, the top of its eight — touched on the corpse's very
// next breath, so the round trip is never left hanging.
pub const PHANTOM_STACK_PAGE: u64 = 0x47ff_f000;

#[derive(Clone, Copy)]
pub struct SwapEntry {
    pub used: bool,
    pub space: u64,
    pub vaddr: u64,
    pub flags: u64,
    pub scores: [[u8; 20]; SWAP_CHUNKS],
}

static mut SWAP: [SwapEntry; SWAP_N] = [SwapEntry {
    used: false,
    space: 0,
    vaddr: 0,
    flags: 0,
    scores: [[0; 20]; SWAP_CHUNKS],
}; SWAP_N];

pub fn swap_remember(
    space: u64,
    vaddr: u64,
    flags: u64,
    scores: &[[u8; 20]; SWAP_CHUNKS],
) -> Option<usize> {
    unsafe {
        let swap = core::ptr::addr_of_mut!(SWAP).as_mut().unwrap();
        for i in 0..SWAP_N {
            if !swap[i].used {
                swap[i] = SwapEntry {
                    used: true,
                    space,
                    vaddr,
                    flags,
                    scores: *scores,
                };
                return Some(i);
            }
        }
        None
    }
}

pub fn swap_lookup(space: u64, vaddr: u64) -> Option<usize> {
    unsafe {
        let swap = core::ptr::addr_of!(SWAP).as_ref().unwrap();
        for i in 0..SWAP_N {
            if swap[i].used && swap[i].space == space && swap[i].vaddr == vaddr {
                return Some(i);
            }
        }
        None
    }
}

pub fn swap_scores(idx: usize) -> Option<([[u8; 20]; SWAP_CHUNKS], u64)> {
    unsafe {
        let swap = core::ptr::addr_of!(SWAP).as_ref().unwrap();
        if idx >= SWAP_N || !swap[idx].used {
            return None;
        }
        Some((swap[idx].scores, swap[idx].flags))
    }
}

pub fn swap_take(idx: usize) {
    unsafe {
        let swap = core::ptr::addr_of_mut!(SWAP).as_mut().unwrap();
        if idx < SWAP_N {
            swap[idx].used = false;
        }
    }
}

// swap_set_score(): the burying writes each chunk's score into the
// ledger as it lands, so a corpse that misses its page mid-bury finds
// the entry already standing, patient until the wire is free.
pub fn swap_set_score(idx: usize, chunk: usize, score: &[u8; 20]) -> bool {
    unsafe {
        let swap = core::ptr::addr_of_mut!(SWAP).as_mut().unwrap();
        if idx >= SWAP_N || chunk >= SWAP_CHUNKS || !swap[idx].used {
            return false;
        }
        swap[idx].scores[chunk] = *score;
        true
    }
}

pub fn swap_amnesia() {
    unsafe {
        let swap = core::ptr::addr_of_mut!(SWAP).as_mut().unwrap();
        for i in 0..SWAP_N {
            swap[i].used = false;
        }
    }
}

// swap_clear(): the leaf goes dark first, the copy follows — a page
// unreachable from ring 3 cannot change under the burying.
pub fn swap_clear(vaddr: u64) {
    unsafe {
        let pml4 = CR3 + HHDM;
        let pdpt = match table_slot(pml4, (vaddr >> 39) & 511, false) {
            Some(t) => t,
            None => return,
        };
        let pd = match table_slot(pdpt as u64, (vaddr >> 30) & 511, false) {
            Some(t) => t,
            None => return,
        };
        let pt = match table_slot(pd as u64, (vaddr >> 21) & 511, false) {
            Some(t) => t,
            None => return,
        };
        let pte_addr = (pt as u64 + ((vaddr >> 12) & 511) * 8) as *mut u64;
        pte_addr.write_volatile(0);
        asm!("invlpg [{addr}]", addr = in(reg) vaddr, options(nostack, preserves_flags));
    }
}

// install_page(): the page is home again. The walk happens through the
// HHDM window without touching CR3 — the sleeper's tables are ground,
// not the current walk — and the flush lands only when the space is
// the one the CPU breathes right now.
pub fn install_page(space: u64, vaddr: u64, frame: u64, flags: u64) -> bool {
    unsafe {
        let pml4 = (space & PT_ADDR_MASK) + HHDM;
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
        pte_addr.write_volatile(frame & PT_ADDR_MASK | flags | PRESENT);
        if space & PT_ADDR_MASK == CR3 {
            asm!("invlpg [{addr}]", addr = in(reg) vaddr, options(nostack, preserves_flags));
        }
    }
    true
}
