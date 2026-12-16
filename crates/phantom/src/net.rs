use alloc::vec::Vec;
use core::arch::asm;

// The Wire: one legacy virtio-net device, found on the PCI bus, driven
// through its BAR0 I/O ports, polled to completion against the used rings
// — no interrupts anywhere, the same terms the sepulcher's disk lives on.
// The ground was handed over by marrow: a handover page, two queue
// regions, and the packet slots, all under four gigabytes.
const NET_ADDR: usize = 0x3420_0000;
const WIRE_MAGIC: u32 = 0x3142_4557; // "WEB1"
const RX_QUEUE_OFF: usize = 0x1000;
const TX_QUEUE_OFF: usize = 0x9000;
const SLOT_OFF: usize = 0x11000;
const QUEUE_BYTES: usize = 0x8000;
const HDR: usize = 10;
const PAYLOAD: usize = 1526;
const OUR_IP: [u8; 4] = [10, 0, 2, 15];
const GATEWAY_IP: [u8; 4] = [10, 0, 2, 2];
const WAIT_BUDGET: u32 = 4_000_000;

static mut SEEN: u32 = 0;
// The wire, probed once at the driver's entry and kept for the ether:
// the whole stack breathes through this one device.
static mut THE_WIRE: Option<Wire> = None;

pub(crate) fn the_wire() -> Option<&'static mut Wire> {
    unsafe { core::ptr::addr_of_mut!(THE_WIRE).as_mut().unwrap().as_mut() }
}

// dump_region(): raw bytes of a ground region, for the wire's own autopsy
fn dump_region(ring: &Ring, off: usize, dst: &mut [u8]) {
    unsafe {
        let src = (ring.base + off) as *const u8;
        core::ptr::copy_nonoverlapping(src, dst.as_mut_ptr(), dst.len());
    }
}

fn hex_out(src: &[u8], out: &mut Vec<u8>) {
    let hex = b"0123456789abcdef";
    for byte in src {
        out.push(hex[(byte >> 4) as usize]);
        out.push(hex[(byte & 0xf) as usize]);
    }
}

fn seen_bump() -> u32 {
    unsafe {
        let seen = core::ptr::addr_of_mut!(SEEN).as_mut().unwrap();
        *seen += 1;
        *seen
    }
}

fn seen_count() -> u32 {
    unsafe { *core::ptr::addr_of_mut!(SEEN).as_mut().unwrap() }
}

#[repr(C)]
struct WireHandover {
    magic: u32,
    rx_queue_phys: u64,
    tx_queue_phys: u64,
    buf_phys: u64,
    done: u32,
}

