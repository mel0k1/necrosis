use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

pub const KERNEL_CODE: u16 = 0x08;
const KERNEL_DATA: u16 = 0x10;
pub const USER_CODE: u16 = 0x1b;
pub const USER_DATA: u16 = 0x23;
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
        // The selector goes in a full 8-byte slot: a 16-bit push (the `:x`
        // form) walks RSP up 2 bytes while the lretq pops 16, and the whole
        // frame drifts six bytes every rebirth. Boot survives that by luck;
        // a mid-dispatch rise does not.
        asm!(
            "push {sel}",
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

// amnesia(): the death of the organs. Every descriptor table is erased in
// place — the CPU keeps running on its cached shadows until the rise
// reloads fresh ones.
pub fn amnesia() {
    let tables = unsafe { core::ptr::addr_of_mut!(TABLES).as_mut().unwrap() };
    unsafe {
        core::ptr::write_bytes(
            tables as *mut Tables as *mut u8,
            0,
            core::mem::size_of::<Tables>(),
        );
    }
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
            fl = in(reg) 0x202u64,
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

// The whole corpse on ice: fifteen GPRs plus the interrupt frame, in the
// exact order the gate stub pushes them. Two corpses sharing one CPU can
// no longer borrow each other's registers.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SwitchFrame {
    pub gpr: [u64; 15], // rax rcx rdx rsi rdi r8 r9 r10 r11 rbx rbp r12 r13 r14 r15
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}



pub fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack));
    }
    value
}

pub fn outb(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack));
    }
}

// Silence the corpses' edge: the PIC moves off its BIOS vectors and every
// line is masked. The Lich walks by the gate — no timer fires here.
pub fn init_pic() {
    outb(0x20, 0x11);
    outb(0xA0, 0x11);
    outb(0x21, 0x20);
    outb(0xA1, 0x28);
    outb(0x21, 0x04);
    outb(0xA1, 0x02);
    outb(0x21, 0x01);
    outb(0xA1, 0x01);
    outb(0x21, 0xFF);
    outb(0xA1, 0xFF);
}

#[unsafe(naked)]
extern "C" fn seance_gate() {
    unsafe {
        core::arch::naked_asm!(
            // Pushed in reverse so gpr[0]=rax lands lowest: the struct's
            // order IS the stack order.
            "push r15",
            "push r14",
            "push r13",
            "push r12",
            "push rbp",
            "push rbx",
            "push r11",
            "push r10",
            "push r9",
            "push r8",
            "push rdi",
            "push rsi",
            "push rdx",
            "push rcx",
            "push rax",
            "lea rdi, [rsp]",
            "call dispatch",
            "test rax, rax",
            "je 3f",
            "mov rdx, [rax]",
            "mov [rsp], rdx",
            "mov rdx, [rax + 8]",
            "mov [rsp + 8], rdx",
            "mov rdx, [rax + 16]",
            "mov [rsp + 16], rdx",
            "mov rdx, [rax + 24]",
            "mov [rsp + 24], rdx",
            "mov rdx, [rax + 32]",
            "mov [rsp + 32], rdx",
            "mov rdx, [rax + 40]",
            "mov [rsp + 40], rdx",
            "mov rdx, [rax + 48]",
            "mov [rsp + 48], rdx",
            "mov rdx, [rax + 56]",
            "mov [rsp + 56], rdx",
            "mov rdx, [rax + 64]",
            "mov [rsp + 64], rdx",
            "mov rdx, [rax + 72]",
            "mov [rsp + 72], rdx",
            "mov rdx, [rax + 80]",
            "mov [rsp + 80], rdx",
            "mov rdx, [rax + 88]",
            "mov [rsp + 88], rdx",
            "mov rdx, [rax + 96]",
            "mov [rsp + 96], rdx",
            "mov rdx, [rax + 104]",
            "mov [rsp + 104], rdx",
            "mov rdx, [rax + 112]",
            "mov [rsp + 112], rdx",
            "mov rdx, [rax + 120]",
            "mov [rsp + 120], rdx",
            "mov rdx, [rax + 128]",
            "mov [rsp + 128], rdx",
            "mov rdx, [rax + 136]",
            "mov [rsp + 136], rdx",
            "mov rdx, [rax + 144]",
            "mov [rsp + 144], rdx",
            "mov rdx, [rax + 152]",
            "mov [rsp + 152], rdx",
            "3:",
            "pop rax",
            "pop rcx",
            "pop rdx",
            "pop rsi",
            "pop rdi",
            "pop r8",
            "pop r9",
            "pop r10",
            "pop r11",
            "pop rbx",
            "pop rbp",
            "pop r12",
            "pop r13",
            "pop r14",
            "pop r15",
            "iretq"
        )
    }
}
