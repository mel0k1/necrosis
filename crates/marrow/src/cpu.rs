use core::arch::asm;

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
    let seance = (seance_gate as *const () as usize) as u64;
    for (vector, fault) in FAULT_FN.iter().enumerate() {
        tables.idt[vector] = gate(*fault as *const () as usize as u64, KERNEL_CODE, 0x8e);
    }
    // Vector 14 is the fault gate's own door: a corpse missed its page,
    // the swapper's ledger decides whether the vault owes it back.
    tables.idt[14] = gate(page_fault_bare as *const () as usize as u64, KERNEL_CODE, 0x8e);
    tables.idt[0x20] = gate(clock_bare as *const () as usize as u64, KERNEL_CODE, 0x8e);
    tables.idt[0x21] = gate(kbd_bare as *const () as usize as u64, KERNEL_CODE, 0x8e);
    tables.idt[0xff] = gate(quiet_bare as *const () as usize as u64, KERNEL_CODE, 0x8e);
    tables.idt[0x80] = gate(seance, KERNEL_CODE, 0xee);
    for (vector, handler) in PROCESSION_GATES {
        tables.idt[vector] = gate(handler as *const () as usize as u64, KERNEL_CODE, 0xee);
    }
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

macro_rules! fault_gate {
    ($name:ident, $vec:literal, has_err) => {
        #[unsafe(naked)]
        extern "C" fn $name() -> ! {
            core::arch::naked_asm!(
                concat!("mov edi, ", stringify!($vec)),
                "mov esi, [rsp]",
                "mov rdx, [rsp + 8]",
                "call fault_report",
                "ud2"
            );
        }
    };
    ($name:ident, $vec:literal, no_err) => {
        #[unsafe(naked)]
        extern "C" fn $name() -> ! {
            core::arch::naked_asm!(
                concat!("mov edi, ", stringify!($vec)),
                "xor esi, esi",
                "mov rdx, [rsp]",
                "call fault_report",
                "ud2"
            );
        }
    };
}

fault_gate!(f0, 0, no_err);
fault_gate!(f1, 1, no_err);
fault_gate!(f2, 2, no_err);
fault_gate!(f3, 3, no_err);
fault_gate!(f4, 4, no_err);
fault_gate!(f5, 5, no_err);
fault_gate!(f6, 6, no_err);
fault_gate!(f7, 7, no_err);
fault_gate!(f8, 8, has_err);
fault_gate!(f9, 9, no_err);
fault_gate!(f10, 10, has_err);
fault_gate!(f11, 11, has_err);
fault_gate!(f12, 12, has_err);
fault_gate!(f13, 13, has_err);
fault_gate!(f14, 14, has_err);
fault_gate!(f15, 15, no_err);
fault_gate!(f16, 16, no_err);
fault_gate!(f17, 17, has_err);
fault_gate!(f18, 18, no_err);
fault_gate!(f19, 19, no_err);
fault_gate!(f20, 20, no_err);
fault_gate!(f21, 21, has_err);
fault_gate!(f22, 22, no_err);
fault_gate!(f23, 23, no_err);
fault_gate!(f24, 24, no_err);
fault_gate!(f25, 25, no_err);
fault_gate!(f26, 26, no_err);
fault_gate!(f27, 27, no_err);
fault_gate!(f28, 28, no_err);
fault_gate!(f29, 29, no_err);
fault_gate!(f30, 30, no_err);
fault_gate!(f31, 31, no_err);

type FaultFn = extern "C" fn() -> !;
static FAULT_FN: [FaultFn; 32] = [
    f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14, f15, f16, f17, f18, f19,
    f20, f21, f22, f23, f24, f25, f26, f27, f28, f29, f30, f31,
];

#[unsafe(no_mangle)]
extern "C" fn fault_report(vector: u64, code: u64, rip: u64) -> ! {
    crate::console::serial(b"cpu: fault ");
    crate::console::serial_num(vector);
    crate::console::serial(b" code ");
    crate::console::serial_num(code);
    console_hex(rip);
    crate::console::serial(b", the seance stops\n");
    crate::boot::halt();
}