fn outb(port: u16, v: u8) {
    unsafe {
        asm!("out dx, al", in("al") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
}

fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe {
        asm!("in al, dx", out("al") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
    v
}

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

fn outl(port: u16, v: u32) {
    unsafe {
        asm!("out dx, eax", in("eax") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
}

fn inl(port: u16) -> u32 {
    let v: u32;
    unsafe {
        asm!("in eax, dx", out("eax") v, in("dx") port, options(nomem, nostack, preserves_flags));
    }
    v
}

fn pause() {
    unsafe {
        asm!("pause", options(nomem, nostack, preserves_flags));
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

pub(crate) fn wb16(buf: &mut [u8], at: usize, v: u16) {
    buf[at] = (v >> 8) as u8;
    buf[at + 1] = v as u8;
}

pub(crate) fn checksum(block: &[u8]) -> u16 {
    let mut sum = 0u32;
    let mut i = 0;
    while i + 1 < block.len() {
        sum += ((block[i] as u32) << 8) | block[i + 1] as u32;
        i += 2;
    }
    if i < block.len() {
        sum += (block[i] as u32) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum >> 16) + (sum & 0xffff);
    }
    !(sum as u16)
}

pub(crate) fn mac_text(mac: &[u8; 6], out: &mut [u8; 17]) {
    let hex = b"0123456789abcdef";
    let mut at = 0;
    for (i, byte) in mac.iter().enumerate() {
        if i > 0 {
            out[at] = b':';
            at += 1;
        }
        out[at] = hex[(byte >> 4) as usize];
        out[at + 1] = hex[(byte & 0xf) as usize];
        at += 2;
    }
}

// The queue rings share the sepulcher's shape: descriptors in their
// table, the avail ring announcing the head of each chain, the used ring
// reporting what the device has swallowed. One chain is enough — the
// driver posts a buffer, waits for its echo, and posts it again.
struct Ring {
    base: usize,
    qnum: u32,
    last_used: u16,
}

impl Ring {
    fn desc(&self, i: usize) -> *mut u8 {
        (self.base + i * 16) as *mut u8
    }

    fn avail_at(&self) -> usize {
        16 * self.qnum as usize
    }

    fn avail_idx(&self) -> *mut u16 {
        (self.base + self.avail_at() + 2) as *mut u16
    }

    fn avail_slot(&self, idx: u16) -> *mut u16 {
        (self.base + self.avail_at() + 4 + 2 * (idx as usize % self.qnum as usize)) as *mut u16
    }

    fn used_at(&self) -> usize {
        let avail = self.avail_at();
        ((avail + 4 + 2 * self.qnum as usize) + 0xfff) & !0xfff
    }

    fn used_idx(&self) -> *const u16 {
        (self.base + self.used_at() + 2) as *const u16
    }

    // one chain, two descriptors: header, then body. On receive the
    // device writes the header too — the net header belongs to it, not
    // to us, unlike the disk's block header.
    fn chain(
        &self,
        hdr_phys: u64,
        hdr_len: u32,
        body_phys: u64,
        body_len: u32,
        body_write: bool,
        hdr_write: bool,
    ) {
        unsafe {
            let write_desc = |i: usize, addr: u64, len: u32, flags: u16, next: u16| {
                let d = self.desc(i);
                core::ptr::write_volatile(d as *mut u64, addr);
                core::ptr::write_volatile(d.add(8) as *mut u32, len);
                core::ptr::write_volatile(d.add(12) as *mut u32, (next as u32) << 16 | flags as u32);
            };
            write_desc(0, hdr_phys, hdr_len, if hdr_write { 3 } else { 1 }, 1);
            write_desc(1, body_phys, body_len, if body_write { 2 } else { 0 }, 0);
        }
    }

    fn arm(&self, bar: u16, queue: u16) {
        unsafe {
            let idx = core::ptr::read_volatile(self.avail_idx());
            core::ptr::write_volatile(self.avail_slot(idx), 0);
            core::ptr::write_volatile(self.avail_idx(), idx.wrapping_add(1));
            outw(bar + 0x10, queue);
        }
    }

    fn arrived(&self) -> bool {
        unsafe { core::ptr::read_volatile(self.used_idx()) != self.last_used }
    }

    fn used_len(&self) -> u32 {
        unsafe {
            let entry = self.base + self.used_at() + 4 + 8 * (self.last_used as usize % self.qnum as usize);
            core::ptr::read_volatile((entry + 4) as *const u32)
        }
    }

    fn advance(&mut self) {
        self.last_used = self.last_used.wrapping_add(1);
    }
}

pub(crate) struct Wire {
    bar: u16,
    pub(crate) mac: [u8; 6],
    rx: Ring,
    tx: Ring,
}

impl Wire {
    fn probe() -> Option<Wire> {
        let mut found = None;
        for dev in 0..32u32 {
            let id = pci_read(0, dev, 0x00);
            if id & 0xffff == 0x1af4 && id >> 16 == 0x1000 {
                found = Some(dev);
                break;
            }
        }
        let dev = found?;
        // I/O space and bus mastering, as with the disk: the device must
        // decode its BAR and DMA on its own.
        let cmd = pci_read(0, dev, 0x04);
        pci_write(0, dev, 0x04, cmd | 0x5);
        let bar = (pci_read(0, dev, 0x10) & 0xffff_fffc) as u16;
        let hand = unsafe { &*(NET_ADDR as *const WireHandover) };
        if hand.magic != WIRE_MAGIC {
            return None;
        }
        unsafe {
            // The queue pages come zeroed, but the morgue trusts nothing it
            // did not watch being buried.
            core::ptr::write_bytes((NET_ADDR + RX_QUEUE_OFF) as *mut u8, 0, QUEUE_BYTES);
            core::ptr::write_bytes((NET_ADDR + TX_QUEUE_OFF) as *mut u8, 0, QUEUE_BYTES);
        }
        let mut mac = [0u8; 6];
        for (i, byte) in mac.iter_mut().enumerate() {
            *byte = inb(bar + 0x14 + i as u16);
        }
        outb(bar + 0x12, 0);
        outb(bar + 0x12, 1 | 2);
        outw(bar + 0x0e, 0);
        let rx_qnum = inw(bar + 0x0c) as u32;
        outl(bar + 0x08, (hand.rx_queue_phys >> 12) as u32);
        outw(bar + 0x0e, 1);
        let tx_qnum = inw(bar + 0x0c) as u32;
        outl(bar + 0x08, (hand.tx_queue_phys >> 12) as u32);
        outb(bar + 0x12, 1 | 2 | 4);
        let wire = Wire {
            bar,
            mac,
            rx: Ring {
                base: NET_ADDR + RX_QUEUE_OFF,
                qnum: rx_qnum,
                last_used: 0,
            },
            tx: Ring {
                base: NET_ADDR + TX_QUEUE_OFF,
                qnum: tx_qnum,
                last_used: 0,
            },
        };
        // The receive chain goes up before anything is sent: a wire that
        // listens to nothing swallows the first answer whole.
        wire.rx.chain(
            hand.buf_phys,
            HDR as u32,
            hand.buf_phys + 0x100,
            PAYLOAD as u32,
            true,
            true,
        );
        wire.rx.arm(wire.bar, 0);
        Some(wire)
    }

    fn slot(&self, off: usize) -> *mut u8 {
        unsafe { (NET_ADDR + SLOT_OFF + off) as *mut u8 }
    }

    // receive(): a frame that landed, or silence. The body is copied out
    // before the chain goes back up — a reposted buffer belongs to the
    // device the moment the doorbell rings. The wire never stops
    // listening.
    pub(crate) fn receive(&mut self) -> Option<&'static [u8]> {
        if !self.rx.arrived() {
            return None;
        }
        let len = self.rx.used_len() as usize;
        self.rx.advance();
        let body = if len >= HDR && len <= HDR + PAYLOAD {
            unsafe {
                static mut COPY: [u8; PAYLOAD] = [0; PAYLOAD];
                let copy = core::ptr::addr_of_mut!(COPY).as_mut().unwrap();
                core::ptr::copy_nonoverlapping(
                    self.slot(0x100) as *const u8,
                    copy.as_mut_ptr(),
                    len - HDR,
                );
                Some(core::slice::from_raw_parts(copy.as_ptr(), len - HDR))
            }
        } else {
            None
        };
        let hand = unsafe { &*(NET_ADDR as *const WireHandover) };
        self.rx.chain(
            hand.buf_phys,
            HDR as u32,
            hand.buf_phys + 0x100,
            PAYLOAD as u32,
            true,
            true,
        );
        self.rx.arm(self.bar, 0);
        body
    }

    pub(crate) fn send(&mut self, frame: &[u8]) {
        let hand = unsafe { &*(NET_ADDR as *const WireHandover) };
        unsafe {
            let at = self.slot(0x1000);
            core::ptr::write_bytes(at, 0, HDR);
            core::ptr::copy_nonoverlapping(frame.as_ptr(), at.add(HDR), frame.len());
        }
        self.tx.chain(
            hand.buf_phys + 0x1000,
            HDR as u32,
            hand.buf_phys + 0x1000 + HDR as u64,
            frame.len() as u32,
            false,
            false,
        );
        self.tx.arm(self.bar, 1);
        let mut spins = 0u32;
        while !self.tx.arrived() {
            spins += 1;
            if spins > WAIT_BUDGET {
                return;
            }
            // the wire's completion lives in qemu's main loop, not an
            // iothread like the disk's: a driver that never yields stars
            // the wire it is waiting for
            if spins % 1024 == 0 {
                unsafe {
                    asm!("int 0x80");
                }
            }
            pause();
        }
        self.tx.advance();
    }

    // wait(): one frame worth wanting, or the budget runs dry. The wire
    // is polled with breathers — the device's completions land in qemu's
    // main loop, so a driver that never yields waits for a wire it is
    // itself strangling.
    fn wait(&mut self, want: impl Fn(&[u8]) -> bool) -> Option<&'static [u8]> {
        let mut spins = 0u32;
        loop {
            if let Some(frame) = self.receive() {
                seen_bump();
                if want(frame) {
                    return Some(frame);
                }
            }
            spins += 1;
            if spins > WAIT_BUDGET {
                return None;
            }
            if spins % 1024 == 0 {
                unsafe {
                    asm!("int 0x80");
                }
            }
            pause();
        }
    }
}

pub(crate) fn frame_type(frame: &[u8], ethertype: u16) -> bool {
    frame.len() >= 14 && ((frame[12] as u16) << 8 | frame[13] as u16) == ethertype
}

fn arp_got(frame: &[u8]) -> bool {
    frame_type(frame, 0x0806)
        && frame.len() >= 14 + 28
        && frame[14 + 7] == 2
        && frame[14 + 14..14 + 18] == GATEWAY_IP
}

fn echo_got(frame: &[u8], seq: u16) -> bool {
    if !frame_type(frame, 0x0800) || frame.len() < 14 + 20 + 8 {
        return false;
    }
    if frame[14 + 9] != 1 || frame[14 + 20] != 0 {
        return false;
    }
    let icmp = &frame[14 + 20..];
    ((icmp[4] as u16) << 8 | icmp[5] as u16) == 0x4e43
        && ((icmp[6] as u16) << 8 | icmp[7] as u16) == seq
}

fn post_line(board: &seance::transport::Board, body: &[u8]) {
    let mut frame = Vec::with_capacity(body.len() + 1);
    frame.push(b'W');
    frame.extend_from_slice(body);
    while !board.post(&board.rsp, &frame) {
        pause();
    }
}

fn push_num(out: &mut Vec<u8>, v: u32) {
    if v == 0 {
        out.push(b'0');
        return;
    }
    let mut digits = [0u8; 10];
    let mut i = digits.len();
    let mut v = v;
    while v > 0 {
        i -= 1;
        digits[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    out.extend_from_slice(&digits[i..]);
}

fn post_mac(board: &seance::transport::Board, prefix: &[u8], mac: &[u8; 6]) {
    let mut body = Vec::with_capacity(prefix.len() + 17);
    body.extend_from_slice(prefix);
    let mut text = [0u8; 17];
    mac_text(mac, &mut text);
    body.extend_from_slice(&text);
    post_line(board, &body);
}

// wire_up(): the whole conversation at once, before the nap gets a word
// in. Probe the bus, ask who holds the gateway, ring three echoes, and
// post every answer as a frame the gate will print. However the talk
// ends, the done byte goes up at the end — the kernel sleeps the driver
// only after it.
pub fn wire_up(board: &seance::transport::Board) {
    speak(board);
    unsafe {
        let hand = (NET_ADDR as *mut WireHandover).as_mut().unwrap();
        hand.done = 1;
    }
}

fn speak(board: &seance::transport::Board) {
    let probed = Wire::probe();
    unsafe {
        *core::ptr::addr_of_mut!(THE_WIRE).as_mut().unwrap() = probed;
    }
    let mut wire = match the_wire() {
        Some(wire) => {
            post_mac(board, b"the wire answers, ", &wire.mac);
            wire
        }
        None => {
            post_line(board, b"no wire on the bus");
            return;
        }
    };
    // ask the wire who holds the gateway
    let mut ask = [0u8; 42];
    for i in 0..6 {
        ask[i] = 0xff;
        ask[6 + i] = wire.mac[i];
    }
    wb16(&mut ask, 12, 0x0806);
    wb16(&mut ask, 14, 1);
    wb16(&mut ask, 16, 0x0800);
    ask[18] = 6;
    ask[19] = 4;
    wb16(&mut ask, 20, 1);
    ask[22..28].copy_from_slice(&wire.mac);
    ask[28..32].copy_from_slice(&OUR_IP);
    ask[38..42].copy_from_slice(&GATEWAY_IP);
    wire.send(&ask);
    let gateway = match wire.wait(arp_got) {
        Some(frame) => {
            let mut gw = [0u8; 6];
            gw.copy_from_slice(&frame[14 + 8..14 + 14]);
            gw
        }
        None => {
            // the rings' own bytes, for the wire's autopsy: descriptor 0,
            // the avail head, the used head, and the payload slot's start
            let n = seen_count();
            let mut body = Vec::with_capacity(240);
            body.extend_from_slice(b"saw ");
            push_num(&mut body, n);
            let mut raw = [0u8; 32];
            dump_region(&wire.rx, 0, &mut raw[..16]);
            body.extend_from_slice(b" d:");
            hex_out(&raw[..16], &mut body);
            dump_region(&wire.rx, wire.rx.avail_at(), &mut raw[..8]);
            body.extend_from_slice(b" a:");
            hex_out(&raw[..8], &mut body);
            dump_region(&wire.rx, wire.rx.used_at(), &mut raw);
            body.extend_from_slice(b" u:");
            hex_out(&raw, &mut body);
            unsafe {
                let src = wire.slot(0x100) as *const u8;
                core::ptr::copy_nonoverlapping(src, raw.as_mut_ptr(), 16);
            }
            body.extend_from_slice(b" p:");
            hex_out(&raw[..16], &mut body);
            post_line(board, &body);
            return;
        }
    };
    post_mac(board, b"the gateway answers, ", &gateway);
    let mut hits = 0u8;
    for seq in 1..=3u16 {
        let mut ping = [0u8; 14 + 20 + 16];
        for i in 0..6 {
            ping[i] = gateway[i];
            ping[6 + i] = wire.mac[i];
        }
        wb16(&mut ping, 12, 0x0800);
        ping[14] = 0x45;
        wb16(&mut ping, 14 + 2, 36);
        wb16(&mut ping, 14 + 4, 0x4e43u16.wrapping_add(seq));
        ping[14 + 8] = 64;
        ping[14 + 9] = 1;
        ping[14 + 12..14 + 16].copy_from_slice(&OUR_IP);
        ping[14 + 16..14 + 20].copy_from_slice(&GATEWAY_IP);
        let ip_ck = checksum(&ping[14..14 + 20]);
        wb16(&mut ping, 14 + 10, ip_ck);
        ping[14 + 20] = 8;
        wb16(&mut ping, 14 + 24, 0x4e43);
        wb16(&mut ping, 14 + 26, seq);
        ping[14 + 28..14 + 36].copy_from_slice(b"necrosis");
        let ic_ck = checksum(&ping[14 + 20..]);
        wb16(&mut ping, 14 + 22, ic_ck);
        wire.send(&ping);
        if wire.wait(|f| echo_got(f, seq)).is_some() {
            hits += 1;
        }
    }
    if hits == 3 {
        post_line(board, b"3 echoes came home");
    } else {
        post_line(board, b"the wire ate our echoes");
    }
}
