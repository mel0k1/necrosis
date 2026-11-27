use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

const KERNEL_CODE: u16 = 0x08;
const KERNEL_DATA: u16 = 0x10;
const USER_CODE: u16 = 0x1b;
const USER_DATA: u16 = 0x23;
const TSS_SEL: u16 = 0x28;

#[repr(C, packed)]
struct Tss {
    reserved0: u32,
    rsp0: u64,
    rsp1: u64,
    rsp2: u64,
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iopb: u16,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct IdtEntry {
    off_lo: u16,
    sel: u16,
    ist: u8,
    flags: u8,
    off_mid: u16,
    off_hi: u32,
    reserved: u32,
}

#[repr(C, align(8))]
struct Tables {
    gdt: [u64; 7],
    tss: Tss,
    idt: [IdtEntry; 256],
}

static mut TABLES: Tables = Tables {
    gdt: [0; 7],
    tss: Tss {
        reserved0: 0,
        rsp0: 0,
        rsp1: 0,
        rsp2: 0,
        reserved1: 0,
        ist: [0; 7],
        reserved2: 0,
        reserved3: 0,
        iopb: 104,
    },
    idt: [IdtEntry {
        off_lo: 0,
        sel: 0,
        ist: 0,
        flags: 0,
        off_mid: 0,
        off_hi: 0,
        reserved: 0,
    }; 256],
};

pub fn init() {
    let tables = unsafe { core::ptr::addr_of_mut!(TABLES).as_mut().unwrap() };
    tables.gdt[1] = 0x00af9a000000ffff;
    tables.gdt[2] = 0x00cf92000000ffff;
    tables.gdt[3] = 0x00affa000000ffff;
    tables.gdt[4] = 0x00cff2000000ffff;
    let tss_addr = core::ptr::from_ref(&tables.tss) as u64;
    tables.gdt[5] = tss_descriptor_low(tss_addr);
    tables.gdt[6] = tss_addr >> 32;
    let fault = (fault_bare as usize) as u64;
    let seance = (seance_gate as usize) as u64;
    for vector in 0..=31usize {
        tables.idt[vector] = gate(fault, KERNEL_CODE, 0x8e);
    }
    tables.idt[0x80] = gate(seance, KERNEL_CODE, 0xee);
    unsafe {
        load_gdt_idt(tables);
        asm!(
            "push {sel:x}",
            "lea {tmp}, [rip + 2f]",
            "push {tmp}",
            ".byte 0x48, 0xcb",
            "2:",
            sel = in(reg) KERNEL_CODE as u64,
            tmp = out(reg) _,
        );
        asm!(
            "mov ds, {sel:x}",
            "mov es, {sel:x}",
            "mov ss, {sel:x}",
            "mov fs, {sel:x}",
            "mov gs, {sel:x}",
            "ltr {tss:x}",
            sel = in(reg) KERNEL_DATA,
            tss = in(reg) TSS_SEL,
            options(nostack, preserves_flags)
        );
    }
}

fn tss_descriptor_low(base: u64) -> u64 {
    let limit = 103u64;
    limit | (base & 0xffff) << 16 | ((base >> 16) & 0xff) << 32 | 0x89 << 40
        | ((base >> 24) & 0xff) << 56
}

fn gate(handler: u64, selector: u16, flags: u8) -> IdtEntry {
    IdtEntry {
        off_lo: handler as u16,
        sel: selector,
        ist: 0,
        flags,
        off_mid: (handler >> 16) as u16,
        off_hi: (handler >> 32) as u32,
        reserved: 0,
    }
}

unsafe fn load_gdt_idt(tables: &Tables) {
    let gdt_base = core::ptr::from_ref(&tables.gdt) as u64;
    let gdt_limit = (7 * 8 - 1) as u16;
    let idt_base = core::ptr::from_ref(&tables.idt) as u64;
    let idt_limit = (256 * 16 - 1) as u16;
    let gdtr = Gdtr {
        limit: gdt_limit,
        base: gdt_base,
    };
    let idtr = Idtr {
        limit: idt_limit,
        base: idt_base,
    };
    asm!(
        "lgdt [{}]",
        "lidt [{}]",
        in(reg) &gdtr,
        in(reg) &idtr,
        options(nostack, preserves_flags)
    );
}

#[repr(C, packed(2))]
struct Gdtr {
    limit: u16,
    base: u64,
}

#[repr(C, packed(2))]
struct Idtr {
    limit: u16,
    base: u64,
}

pub fn set_kernel_stack(top: u64) {
    let tables = unsafe { core::ptr::addr_of_mut!(TABLES).as_mut().unwrap() };
    tables.tss.rsp0 = top;
}

pub fn enter_user(entry: u64, stack_top: u64, arg: u64) -> ! {
    unsafe {
        asm!(
            "push {ss}",
            "push {sp}",
            "push {fl}",
            "push {cs}",
            "push {ip}",
            "mov rdi, {arg}",
            "iretq",
            ss = in(reg) USER_DATA as u64,
            sp = in(reg) stack_top,
            fl = in(reg) 0x2u64,
            cs = in(reg) USER_CODE as u64,
            ip = in(reg) entry,
            arg = in(reg) arg,
            options(noreturn)
        );
    }
}

#[unsafe(naked)]
extern "C" fn fault_bare() -> ! {
    unsafe {
        core::arch::naked_asm!(
            "call fault_halt",
            "ud2"
        )
    }
}

#[unsafe(no_mangle)]
extern "C" fn fault_halt() -> ! {
    crate::console::serial(b"cpu: a fault stops the seance\n");
    crate::boot::halt();
}

#[repr(C)]
pub struct SwitchFrame {
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

static mut SWITCH_FRAME: SwitchFrame = SwitchFrame {
    rip: 0,
    cs: 0,
    rflags: 0,
    rsp: 0,
    ss: 0,
};

#[unsafe(no_mangle)]
pub static SWITCH_ARG: AtomicU64 = AtomicU64::new(0);

pub fn request_switch(entry: u64, stack_top: u64, rflags: u64, arg: u64) -> u64 {
    unsafe {
        let frame = core::ptr::addr_of_mut!(SWITCH_FRAME).as_mut().unwrap();
        frame.rip = entry;
        frame.cs = USER_CODE as u64;
        frame.rflags = rflags;
        frame.rsp = stack_top;
        frame.ss = USER_DATA as u64;
    }
    SWITCH_ARG.store(arg, Ordering::Relaxed);
    core::ptr::addr_of!(SWITCH_FRAME) as u64
}

#[unsafe(naked)]
extern "C" fn seance_gate() {
    unsafe {
        core::arch::naked_asm!(
            "push rax",
            "push rcx",
            "push rdx",
            "push rsi",
            "push rdi",
            "push r8",
            "push r9",
            "push r10",
            "push r11",
            "call session_step",
            "test rax, rax",
            "je 3f",
            "mov rdx, [rax]",
            "mov [rsp + 72], rdx",
            "mov rdx, [rax + 8]",
            "mov [rsp + 80], rdx",
            "mov rdx, [rax + 16]",
            "mov [rsp + 88], rdx",
            "mov rdx, [rax + 24]",
            "mov [rsp + 96], rdx",
            "mov rdx, [rax + 32]",
            "mov [rsp + 104], rdx",
            "3:",
            "pop r11",
            "pop r10",
            "pop r9",
            "pop r8",
            "pop rdi",
            "pop rsi",
            "pop rdx",
            "pop rcx",
            "pop rax",
            "cmp qword ptr [rip + SWITCH_ARG], 0",
            "je 4f",
            "mov rdi, [rip + SWITCH_ARG]",
            "mov qword ptr [rip + SWITCH_ARG], 0",
            "4:",
            "iretq"
        )
    }
}
