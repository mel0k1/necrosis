#![no_std]
#![no_main]

use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

use seance::transport::Board;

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

const STATUS: u16 = 0x64;
const DATA: u16 = 0x60;

fn status() -> u8 {
    let value: u8;
    unsafe {
        asm!(
            "in al, dx",
            out("al") value,
            in("dx") STATUS,
            options(nomem, nostack, preserves_flags)
        );
    }
    value
}

fn data() -> u8 {
    let value: u8;
    unsafe {
        asm!(
            "in al, dx",
            out("al") value,
            in("dx") DATA,
            options(nomem, nostack, preserves_flags)
        );
    }
    value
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

#[no_mangle]
pub extern "C" fn _phantom_entry(board_addr: usize) -> ! {
    let board = unsafe { &*(board_addr as *const Board) };
    let mut extended = false;
    loop {
        if status() & 1 == 0 {
            // No key in the buffer: hand the CPU through the gate so the
            // other corpse can walk. A phantom never spins unseen.
            unsafe {
                asm!("int 0x80");
            }
            continue;
        }
        let code = data();
        if code == 0xE0 {
            extended = true;
            continue;
        }
        let released = code & 0x80 != 0;
        let make = code & 0x7F;
        if extended {
            extended = false;
            continue;
        }
        if released {
            continue;
        }
        if let Some(ascii) = key_ascii(make) {
            let mut buf = [0u8; 12];
            let at = ring(ascii, &mut buf);
            while !board.post(&board.rsp, &buf[at..]) {
                unsafe {
                    asm!("int 0x80");
                }
            }
            unsafe {
                asm!("int 0x80");
            }
        }
    }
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

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe {
            asm!("pause", options(nomem, nostack, preserves_flags));
        }
    }
}
