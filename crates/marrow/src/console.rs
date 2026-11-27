use core::arch::asm;

use crate::boot::Framebuffer;
use crate::font;

const COM1: u16 = 0x3f8;
const COAL: (u8, u8, u8) = (11, 11, 16);
const BONE: (u8, u8, u8) = (216, 211, 200);
const GLYPH: u64 = 8;

struct Screen {
    addr: *mut u8,
    width: u64,
    height: u64,
    pitch: u64,
    cols: usize,
    rows: usize,
    red: (u8, u8),
    green: (u8, u8),
    blue: (u8, u8),
    cursor: usize,
}

static mut SCREEN: Option<Screen> = None;

pub fn attach(framebuffer: &Framebuffer) {
    serial(b"console: ");
    serial_num(framebuffer.width);
    serial(b"x");
    serial_num(framebuffer.height);
    serial(b" pitch ");
    serial_num(framebuffer.pitch);
    serial(b" bpp ");
    serial_num(framebuffer.bpp as u64);
    serial(b" mm ");
    serial_num(framebuffer.memory_model as u64);
    serial(b"\n");
    if framebuffer.memory_model != 1 || framebuffer.bpp != 32 {
        return;
    }
    let screen = Screen {
        addr: framebuffer.address,
        width: framebuffer.width,
        height: framebuffer.height,
        pitch: framebuffer.pitch,
        cols: (framebuffer.width / GLYPH) as usize,
        rows: (framebuffer.height / GLYPH) as usize,
        red: (framebuffer.red_mask_size, framebuffer.red_mask_shift),
        green: (framebuffer.green_mask_size, framebuffer.green_mask_shift),
        blue: (framebuffer.blue_mask_size, framebuffer.blue_mask_shift),
        cursor: 0,
    };
    unsafe {
        SCREEN = Some(screen);
    }
    wash(COAL);
}

pub fn write(bytes: &[u8]) {
    for &b in bytes {
        uart(b);
        screen(b);
    }
}

pub fn serial(bytes: &[u8]) {
    for &b in bytes {
        uart(b);
    }
}

fn uart(b: u8) {
    out8(COM1, b);
}

fn serial_num(mut value: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    serial(&buf[i..]);
}

fn screen(b: u8) {
    let screen = unsafe {
        match (*core::ptr::addr_of_mut!(SCREEN)).as_mut() {
            Some(screen) => screen,
            None => return,
        }
    };
    match b {
        b'\n' => screen.cursor = (screen.cursor / screen.cols + 1) * screen.cols,
        _ => {
            let px = (screen.cursor % screen.cols) as u64 * GLYPH;
            let py = (screen.cursor / screen.cols) as u64 * GLYPH;
            draw_glyph(screen, b, px, py);
            screen.cursor += 1;
        }
    }
    if screen.cursor >= screen.cols * screen.rows {
        screen.cursor = 0;
    }
}

fn draw_glyph(screen: &mut Screen, ch: u8, px: u64, py: u64) {
    let rows = font::rows(ch);
    let mut gy = 0;
    while gy < 8 {
        let bits = rows[gy];
        let mut gx = 0;
        while gx < 8 {
            if bits & (0x80 >> gx) != 0 {
                poke(screen, px + gx as u64, py + gy as u64, BONE);
            }
            gx += 1;
        }
        gy += 1;
    }
}

fn wash(color: (u8, u8, u8)) {
    let screen = unsafe {
        match (*core::ptr::addr_of_mut!(SCREEN)).as_mut() {
            Some(screen) => screen,
            None => return,
        }
    };
    let mut y = 0;
    while y < screen.height {
        let mut x = 0;
        while x < screen.width {
            poke(screen, x, y, color);
            x += 1;
        }
        y += 1;
    }
}

fn poke(screen: &Screen, x: u64, y: u64, color: (u8, u8, u8)) {
    if x >= screen.width || y >= screen.height {
        return;
    }
    let pixel = channel(color.0, screen.red)
        | channel(color.1, screen.green)
        | channel(color.2, screen.blue);
    let offset = (y * screen.pitch + x * 4) as usize;
    unsafe {
        (screen.addr.add(offset) as *mut u32).write_volatile(pixel);
    }
}

fn channel(value: u8, mask: (u8, u8)) -> u32 {
    let max = ((1u32 << mask.0) - 1) as u32;
    (value as u32 * max / 255) << mask.1
}

fn out8(port: u16, value: u8) {
    unsafe {
        asm!(
            "out dx, al",
            in("dx") port,
            in("al") value,
            options(nomem, nostack, preserves_flags)
        );
    }
}
