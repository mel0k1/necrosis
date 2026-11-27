use core::arch::asm;

const COM1: u16 = 0x3f8;
const VGA: usize = 0xb8000;
const COLS: usize = 80;
const ROWS: usize = 25;

static mut CURSOR: usize = 0;

pub fn init() {
    out8(COM1 + 1, 0x00);
    out8(COM1 + 3, 0x80);
    out8(COM1, 0x02);
    out8(COM1 + 1, 0x00);
    out8(COM1 + 3, 0x03);
    out8(COM1 + 2, 0xc7);
    out8(COM1 + 4, 0x0b);
}

pub fn write(bytes: &[u8]) {
    for &b in bytes {
        serial(b);
        vga(b);
    }
}

fn serial(b: u8) {
    out8(COM1, b);
}

fn vga(b: u8) {
    unsafe {
        if b == b'\n' {
            CURSOR = (CURSOR / COLS + 1) * COLS;
        } else {
            let cell = (VGA + CURSOR * 2) as *mut u8;
            cell.write_volatile(b);
            cell.add(1).write_volatile(0x07);
            CURSOR += 1;
        }
        if CURSOR >= COLS * ROWS {
            CURSOR = 0;
        }
    }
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
