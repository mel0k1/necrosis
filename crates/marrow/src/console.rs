use core::arch::asm;

use crate::boot::Framebuffer;
use crate::font;

const COM1: u16 = 0x3f8;
const COAL: (u8, u8, u8) = (11, 11, 16);
const BONE: (u8, u8, u8) = (216, 211, 200);
const GLYPH: u64 = 8;
const SCALE: u64 = 2;

struct Screen {
    addr: *mut u8,
    raw_w: u64,
    raw_h: u64,
    pitch: u64,
    rotation: u64,
    log_w: u64,
    log_h: u64,
    cols: usize,
    rows: usize,
    red: (u8, u8),
    green: (u8, u8),
    blue: (u8, u8),
    cursor: usize,
}

static mut SCREEN: Option<Screen> = None;
static mut MUTED: bool = false;

// mute(): the seance is over and the windows stand on the screen; words
// written now would cross the frames. The COM1 record keeps going — the
// mute is for the eyes, not for the log.
pub fn mute(on: bool) {
    unsafe {
        *core::ptr::addr_of_mut!(MUTED).as_mut().unwrap() = on;
    }
}

fn build_screen(framebuffer: &Framebuffer, response_revision: u64) -> Screen {
    let rotation = if response_revision >= 2 {
        framebuffer.upright_rotation
    } else {
        0
    };
    let (log_w, log_h) = match rotation {
        1 | 3 => (framebuffer.height, framebuffer.width),
        _ => (framebuffer.width, framebuffer.height),
    };
    let cell = GLYPH * SCALE;
    Screen {
        addr: framebuffer.address,
        raw_w: framebuffer.width,
        raw_h: framebuffer.height,
        pitch: framebuffer.pitch,
        rotation,
        log_w,
        log_h,
        cols: (log_w / cell) as usize,
        rows: (log_h / cell) as usize,
        red: (framebuffer.red_mask_size, framebuffer.red_mask_shift),
        green: (framebuffer.green_mask_size, framebuffer.green_mask_shift),
        blue: (framebuffer.blue_mask_size, framebuffer.blue_mask_shift),
        cursor: 0,
    }
}

pub fn attach(framebuffer: &Framebuffer, response_revision: u64) {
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
    if response_revision >= 2 {
        serial(b" rotation ");
        serial_num(framebuffer.upright_rotation);
    }
    serial(b"\n");
    if framebuffer.memory_model != 1 || framebuffer.bpp != 32 {
        return;
    }
    unsafe {
        SCREEN = Some(build_screen(framebuffer, response_revision));
    }
    wash(COAL);
}

// amnesia(): the screen's state dies with the kernel. The pixels stay —
// the framebuffer is the ground's, not the kernel's.
pub fn amnesia() {
    unsafe {
        SCREEN = None;
    }
}

pub fn cursor() -> usize {
    unsafe { (*core::ptr::addr_of!(SCREEN)).as_ref().map_or(0, |s| s.cursor) }
}

// clear(): the autopsy lays the corpse on a clean slab. The pixels are the
// kernel's to wash — the framebuffer keeps no secrets of its own.
pub fn clear() {
    wash(COAL);
    unsafe {
        if let Some(screen) = (*core::ptr::addr_of_mut!(SCREEN)).as_mut() {
            screen.cursor = 0;
        }
    }
}

// revive(): the risen marrow finds the same framebuffer and continues at
// the saved cursor — no wash, the dead kernel's last pixel stays.
pub fn revive(framebuffer: &Framebuffer, response_revision: u64, at: usize) {
    let mut screen = build_screen(framebuffer, response_revision);
    screen.cursor = at;
    unsafe {
        SCREEN = Some(screen);
    }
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

pub fn serial_num(mut value: u64) {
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
    unsafe {
        if *core::ptr::addr_of!(MUTED).as_ref().unwrap() {
            return;
        }
    }
    let screen = unsafe {
        match (*core::ptr::addr_of_mut!(SCREEN)).as_mut() {
            Some(screen) => screen,
            None => return,
        }
    };
    match b {
        b'\n' => screen.cursor = (screen.cursor / screen.cols + 1) * screen.cols,
        _ => {
            let px = (screen.cursor % screen.cols) as u64 * GLYPH * SCALE;
            let py = (screen.cursor / screen.cols) as u64 * GLYPH * SCALE;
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
    let mut gy: u64 = 0;
    while gy < 8 {
        let bits = rows[gy as usize];
        let mut gx: u64 = 0;
        while gx < 8 {
            if bits & (1 << gx) != 0 {
                fill(screen, px + gx * SCALE, py + gy * SCALE, BONE);
            }
            gx += 1;
        }
        gy += 1;
    }
}

fn fill(screen: &mut Screen, lx: u64, ly: u64, color: (u8, u8, u8)) {
    let mut dy = 0;
    while dy < SCALE {
        let mut dx = 0;
        while dx < SCALE {
            poke(screen, lx + dx, ly + dy, color);
            dx += 1;
        }
        dy += 1;
    }
}

fn wash(color: (u8, u8, u8)) {
    let screen = unsafe {
        match (*core::ptr::addr_of_mut!(SCREEN)).as_mut() {
            Some(screen) => screen,
            None => return,
        }
    };
    let mut ly = 0;
    while ly < screen.log_h {
        let mut lx = 0;
        while lx < screen.log_w {
            poke(screen, lx, ly, color);
            lx += 1;
        }
        ly += 1;
    }
}

fn place(screen: &Screen, lx: u64, ly: u64) -> (u64, u64) {
    match screen.rotation {
        1 => (screen.raw_w - 1 - ly, lx),
        2 => (screen.raw_w - 1 - lx, screen.raw_h - 1 - ly),
        3 => (ly, screen.raw_h - 1 - lx),
        _ => (lx, ly),
    }
}

fn poke(screen: &Screen, lx: u64, ly: u64, color: (u8, u8, u8)) {
    if lx >= screen.log_w || ly >= screen.log_h {
        return;
    }
    let (x, y) = place(screen, lx, ly);
    if x >= screen.raw_w || y >= screen.raw_h {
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
