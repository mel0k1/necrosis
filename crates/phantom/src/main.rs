#![no_std]
#![no_main]

extern crate alloc;

mod ether;
mod net;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

use charnel::Holes;
use seance::transport::Board;
use seance::{
    decode_request_tagged, encode_tagged, Dir, Message, Qid, VERSION_9P,
};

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

#[global_allocator]
static HEAP: Heap = Heap;

// The driver's ground, handed over by marrow before the summon: the
// handover page, two queue pages, eight DMA slot pages — all under four
// gigabytes, where the legacy virtio page frames can reach.
const DRIVER_ADDR: usize = 0x3400_0000;
const HANDOVER_MAGIC: u32 = 0x3150_4553; // "SEP1"
const BOARD4_ADDR: usize = 0x3600_0000;
// the ether board: the wire's errands ride it between the driver and
// the gravekeeper — the fifth board belongs to the sepulcher's rounds
const BOARD8_ADDR: usize = 0x3A00_0000;
const SECTOR: usize = 512;
const SLOT_CAP: usize = 200;
const VIRTIO_BLK_T_IN: u32 = 0;
const VIRTIO_BLK_T_OUT: u32 = 1;

#[repr(C)]
struct Handover {
    magic: u32,
    queue_phys: u64,
    buf_phys: u64,
}

