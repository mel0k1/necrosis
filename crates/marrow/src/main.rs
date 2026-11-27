#![no_std]
#![no_main]

use core::panic::PanicInfo;

mod boot;
mod console;
mod font;
mod sched;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    boot::prepare();
    if let Some(framebuffer) = boot::framebuffer() {
        console::attach(framebuffer);
    }
    console::write(b"necrosis 0.2.0\n");
    console::write(b"requiem: the corpse breathes on its own\n");
    let mut scheduler = sched::Scheduler::new();
    scheduler.spawn(1);
    scheduler.spawn(2);
    scheduler.spawn(3);
    let mut ticks: u64 = 0;
    loop {
        scheduler.tick();
        ticks += 1;
        if ticks % 1_000_000 == 0 {
            console::serial(b"pulse\n");
        }
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    console::write(b"marrow panic: ");
    if let Some(loc) = info.location() {
        console::write(loc.file().as_bytes());
    }
    console::write(b"\n");
    boot::halt();
}