fn console_hex(v: u64) {
    crate::console::serial(b" rip 0x");
    let mut buf = [0u8; 16];
    let mut i = buf.len();
    let mut v = v;
    while v != 0 {
        i -= 1;
        let digit = (v & 15) as usize;
        buf[i] = if digit < 10 {
            b'0' + digit as u8
        } else {
            b'a' + (digit - 10) as u8
        };
        v >>= 4;
    }
    if i == buf.len() {
        i -= 1;
        buf[i] = b'0';
    }
    crate::console::serial(&buf[i..]);
}

#[unsafe(naked)]
extern "C" fn quiet_bare() {
    core::arch::naked_asm!(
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
        "call quiet_line",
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

#[unsafe(no_mangle)]
extern "C" fn quiet_line(_frame: *mut SwitchFrame) {}

#[unsafe(naked)]
extern "C" fn clock_bare() {
    core::arch::naked_asm!(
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
            "call clock_tick",
            "test rax, rax",
            "je 5f",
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
            "mov rdx, [rax + 160]",
            "mov [rsp + 160], rdx",
            "5:",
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

#[unsafe(naked)]
extern "C" fn kbd_bare() {
    core::arch::naked_asm!(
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
        "call kbd_line",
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



pub fn outb(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack));
    }
}

pub fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags));
    }
    value
}

// The PIC moves off its BIOS vectors; init_pit unmasks IRQ0 and IRQ1.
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

pub fn init_pit() {
    outb(0x43, 0x36);
    outb(0x40, (PIT_DIV & 0xFF) as u8);
    outb(0x40, (PIT_DIV >> 8) as u8);
    outb(0x21, 0xFC);
}

const PIT_DIV: u16 = (1193182 / 60) as u16;

// The procession gates: a corpse calls its own birth, its own death and
// its own reap from ring 3, and the kernel answers in the same breath.
// Same skeleton as the seance gate — the corpse's registers land on the
// gate stack, the handler picks whoever walks next, and the chosen frame
// is copied over the pushed one before the iret.
type StubFn = extern "C" fn();
const PROCESSION_GATES: [(usize, StubFn); 3] = [
    (0x81, spawn_bare as StubFn),
    (0x82, exit_bare as StubFn),
    (0x83, wait_bare as StubFn),
];

macro_rules! procession_gate {
    ($stub:ident, $handler:literal) => {
        #[unsafe(naked)]
        extern "C" fn $stub() {
            core::arch::naked_asm!(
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
                concat!("call ", $handler),
                "test rax, rax",
                "je 4f",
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
                "4:",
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
            );
        }
    };
}

procession_gate!(spawn_bare, "spawn_gate");
procession_gate!(exit_bare, "exit_gate");
procession_gate!(wait_bare, "wait_gate");

// The fault gate: same skeleton as the procession's, one word longer on
// the way out — the CPU left an error code under the frame, and the
// iret must not eat it. The handler answers with another corpse's
// frame, or the same one, and the interrupted instruction simply
// happens again.
#[unsafe(naked)]
extern "C" fn page_fault_bare() {
    core::arch::naked_asm!(
        // The error code sits under the return address, the lowest slot
        // of the CPU's frame: drop it first, so the frame the gate reads
        // and the iret consumes both start at the rip.
        "add rsp, 8",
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
        "call page_fault_gate",
        "test rax, rax",
        "je 7f",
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
        "7:",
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
    );
}

// init_apic(): the local gate between the 8259 and the core. The LAPIC
// ships enabled with LINT0 masked, so the legacy line never reaches the
// CPU until something opens it. Mapping the LAPIC's MMIO page is a job
// this kernel's map was never asked to do, so the local gate is switched
// off outright and the 8259 line lands on the core the old way.
pub fn init_apic() {
    let base = msr_read(0x1b);
    if base & (1 << 11) != 0 {
        msr_write(0x1b, base & !(1 << 11));
    }
}

pub fn eoi_master() {
    outb(0x20, 0x20);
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

#[unsafe(naked)]
extern "C" fn seance_gate() {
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