fn outb(port: u16, v: u8) {
    unsafe {
        asm!("out dx, al", in("al") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
}

// inw(): the legacy queue-num register is a 16-bit field, and the device
// answers zero to any wider access — a 32-bit read here once cost the
// morgue a whole burial.
fn inw(port: u16) -> u16 {
    let v: u16;
    unsafe {
        asm!("in ax, dx", out("ax") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
    v
}

fn outw(port: u16, v: u16) {
    unsafe {
        asm!("out dx, ax", in("ax") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
}

fn inl(port: u16) -> u32 {
    let v: u32;
    unsafe {
        asm!("in eax, dx", out("eax") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
    v
}

fn outl(port: u16, v: u32) {
    unsafe {
        asm!("out dx, eax", in("eax") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
}

fn pci_read(bus: u32, dev: u32, off: u32) -> u32 {
    outl(
        0xcf8,
        0x8000_0000 | (bus << 16) | (dev << 11) | (off & 0xfc),
    );
    inl(0xcfc)
}

fn pci_write(bus: u32, dev: u32, off: u32, val: u32) {
    outl(
        0xcf8,
        0x8000_0000 | (bus << 16) | (dev << 11) | (off & 0xfc),
    );
    outl(0xcfc, val)
}

// The Disk: one legacy virtio-blk device, found on the PCI bus, driven
// through its BAR0 I/O ports. One request in flight, polled to completion
// against the used ring — no interrupts anywhere.
struct Disk {
    bar: u16,
    qnum: u32,
    sectors: u32,
    last_used: u16,
}

impl Disk {
    fn probe() -> Option<Disk> {
        let mut found = None;
        for dev in 0..32u32 {
            let id = pci_read(0, dev, 0x00);
            if id & 0xffff == 0x1af4 && id >> 16 == 0x1001 {
                found = Some(dev);
                break;
            }
        }
        let dev = found?;
        // I/O space and bus mastering: the device must decode its BAR and
        // DMA on its own.
        let cmd = pci_read(0, dev, 0x04);
        pci_write(0, dev, 0x04, cmd | 0x5);
        let bar = (pci_read(0, dev, 0x10) & 0xffff_fffc) as u16;
        let hand = unsafe { &*(DRIVER_ADDR as *const Handover) };
        if hand.magic != HANDOVER_MAGIC {
            return None;
        }
        let queue = unsafe { (DRIVER_ADDR + 0x1000) as *mut u8 };
        unsafe {
            // The queue pages come zeroed, but the morgue trusts nothing it
            // did not watch being buried. The device sizes the queue at
            // 1024 entries; eight pages hold desc, avail and used.
            core::ptr::write_bytes(queue, 0, 0x8000);
        }
        outb(bar + 0x12, 0);
        outb(bar + 0x12, 1 | 2);
        outl(bar + 0x04, 0);
        outw(bar + 0x0e, 0);
        let qnum = inw(bar + 0x0c) as u32;
        outl(bar + 0x08, (hand.queue_phys >> 12) as u32);
        outb(bar + 0x12, 1 | 2 | 4);
        let sectors = inl(bar + 0x14);
        Some(Disk {
            bar,
            qnum,
            sectors,
            last_used: 0,
        })
    }

    fn queue_off(&self, off: usize) -> *mut u8 {
        unsafe { ((DRIVER_ADDR + 0x1000) as *mut u8).add(off) }
    }

    fn slot_va(&self, slot: usize, off: usize) -> *mut u8 {
        unsafe { ((DRIVER_ADDR + 0x9000 + slot * 0x1000) as *mut u8).add(off) }
    }

    fn slot_phys(&self, slot: usize, off: usize) -> u64 {
        let hand = unsafe { &*(DRIVER_ADDR as *const Handover) };
        hand.buf_phys + (slot * 0x1000 + off) as u64
    }

    // request(): push the three-descriptor chain for one whole sector,
    // ring the doorbell, poll the used ring until the chain lands.
    fn request(&mut self, kind: u32, sector: u64) -> u8 {
        unsafe {
            let slot = self.slot_va(0, 0);
            core::ptr::write_volatile(slot as *mut u32, kind);
            core::ptr::write_volatile(slot.add(4) as *mut u32, 0);
            core::ptr::write_volatile(slot.add(8) as *mut u64, sector);

            let desc = |i: usize| self.queue_off(i * 16);
            // The split descriptor: addr u64, len u32, flags u16, next u16 —
            // sixteen bytes, and every offset below is in bytes.
            let write_desc = |i: usize, addr: u64, len: u32, flags: u16, next: u16| {
                let base = desc(i);
                core::ptr::write_volatile(base as *mut u64, addr);
                core::ptr::write_volatile(base.add(8) as *mut u32, len);
                let word = (next as u32) << 16 | flags as u32;
                core::ptr::write_volatile(base.add(12) as *mut u32, word);
            };
            let data_flags = match kind {
                VIRTIO_BLK_T_OUT => 1u16, // the device reads the body, then chains
                _ => 3u16,                // the device writes the body, then chains to the status
            };
            write_desc(0, self.slot_phys(0, 0), 16, 1, 1);
            write_desc(1, self.slot_phys(0, 16), SECTOR as u32, data_flags, 2);
            write_desc(2, self.slot_phys(0, 16 + SECTOR), 1, 2, 0);

            let avail_base = 16 * self.qnum as usize;
            let avail_idx = self.queue_off(avail_base + 2) as *mut u16;
            let idx = core::ptr::read_volatile(avail_idx);
            let ring_entry = self.queue_off(avail_base + 4 + 2 * (idx as usize % self.qnum as usize)) as *mut u16;
            core::ptr::write_volatile(ring_entry, 0);
            core::ptr::write_volatile(avail_idx, idx.wrapping_add(1));
            outw(self.bar + 0x10, 0);

            let used_base = ((avail_base + 4 + 2 * self.qnum as usize) + 0xfff) & !0xfff;
            let used_idx = self.queue_off(used_base + 2) as *const u16;
    // A polled driver waits, but not forever: a device that never
    // completes is an error, and the answer must say no.
    let mut spins = 0u32;
    while core::ptr::read_volatile(used_idx) == self.last_used {
        spins += 1;
        if spins > 200_000_000 {
            return 3u8; // a device timeout, not a real block status
        }
        asm!("pause", options(nomem, nostack, preserves_flags));
    }
            self.last_used = self.last_used.wrapping_add(1);
            core::ptr::read_volatile(self.slot_va(0, 16 + SECTOR))
        }
    }

    fn read_sector(&mut self, sector: u64) -> Option<&'static [u8; SECTOR]> {
        if sector >= self.sectors as u64 {
            return None;
        }
        let status = self.request(VIRTIO_BLK_T_IN, sector);
        if status != 0 {
            return None;
        }
        Some(unsafe { &*(self.slot_va(0, 16) as *const [u8; SECTOR]) })
    }

    fn write_sector(&mut self, sector: u64, body: &[u8; SECTOR]) -> bool {
        if sector >= self.sectors as u64 {
            return false;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                body.as_ptr(),
                self.slot_va(0, 16),
                SECTOR,
            );
        }
        self.request(VIRTIO_BLK_T_OUT, sector) == 0
    }
}

fn key_ascii(make: u8) -> Option<u8> {
    let ascii = match make {
        0x02 => b'1',
        0x03 => b'2',
        0x04 => b'3',
        0x05 => b'4',
        0x06 => b'5',
        0x07 => b'6',
        0x08 => b'7',
        0x09 => b'8',
        0x0A => b'9',
        0x0B => b'0',
        0x1E => b'a',
        0x30 => b'b',
        0x2E => b'c',
        0x20 => b'd',
        0x12 => b'e',
        0x21 => b'f',
        0x22 => b'g',
        0x23 => b'h',
        0x17 => b'i',
        0x24 => b'j',
        0x25 => b'k',
        0x26 => b'l',
        0x32 => b'm',
        0x31 => b'n',
        0x18 => b'o',
        0x19 => b'p',
        0x10 => b'q',
        0x13 => b'r',
        0x1F => b's',
        0x14 => b't',
        0x16 => b'u',
        0x2F => b'v',
        0x11 => b'w',
        0x2D => b'x',
        0x15 => b'y',
        0x2C => b'z',
        0x39 => b' ',
        0x1C => b'\n',
        0x33 => b',',
        0x34 => b'.',
        0x35 => b'/',
        _ => return None,
    };
    Some(ascii)
}

// Every echo carries the phantom's own count. The count lives in the
// phantom's pages, not the kernel's: when marrow dies and rises, this
// number keeps going — the witness that the corpse never woke. Writes the
// frame at the tail of buf and returns the index it starts at.
static mut BELLS: u32 = 0;

fn ring(ascii: u8, buf: &mut [u8; 12]) -> usize {
    let bells = unsafe { core::ptr::addr_of_mut!(BELLS).as_mut().unwrap() };
    *bells += 1;
    let mut i = buf.len();
    let mut v = *bells;
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    i -= 1;
    buf[i] = b':';
    i -= 1;
    buf[i] = ascii;
    i
}

const FILE_NONE: u8 = 0;
const FILE_SEPULCHER: u8 = 1;
const FID_CAP: usize = 64;
static mut FID_KEY: [u32; FID_CAP] = [0; FID_CAP];
static mut FID_FILE: [u8; FID_CAP] = [FILE_NONE; FID_CAP];
const IOUNIT: u32 = (seance::transport::SPAN_MSG - 32) as u32;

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

// serve(): the sepulcher file. The whole disk is one file: an offset in
// bytes is an offset on the platter, read and write go through the
// virtqueue. A write that touches a sector mid-way patches it in place —
// the tomb header and the bodies share sectors with nothing.
fn serve(disk: &mut Disk, msg: &Message) -> Message {
    match msg {
        Message::Version { .. } => Message::Version {
            msize: seance::transport::SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
        Message::Attach { fid, .. } => {
            if remember(*fid, FILE_SEPULCHER) {
                Message::Attach {
                    fid: *fid,
                    afid: 0,
                    uname: String::from("phantom"),
                    aname: String::from("sepulcher"),
                }
            } else {
                Message::Error {
                    text: String::from("the ledger is full"),
                }
            }
        }
        Message::Walk { fid, newfid, path } => match path.first().map(|s| s.as_str()) {
            Some("sepulcher") if path.len() == 1 => {
                if remember(*newfid, FILE_SEPULCHER) {
                    Message::Walk {
                        fid: *fid,
                        newfid: *newfid,
                        path: vec![],
                    }
                } else {
                    Message::Error {
                        text: String::from("the ledger is full"),
                    }
                }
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
            if recall(*fid) != FILE_SEPULCHER {
                return Message::Error {
                    text: String::from("open the sepulcher before reading it"),
                };
            }
            let count = (*count as usize).min(SLOT_CAP);
            let mut body = Vec::with_capacity(count);
            let mut at = *offset as usize;
            while body.len() < count {
                let sector = (at / SECTOR) as u64;
                let from = at % SECTOR;
                let take = (count - body.len()).min(SECTOR - from);
                match disk.read_sector(sector) {
                    Some(sect) => body.extend_from_slice(&sect[from..from + take]),
                    None => {
                        return Message::Error {
                            text: String::from("the disk refused the read"),
                        }
                    }
                }
                at += take;
            }
            Message::ReadReply { data: body }
        }
        Message::Write { fid, offset, data } => {
            if recall(*fid) != FILE_SEPULCHER {
                return Message::Error {
                    text: String::from("open the sepulcher before writing it"),
                };
            }
            let mut at = *offset as usize;
            let mut done = 0usize;
            while done < data.len() {
                let sector = (at / SECTOR) as u64;
                let from = at % SECTOR;
                let take = (data.len() - done).min(SECTOR - from);
                let mut sect = [0u8; SECTOR];
                match disk.read_sector(sector) {
                    Some(old) => sect.copy_from_slice(old),
                    None => {
                        return Message::Error {
                            text: String::from("the disk refused the write"),
                        }
                    }
                }
                sect[from..from + take].copy_from_slice(&data[done..done + take]);
                if !disk.write_sector(sector, &sect) {
                    return Message::Error {
                        text: String::from("the disk refused the write"),
                    };
                }
                at += take;
                done += take;
            }
            Message::WriteReply {
                count: data.len() as u32,
            }
        }
        Message::Clunk { fid } => {
            forget(*fid);
            Message::Clunk { fid: *fid }
        }
        Message::Open { fid, .. } => {
            if recall(*fid) != FILE_SEPULCHER {
                Message::Error {
                    text: String::from("no such grave"),
                }
            } else {
                Message::OpenReply {
                    qid: Qid {
                        typ: 0,
                        vers: 0,
                        path: FILE_SEPULCHER as u64,
                    },
                    iounit: IOUNIT,
                }
            }
        }
        Message::Stat { fid } => {
            if recall(*fid) != FILE_SEPULCHER {
                Message::Error {
                    text: String::from("no such grave"),
                }
            } else {
                Message::StatReply {
                    stat: Dir {
                        qid: Qid {
                            typ: 0,
                            vers: 0,
                            path: FILE_SEPULCHER as u64,
                        },
                        mode: 0o600,
                        atime: 0,
                        mtime: 0,
                        length: disk.sectors as u64 * SECTOR as u64,
                        name: String::from("sepulcher"),
                        uid: String::from("necromancer"),
                        gid: String::from("graveyard"),
                        muid: String::from("necromancer"),
                    },
                }
            }
        }
        Message::Create { .. } => Message::Error {
            text: String::from("the platter takes no new graves"),
        },
        Message::Wstat { .. } => Message::Error {
            text: String::from("the sepulcher keeps its own dates"),
        },
        Message::Flush { .. } => Message::FlushReply,
        _ => Message::Error {
            text: String::from("the sepulcher does not speak that"),
        },
    }
}

#[no_mangle]
pub extern "C" fn _phantom_entry(board_addr: usize) -> ! {
    let board = unsafe { &*(board_addr as *const Board) };
    let file_board = unsafe { &*(BOARD4_ADDR as *const Board) };
    let ether_board = unsafe { &*(BOARD8_ADDR as *const Board) };
    // The driver wakes once, at entry: probe the bus, raise the queue,
    // report what the platter holds. The report goes out before anything
    // else, so the kernel prints it at the first dispatch, before the nap
    // even starts.
    let mut disk = Disk::probe();
    let report = match &disk {
        Some(disk) => format_report(disk.sectors),
        None => Vec::from(&b"D:0"[..]),
    };
    while !board.post(&board.rsp, &report) {
        unsafe {
            asm!("int 0x80");
        }
    }
    // The wire speaks its whole piece before the nap gets a word in: the
    // probe, the gateway, the echoes — every line a frame, printed by the
    // gate one dispatch at a time.
    net::wire_up(&board);
    let mut extended = false;
    loop {
    let mut frame = Vec::new();
    let code = if board.read(&board.req, &mut frame) && !frame.is_empty() {
        Some(frame[0])
    } else {
        None
    };
    if let Some(code) = code {
        if code == 0xE0 {
                extended = true;
            } else if extended {
                extended = false;
            } else {
                let released = code & 0x80 != 0;
                let make = code & 0x7F;
                if !released {
                    if let Some(ascii) = key_ascii(make) {
                        let mut buf = [0u8; 12];
                        let at = ring(ascii, &mut buf);
                        while !board.post(&board.rsp, &buf[at..]) {
                            unsafe {
                                asm!("int 0x80");
                            }
                        }
                    }
                    // the ether keys: w opens the door, e runs the errand
                    if make == 0x11 {
                        ether::door_open(board);
                    } else if make == 0x12 {
                        ether::errand(board);
                    }
                }
            }
        }
        let mut frame = Vec::new();
        if file_board.read(&file_board.req, &mut frame) {
            if let Some((tag, msg)) = decode_request_tagged(&frame) {
                let reply = match disk.as_mut() {
                    Some(disk) => serve(disk, &msg),
                    None => Message::Error {
                        text: String::from("no disk on the bus"),
                    },
                };
                let bytes = encode_tagged(tag, &reply);
                while !file_board.post(&file_board.rsp, &bytes) {
                    unsafe {
                        asm!("int 0x80");
                    }
                }
            }
        }
        // one breath of the ether per pass: the wire's ears, the door's
        // side of the conversation, the gravekeeper's errands
        ether::tick(ether_board, board);
        unsafe {
            asm!("int 0x80");
        }
    }
}

fn format_report(sectors: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    out.push(b'D');
    out.push(b':');
    let mut digits = [0u8; 10];
    let mut i = digits.len();
    let mut v = sectors;
    loop {
        i -= 1;
        digits[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.extend_from_slice(&digits[i..]);
    out
}

// the corpse's last breath is a frame on its own board, and then it
// keeps yielding: a panicked corpse that stops dispatching never gets
// its ring drained, and the witness dies unheard
static mut WITNESS_BOARD: usize = 0;
static mut WITNESS_SAID: bool = false;

// the frame is static bytes: if the heap itself is what killed the
// driver, a witness that allocates dies twice and stays silent
static WITNESS_FRAME: [u8; 38] = *b"W:phantom: a panic laid the driver down";

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    unsafe {
        let addr = core::ptr::addr_of!(WITNESS_BOARD).read();
        if addr != 0 && !*core::ptr::addr_of_mut!(WITNESS_SAID).as_mut().unwrap() {
            *core::ptr::addr_of_mut!(WITNESS_SAID).as_mut().unwrap() = true;
            let board = &*(addr as *const Board);
            for _ in 0..4096 {
                if board.post(&board.rsp, &WITNESS_FRAME) {
                    break;
                }
                asm!("pause", options(nomem, nostack, preserves_flags));
            }
        }
    }
    loop {
        unsafe {
            asm!("int 0x80");
        }
    }
}
