use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::arch::asm;

use crate::net::{self, Wire};
use seance::transport::Board;
use seance::venti::{
    decode_venti, encode_venti, EV_ARP, EV_NOTE, EV_PUT9P, EV_SERVE9P, EV_UDP_ECHO, REPLY_FLAG,
    VR_FAIL,
};
use seance::{decode_reply_tagged, encode_tagged, Message, VERSION_9P};

// The Ether (1.8): IP, UDP and TCP over the cobweb, in the order
// 4.3BSD laid them out — the header fields and the state names below
// are the donor's, the driver is ours (see donors.toml, bsd4.3-tahoe).
// One wire, one conversation at a time: the door side listens on the
// 9P port, the errand side dials it, and every step yields through
// int 0x80 so the graveyard keeps breathing while the wire talks.

const PROTO_ICMP: u8 = 1;
const PROTO_TCP: u8 = 6;
const PROTO_UDP: u8 = 17;
const ETH_IP: u16 = 0x0800;
const ETH_ARP: u16 = 0x0806;
const SEGMENT_CAP: usize = 1200;
const WAIT_BUDGET: u32 = 4_000_000;
const P9_PORT: u16 = 564;
const ECHO_PORT: u16 = 7;
const ERRAND_PORT: u16 = 40443;

const SERVER_IP: [u8; 4] = [10, 0, 3, 1];
const CLIENT_IP: [u8; 4] = [10, 0, 3, 2];
const NEIGHBOR_IP: [u8; 4] = [10, 0, 3, 1];

// the TCP state names, spelled as 4.3BSD's tcp_fsm.h spells them
const TCPS_CLOSED: u8 = 0;
const TCPS_LISTEN: u8 = 1;
const TCPS_SYN_SENT: u8 = 2;
const TCPS_SYN_RCVD: u8 = 3;
const TCPS_ESTABLISHED: u8 = 4;
const TCPS_FIN_WAIT_1: u8 = 5;
const TCPS_CLOSE_WAIT: u8 = 6;
const TCPS_LAST_ACK: u8 = 7;

const TH_FIN: u8 = 1;
const TH_SYN: u8 = 2;
const TH_RST: u8 = 4;
const TH_ACK: u8 = 16;

static mut READY: bool = false;
static mut DOOR_SIDE: bool = false;
static mut LOCAL_IP: [u8; 4] = [10, 0, 2, 15];
static mut IP_ID: u16 = 0x4e43;
static mut ISS: u32 = 0x4e43_0000;

// the arp table: who holds which address on this segment
const ARP_CAP: usize = 4;
static mut ARP_IP: [[u8; 4]; ARP_CAP] = [[0; 4]; ARP_CAP];
static mut ARP_MAC: [[u8; 6]; ARP_CAP] = [[0; 6]; ARP_CAP];
static mut ARP_N: usize = 0;

// the udp side: one bound port (the echo bell) and one wanted datagram
// (the errand's own echo, caught before the stray bell prints it)
static mut BOUND_PORT: u16 = 0;
static mut ECHO_BELL: bool = false;
static mut WANT_UDP: Option<([u8; 4], u16, Vec<u8>)> = None;
static mut GOT_UDP: Option<Vec<u8>> = None;
static mut STRAY_BELL: bool = false;

// the one connection
struct Tcp {
    state: u8,
    lport: u16,
    rport: u16,
    peer_ip: [u8; 4],
    peer_mac: [u8; 6],
    snd_nxt: u32,
    rcv_nxt: u32,
    rx: Vec<u8>,
}

static mut TCP: Option<Tcp> = None;
// the stranger's 9P frame waits in one slot until the gravekeeper takes
// it; the wire never pushes, the gravekeeper pulls
static mut STRANGER_Q: Option<Vec<u8>> = None;
static mut STRANGER_GONE: bool = false;

fn yield_breath() {
    unsafe {
        asm!("int 0x80");
    }
}

fn pause() {
    unsafe {
        asm!("pause", options(nomem, nostack, preserves_flags));
    }
}

fn wb16(buf: &mut [u8], at: usize, v: u16) {
    buf[at] = (v >> 8) as u8;
    buf[at + 1] = v as u8;
}

fn rd16(buf: &[u8], at: usize) -> u16 {
    ((buf[at] as u16) << 8) | buf[at + 1] as u16
}

fn rd32(buf: &[u8], at: usize) -> u32 {
    ((buf[at] as u32) << 24) | ((buf[at + 1] as u32) << 16) | ((buf[at + 2] as u32) << 8) | buf[at + 3] as u32
}

fn post_line(board: &Board, body: &[u8]) {
    let mut frame = Vec::with_capacity(body.len() + 1);
    frame.push(b'W');
    frame.extend_from_slice(body);
    while !board.post(&board.rsp, &frame) {
        yield_breath();
    }
}

fn ip_text(ip: &[u8; 4], out: &mut Vec<u8>) {
    for (i, byte) in ip.iter().enumerate() {
        if i > 0 {
            out.push(b'.');
        }
        num_out(*byte as u32, out);
    }
}

fn num_out(mut v: u32, out: &mut Vec<u8>) {
    if v == 0 {
        out.push(b'0');
        return;
    }
    let mut digits = [0u8; 10];
    let mut i = digits.len();
    while v > 0 {
        i -= 1;
        digits[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    out.extend_from_slice(&digits[i..]);
}

fn same_ip(a: &[u8; 4], b: &[u8; 4]) -> bool {
    a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3]
}

// --- the arp table ---------------------------------------------------

fn arp_lookup(ip: &[u8; 4]) -> Option<[u8; 6]> {
    unsafe {
        let n = *core::ptr::addr_of!(ARP_N);
        for i in 0..n {
            if same_ip(&ARP_IP[i], ip) {
                return Some(ARP_MAC[i]);
            }
        }
        None
    }
}

fn arp_remember(ip: [u8; 4], mac: [u8; 6]) {
    if arp_lookup(&ip).is_some() {
        return;
    }
    unsafe {
        let n = core::ptr::addr_of_mut!(ARP_N).as_mut().unwrap();
        if *n < ARP_CAP {
            ARP_IP[*n] = ip;
            ARP_MAC[*n] = mac;
            *n += 1;
        }
    }
}

// arp_ask(): who holds this address? a broadcast question, as the
// cobweb's own roll call already does for the gateway.
fn arp_ask(wire: &mut Wire, ip: &[u8; 4]) {
    let mut ask = [0u8; 42];
    let mac = wire.mac;
    for i in 0..6 {
        ask[i] = 0xff;
        ask[6 + i] = mac[i];
    }
    net::wb16(&mut ask, 12, 0x0806);
    net::wb16(&mut ask, 14, 1);
    net::wb16(&mut ask, 16, 0x0800);
    ask[18] = 6;
    ask[19] = 4;
    net::wb16(&mut ask, 20, 1);
    ask[22..28].copy_from_slice(&mac);
    unsafe {
        ask[28..32].copy_from_slice(&*core::ptr::addr_of!(LOCAL_IP));
    }
    ask[38..42].copy_from_slice(ip);
    wire.send(&ask);
}

// resolve(): the mac for an ip, asking the wire and waiting for the
// answer if the table is silent.
fn resolve(wire: &mut Wire, ip: &[u8; 4]) -> Option<[u8; 6]> {
    if let Some(mac) = arp_lookup(ip) {
        return Some(mac);
    }
    arp_ask(wire, ip);
    let mut spins = 0u32;
    loop {
        if let Some(frame) = wire.receive() {
            ether_rx(frame, true);
            if let Some(mac) = arp_lookup(ip) {
                return Some(mac);
            }
        }
        spins += 1;
        if spins > WAIT_BUDGET {
            return None;
        }
        if spins % 1024 == 0 {
            yield_breath();
        }
        pause();
    }
}

// --- the wire's ears -------------------------------------------------

// ether_rx(): one frame off the wire, fed to the stack. The arp answers
// feed the table no matter the mode; the ip frames belong to the stack
// only after the door opened or the errand began.
pub(crate) fn ether_rx(frame: &[u8], feed_only: bool) {
    if net::frame_type(frame, ETH_ARP) && frame.len() >= 14 + 28 {
        let mut sender_ip = [0u8; 4];
        sender_ip.copy_from_slice(&frame[14 + 14..14 + 18]);
        let mut sender_mac = [0u8; 6];
        sender_mac.copy_from_slice(&frame[14 + 8..14 + 14]);
        // whoever speaks arp names an address and a holder: learn both
        arp_remember(sender_ip, sender_mac);
        let opcode = rd16(frame, 14 + 6);
        if opcode == 1 {
            let mut target = [0u8; 4];
            target.copy_from_slice(&frame[14 + 24..14 + 28]);
            let ours = unsafe { *core::ptr::addr_of!(LOCAL_IP) };
            if same_ip(&target, &ours) {
                if let Some(mut wire) = net::the_wire() {
                    // the roll call: say who we are, to the asker alone
                    let mut say = [0u8; 42];
                    say[..6].copy_from_slice(&frame[6..12]);
                    say[6..12].copy_from_slice(&wire.mac);
                    net::wb16(&mut say, 12, ETH_ARP);
                    net::wb16(&mut say, 14, 1);
                    net::wb16(&mut say, 16, 0x0800);
                    say[18] = 6;
                    say[19] = 4;
                    net::wb16(&mut say, 20, 2);
                    say[22..28].copy_from_slice(&wire.mac);
                    say[28..32].copy_from_slice(&ours);
                    say[32..38].copy_from_slice(&frame[6..12]);
                    say[38..42].copy_from_slice(&sender_ip);
                    wire.send(&say);
                }
            }
        }
        return;
    }
    if feed_only || !net::frame_type(frame, ETH_IP) || frame.len() < 14 + 20 {
        return;
    }
    unsafe {
        if !*core::ptr::addr_of!(READY) {
            return;
        }
    }
    // the ip header: version, no options, the checksum honest
    if frame[14] != 0x45 {
        return;
    }
    let total = rd16(frame, 14 + 2) as usize;
    if total < 20 || frame.len() < 14 + total {
        return;
    }
    let mut hdr = [0u8; 20];
    hdr.copy_from_slice(&frame[14..34]);
    let sum = net::checksum(&hdr);
    if sum != 0 {
        return;
    }
    let dst = [frame[14 + 16], frame[14 + 17], frame[14 + 18], frame[14 + 19]];
    let src = [frame[14 + 12], frame[14 + 13], frame[14 + 14], frame[14 + 15]];
    unsafe {
        if !same_ip(&dst, &*core::ptr::addr_of!(LOCAL_IP)) {
            return;
        }
    }
    let mut src_mac = [0u8; 6];
    src_mac.copy_from_slice(&frame[6..12]);
    let body = &frame[14 + 20..14 + total];
    match frame[14 + 9] {
        PROTO_UDP if body.len() >= 8 => udp_in(&src, src_mac, body),
        PROTO_TCP if body.len() >= 20 => tcp_in(&src, src_mac, body),
        _ => {}
    }
}

// --- udp -------------------------------------------------------------

fn udp_checksum(src: &[u8; 4], dst: &[u8; 4], body: &[u8]) -> u16 {
    let mut pseudo = Vec::with_capacity(12 + body.len());
    pseudo.extend_from_slice(src);
    pseudo.extend_from_slice(dst);
    pseudo.push(0);
    pseudo.push(PROTO_UDP);
    wb16(&mut pseudo, 8, body.len() as u16);
    pseudo.extend_from_slice(body);
    if pseudo.len() % 2 == 1 {
        pseudo.push(0);
    }
    net::checksum(&pseudo)
}

// ip_head(): the ethernet and ip headers in one sitting — the fields
// are written into a header that is already the right length, never
// past a vector's end
fn ip_head(frame: &mut Vec<u8>, dst_mac: &[u8; 6], src_mac: &[u8; 6], proto: u8, payload: usize, id: &mut u16, src_ip: &[u8; 4], dst_ip: &[u8; 4]) {
    frame.extend_from_slice(dst_mac);
    frame.extend_from_slice(src_mac);
    frame.extend_from_slice(&[0x08, 0x00]);
    let head_at = frame.len();
    frame.extend_from_slice(&[0; 20]);
    frame[head_at] = 0x45;
    frame[head_at + 1] = 0;
    wb16(frame, head_at + 2, (20 + payload) as u16);
    *id = id.wrapping_add(1);
    wb16(frame, head_at + 4, *id);
    wb16(frame, head_at + 6, 0);
    frame[head_at + 8] = 64;
    frame[head_at + 9] = proto;
    frame[head_at + 12..head_at + 16].copy_from_slice(src_ip);
    frame[head_at + 16..head_at + 20].copy_from_slice(dst_ip);
    let ck = net::checksum(&frame[head_at..head_at + 20]);
    wb16(frame, head_at + 10, ck);
}

fn udp_send(wire: &mut Wire, dst_ip: &[u8; 4], dst_port: u16, src_port: u16, data: &[u8]) -> bool {
    unsafe {
        if same_ip(dst_ip, &*core::ptr::addr_of!(LOCAL_IP)) {
            // the wire does not hear our own voice: a datagram addressed
            // to us never leaves the house, it rings inside
            let src = *core::ptr::addr_of!(LOCAL_IP);
            let mut udp = [0u8; 8];
            wb16(&mut udp, 0, src_port);
            wb16(&mut udp, 2, dst_port);
            wb16(&mut udp, 4, (8 + data.len()) as u16);
            let ck = udp_checksum(&src, dst_ip, &{
                let mut whole = Vec::with_capacity(8 + data.len());
                whole.extend_from_slice(&udp);
                whole.extend_from_slice(data);
                whole
            });
            wb16(&mut udp, 6, ck);
            let mut whole = Vec::with_capacity(8 + data.len());
            whole.extend_from_slice(&udp);
            whole.extend_from_slice(data);
            udp_in(&src, [0; 6], &whole);
            return true;
        }
    }
    let mac = match resolve(wire, dst_ip) {
        Some(mac) => mac,
        None => return false,
    };
    let mut frame = Vec::with_capacity(14 + 20 + 8 + data.len());
    let src_ip = unsafe { *core::ptr::addr_of!(LOCAL_IP) };
    let head_at;
    unsafe {
        let id = core::ptr::addr_of_mut!(IP_ID).as_mut().unwrap();
        ip_head(&mut frame, &mac, &wire.mac, PROTO_UDP, 8 + data.len(), id, &src_ip, dst_ip);
    }
    head_at = 14;
    let udp_at = frame.len();
    frame.extend_from_slice(&[0; 8]);
    wb16(&mut frame, udp_at, src_port);
    wb16(&mut frame, udp_at + 2, dst_port);
    wb16(&mut frame, udp_at + 4, (8 + data.len()) as u16);
    frame.extend_from_slice(data);
    if frame.len() % 2 == 1 {
        frame.push(0);
    }
    let ck = udp_checksum(
        unsafe { &*core::ptr::addr_of!(LOCAL_IP) },
        dst_ip,
        &frame[udp_at..udp_at + 8 + data.len()],
    );
    wb16(&mut frame, udp_at + 6, ck);
    wire.send(&frame[0..14 + 20 + 8 + data.len()]);
    true
}



fn udp_in(src_ip: &[u8; 4], _src_mac: [u8; 6], body: &[u8]) {
    let sport = rd16(body, 0);
    let dport = rd16(body, 2);
    let len = rd16(body, 4) as usize;
    if len < 8 || body.len() < len {
        return;
    }
    let data = &body[8..len];
    unsafe {
        let want = core::ptr::addr_of_mut!(WANT_UDP).as_mut().unwrap();
        if let Some((wip, wport, wdata)) = want.as_ref() {
            if same_ip(wip, src_ip) && *wport == sport && wdata.as_slice() == data {
                let got = core::ptr::addr_of_mut!(GOT_UDP).as_mut().unwrap();
                *got = Some(data.to_vec());
                *want = None;
                return;
            }
        }
        let bound = *core::ptr::addr_of!(BOUND_PORT);
        if bound != 0 && dport == bound {
            // the echo bell: back to the sender, byte for byte
            let rang = *core::ptr::addr_of!(ECHO_BELL);
            if !rang {
                *core::ptr::addr_of_mut!(ECHO_BELL).as_mut().unwrap() = true;
                STRAY_LINE = Some(Vec::from(&b"ether: the echo bell rung"[..]));
            }
            let _ = udp_send(&mut net::the_wire().unwrap(), src_ip, sport, bound, data);
            return;
        }
        let stray = *core::ptr::addr_of!(STRAY_BELL);
        if !stray && !data.is_empty() {
            *core::ptr::addr_of_mut!(STRAY_BELL).as_mut().unwrap() = true;
            // a stray print goes out through the board when the tick has
            // a mouth to print with; keep it for the next tick
            let mut kept = Vec::with_capacity(data.len() + 40);
            kept.extend_from_slice(b"ether: a stray datagram rang, ");
            kept.extend_from_slice(data);
            STRAY_LINE = Some(kept);
        }
    }
}

static mut STRAY_LINE: Option<Vec<u8>> = None;

// --- tcp ---------------------------------------------------------------

fn tcp_checksum(src: &[u8; 4], dst: &[u8; 4], body: &[u8]) -> u16 {
    let mut pseudo = Vec::with_capacity(12 + body.len());
    pseudo.extend_from_slice(src);
    pseudo.extend_from_slice(dst);
    pseudo.push(0);
    pseudo.push(PROTO_TCP);
    wb16(&mut pseudo, 8, body.len() as u16);
    pseudo.extend_from_slice(body);
    if pseudo.len() % 2 == 1 {
        pseudo.push(0);
    }
    net::checksum(&pseudo)
}

// tcp_seg(): one segment out, in whatever state the conversation stands.
fn tcp_seg(t: &Tcp, wire: &mut Wire, flags: u8, payload: &[u8]) {
    let mut frame = Vec::with_capacity(14 + 20 + 20 + payload.len());
    let src_ip = unsafe { *core::ptr::addr_of!(LOCAL_IP) };
    unsafe {
        let id = core::ptr::addr_of_mut!(IP_ID).as_mut().unwrap();
        ip_head(&mut frame, &t.peer_mac, &wire.mac, PROTO_TCP, 20 + payload.len(), id, &src_ip, &t.peer_ip);
    }
    let tcp_at = frame.len();
    frame.extend_from_slice(&[0; 20]);
    wb16(&mut frame, tcp_at, t.lport);
    wb16(&mut frame, tcp_at + 2, t.rport);
    wb32(&mut frame, tcp_at + 4, t.snd_nxt);
    wb32(&mut frame, tcp_at + 8, t.rcv_nxt);
    frame[tcp_at + 12] = 0x50;
    frame[tcp_at + 13] = flags;
    wb16(&mut frame, tcp_at + 14, 0x2000);
    wb16(&mut frame, tcp_at + 18, 0);
    frame.extend_from_slice(payload);
    let ck = tcp_checksum(
        unsafe { &*core::ptr::addr_of!(LOCAL_IP) },
        &t.peer_ip,
        &frame[tcp_at..tcp_at + 20 + payload.len()],
    );
    wb16(&mut frame, tcp_at + 16, ck);
    wire.send(&frame[0..14 + 20 + 20 + payload.len()]);
}

fn wb32(buf: &mut [u8], at: usize, v: u32) {
    buf[at] = (v >> 24) as u8;
    buf[at + 1] = (v >> 16) as u8;
    buf[at + 2] = (v >> 8) as u8;
    buf[at + 3] = v as u8;
}

fn tcp_in(src_ip: &[u8; 4], src_mac: [u8; 6], body: &[u8]) {
    let sport = rd16(body, 0);
    let dport = rd16(body, 2);
    let seq = rd32(body, 4);
    let ack = rd32(body, 8);
    let offset = (body[12] >> 4) as usize;
    let flags = body[13];
    if offset < 5 || body.len() < 4 * offset {
        return;
    }
    let payload = &body[4 * offset..];
    unsafe {
        let slot = core::ptr::addr_of_mut!(TCP).as_mut().unwrap();
        let t = match slot.as_mut() {
            Some(t) => t,
            None => return,
        };
        if t.lport != dport {
            return;
        }
        let open = matches!(
            t.state,
            TCPS_SYN_RCVD | TCPS_ESTABLISHED | TCPS_FIN_WAIT_1 | TCPS_CLOSE_WAIT | TCPS_LAST_ACK
        );
        if open && !same_ip(&t.peer_ip, src_ip) {
            return;
        }
        match t.state {
            TCPS_LISTEN => {
                if flags & TH_SYN != 0 && flags & TH_ACK == 0 {
                    t.peer_ip = *src_ip;
                    t.peer_mac = src_mac;
                    t.rport = sport;
                    t.rcv_nxt = seq.wrapping_add(1);
                    // the SYN|ACK carries our own issue number; only after
                    // it is on the wire does our next move past it
                    let snapshot = t.clone_for_seg();
                    tcp_seg(&snapshot, &mut net::the_wire().unwrap(), TH_SYN | TH_ACK, &[]);
                    t.snd_nxt = t.snd_nxt.wrapping_add(1);
                    t.state = TCPS_SYN_RCVD;
                    STRANGER_LINE = {
                        let mut line = Vec::with_capacity(48);
                        line.extend_from_slice(b"ether: a stranger walked in from ");
                        ip_text(src_ip, &mut line);
                        Some(line)
                    };
                }
            }
            TCPS_SYN_SENT => {
                if flags & (TH_SYN | TH_ACK) == (TH_SYN | TH_ACK) {
                    t.rcv_nxt = seq.wrapping_add(1);
                    t.snd_nxt = ack;
                    let snapshot = t.clone_for_seg();
                    tcp_seg(&snapshot, &mut net::the_wire().unwrap(), TH_ACK, &[]);
                    t.state = TCPS_ESTABLISHED;
                }
            }
            TCPS_SYN_RCVD => {
                if flags & TH_ACK != 0 {
                    t.snd_nxt = ack;
                    t.state = TCPS_ESTABLISHED;
                }
            }
            TCPS_ESTABLISHED | TCPS_CLOSE_WAIT | TCPS_FIN_WAIT_1 | TCPS_LAST_ACK => {
                if flags & TH_ACK != 0 && t.state == TCPS_LAST_ACK {
                    // the stranger's last nod: the line is closed
                    if !STRANGER_GONE {
                        STRANGER_GONE = true;
                        STRAY_LINE = Some(Vec::from(&b"ether: the stranger left"[..]));
                    }
                    *slot = None;
                    return;
                }
                if t.state == TCPS_FIN_WAIT_1 && flags & TH_FIN != 0 {
                    // the neighbor hung up too: nod and be gone, no
                    // two-MSL linger — one conversation, no old twins
                    t.rcv_nxt = seq.wrapping_add(1 + payload.len() as u32);
                    let snapshot = t.clone_for_seg();
                    tcp_seg(&snapshot, &mut net::the_wire().unwrap(), TH_ACK, &[]);
                    *slot = None;
                    return;
                }
                if !payload.is_empty() {
                    // in-order bytes only: no reordering, no window —
                    // a quiet wire loses nothing, a busy one waits
                    if seq == t.rcv_nxt {
                        t.rx.extend_from_slice(payload);
                        t.rcv_nxt = t.rcv_nxt.wrapping_add(payload.len() as u32);
                    }
                }
                if flags & TH_FIN != 0 {
                    t.rcv_nxt = t.rcv_nxt.wrapping_add(1);
                    if t.state == TCPS_ESTABLISHED {
                        t.state = TCPS_CLOSE_WAIT;
                        // the gravekeeper hangs up right after the stranger
                        let snapshot = t.clone_for_seg();
                        let wire = &mut net::the_wire().unwrap();
                        tcp_seg(&snapshot, wire, TH_ACK, &[]);
                        t.snd_nxt = t.snd_nxt.wrapping_add(1);
                        tcp_seg(t, wire, TH_FIN | TH_ACK, &[]);
                        t.state = TCPS_LAST_ACK;
                        return;
                    }
                }
                // a pure ack never begets an ack: only bytes, a syn or a
                // fin earn one, or the two machines nod at each other forever
                if !payload.is_empty() || flags & (TH_SYN | TH_FIN) != 0 {
                    let snapshot = t.clone_for_seg();
                    tcp_seg(&snapshot, &mut net::the_wire().unwrap(), TH_ACK, &[]);
                }
            }
            _ => {}
        }
    }
}

static mut STRANGER_LINE: Option<Vec<u8>> = None;

impl Tcp {
    fn clone_for_seg(&self) -> Tcp {
        Tcp {
            state: self.state,
            lport: self.lport,
            rport: self.rport,
            peer_ip: self.peer_ip,
            peer_mac: self.peer_mac,
            snd_nxt: self.snd_nxt,
            rcv_nxt: self.rcv_nxt,
            rx: Vec::new(),
        }
    }
}

fn tcp_send(wire: &mut Wire, payload: &[u8]) -> bool {
    unsafe {
        let slot = core::ptr::addr_of_mut!(TCP).as_mut().unwrap();
        let t = match slot.as_mut() {
            Some(t) => t,
            None => return false,
        };
        if t.state != TCPS_ESTABLISHED {
            return false;
        }
        let mut at = 0usize;
        while at < payload.len() {
            let take = (payload.len() - at).min(SEGMENT_CAP);
            // the segment carries the number its first byte stands at;
            // only after it is out does our next move past them
            let snapshot = t.clone_for_seg();
            t.snd_nxt = t.snd_nxt.wrapping_add(take as u32);
            tcp_seg(&snapshot, wire, TH_ACK, &payload[at..at + take]);
            at += take;
        }
        true
    }
}

// stream_peek(): is a whole frame lying in the stream? Looks, never
// takes — the waits peek, the readers take.
fn stream_peek() -> bool {
    unsafe {
        let slot = core::ptr::addr_of_mut!(TCP).as_mut().unwrap();
        let t = match slot.as_mut() {
            Some(t) => t,
            None => return false,
        };
        if t.rx.len() < 4 {
            return false;
        }
        let size = (t.rx[0] as usize)
            | (t.rx[1] as usize) << 8
            | (t.rx[2] as usize) << 16
            | (t.rx[3] as usize) << 24;
        size >= 7 && size <= 4 * SEGMENT_CAP && t.rx.len() >= size
    }
}

// the stream reader: the 9P frames ride the stream with their own
// 4-byte size first, as 9P always travels
fn stream_frame() -> Option<Vec<u8>> {
    unsafe {
        let slot = core::ptr::addr_of_mut!(TCP).as_mut().unwrap();
        let t = slot.as_mut()?;
        if t.rx.len() < 4 {
            return None;
        }
        let size = (t.rx[0] as usize)
            | (t.rx[1] as usize) << 8
            | (t.rx[2] as usize) << 16
            | (t.rx[3] as usize) << 24;
        if size < 7 || size > 4 * SEGMENT_CAP {
            return None;
        }
        if t.rx.len() < size {
            return None;
        }
        let frame = t.rx[..size].to_vec();
        t.rx.drain(..size);
        Some(frame)
    }
}

fn tcp_close(wire: &mut Wire) {
    unsafe {
        let slot = core::ptr::addr_of_mut!(TCP).as_mut().unwrap();
        if let Some(t) = slot.as_mut() {
            if t.state == TCPS_ESTABLISHED {
                let snapshot = t.clone_for_seg();
                t.snd_nxt = t.snd_nxt.wrapping_add(1);
                tcp_seg(&snapshot, wire, TH_FIN | TH_ACK, &[]);
                t.state = TCPS_FIN_WAIT_1;
            }
        }
    }
}

// poll_wire(): one breath of the wire, fed to the stack
fn poll_once() {
    if let Some(wire) = net::the_wire() {
        if let Some(frame) = wire.receive() {
            ether_rx(frame, false);
        }
    }
}

// --- the door (the server side, opened with w) ------------------------

pub(crate) fn door_open(board: &Board) {
    unsafe {
        *core::ptr::addr_of_mut!(LOCAL_IP).as_mut().unwrap() = SERVER_IP;
        *core::ptr::addr_of_mut!(DOOR_SIDE).as_mut().unwrap() = true;
        *core::ptr::addr_of_mut!(BOUND_PORT).as_mut().unwrap() = ECHO_PORT;
        *core::ptr::addr_of_mut!(READY).as_mut().unwrap() = true;
        let iss = core::ptr::addr_of_mut!(ISS).as_mut().unwrap();
        *iss = iss.wrapping_add(0x1000);
        *core::ptr::addr_of_mut!(TCP).as_mut().unwrap() = Some(Tcp {
            state: TCPS_LISTEN,
            lport: P9_PORT,
            rport: 0,
            peer_ip: [0; 4],
            peer_mac: [0; 6],
            snd_nxt: *iss,
            rcv_nxt: 0,
            rx: Vec::new(),
        });
    }
    post_line(board, b"ether: the door stands open at 10.0.3.1");
}

// --- the errand (the client side, run with e) -------------------------

fn wait_steps(spins: &mut u32, mut body: impl FnMut() -> bool) -> bool {
    loop {
        if body() {
            return true;
        }
        *spins += 1;
        if *spins > WAIT_BUDGET {
            return false;
        }
        if *spins % 1024 == 0 {
            yield_breath();
        }
        pause();
    }
}

pub(crate) fn errand(board: &Board) {
    unsafe {
        *core::ptr::addr_of_mut!(LOCAL_IP).as_mut().unwrap() = CLIENT_IP;
        *core::ptr::addr_of_mut!(DOOR_SIDE).as_mut().unwrap() = false;
        *core::ptr::addr_of_mut!(READY).as_mut().unwrap() = true;
        let iss = core::ptr::addr_of_mut!(ISS).as_mut().unwrap();
        *iss = iss.wrapping_add(0x2000);
    }
    let mut wire = match net::the_wire() {
        Some(wire) => wire,
        None => {
            post_line(board, b"ether: no wire on the bus");
            return;
        }
    };
    let neighbor_mac = match resolve(&mut wire, &NEIGHBOR_IP) {
        Some(mac) => mac,
        None => {
            post_line(board, b"ether: the neighbor never answered the roll call");
            return;
        }
    };
    post_line(board, b"ether: the roll call is answered");
    // one datagram, echoed home
    unsafe {
        *core::ptr::addr_of_mut!(GOT_UDP).as_mut().unwrap() = None;
        *core::ptr::addr_of_mut!(WANT_UDP).as_mut().unwrap() =
            Some((NEIGHBOR_IP, ECHO_PORT, Vec::from(&b"necrosis"[..])));
    }
    udp_send(&mut wire, &NEIGHBOR_IP, ECHO_PORT, ERRAND_PORT, b"necrosis");
    let mut spins = 0u32;
    let echoed = wait_steps(&mut spins, || {
        poll_once();
        unsafe { core::ptr::addr_of!(GOT_UDP).as_ref().unwrap().is_some() }
    });
    if echoed {
        post_line(board, b"ether: the echo came home, necrosis");
    } else {
        post_line(board, b"ether: the echo was lost on the wire");
    }
    post_line(board, b"ether: the errand dials the neighbor");
    // the neighbor's gravekeeper: a 9P session over the wire
    unsafe {
        let iss = *core::ptr::addr_of!(ISS);
        *core::ptr::addr_of_mut!(TCP).as_mut().unwrap() = Some(Tcp {
            state: TCPS_SYN_SENT,
            lport: ERRAND_PORT + 1,
            rport: P9_PORT,
            peer_ip: NEIGHBOR_IP,
            peer_mac: neighbor_mac,
            snd_nxt: iss,
            rcv_nxt: 0,
            rx: Vec::new(),
        });
        let slot = core::ptr::addr_of_mut!(TCP).as_mut().unwrap();
        let t = slot.as_mut().unwrap();
        let snapshot = t.clone_for_seg();
        tcp_seg(&snapshot, &mut wire, TH_SYN, &[]);
        t.snd_nxt = t.snd_nxt.wrapping_add(1);
    }
    let mut spins = 0u32;
    let opened = wait_steps(&mut spins, || {
        poll_once();
        unsafe {
            matches!(
                core::ptr::addr_of!(TCP).as_ref().unwrap().as_ref().map(|t| t.state),
                Some(TCPS_ESTABLISHED)
            )
        }
    });
    if !opened {
        post_line(board, b"ether: the neighbor's door never opened");
        unsafe {
            *core::ptr::addr_of_mut!(TCP).as_mut().unwrap() = None;
        }
        return;
    }
    post_line(board, b"ether: the neighbor's door opened");
    // Version
    let version = encode_tagged(
        9000,
        &Message::Version {
            msize: seance::transport::SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
    );
    if !tcp_send(&mut wire, &version) {
        post_line(board, b"ether: the errand stumbled at hello");
        return;
    }
    let mut spins = 0u32;
    let hello = wait_steps(&mut spins, || {
        poll_once();
        stream_peek()
    });
    if !hello {
        post_line(board, b"ether: the errand stumbled at hello");
        return;
    }
    let frame = stream_frame().unwrap();
    match decode_reply_tagged(&frame) {
        Some((_, Message::Version { version, .. })) if version.as_str() == VERSION_9P => {
            post_line(board, b"ether: the neighbor's gravekeeper answers 9P2000");
        }
        _ => {
            post_line(board, b"ether: the neighbor did not speak 9P2000");
            return;
        }
    }
    // Attach
    let attach = encode_tagged(
        9001,
        &Message::Attach {
            fid: 5000,
            afid: 0,
            uname: String::from("necromancer"),
            aname: String::from("graveyard"),
        },
    );
    let reply = roundtrip(&mut wire, &attach, 9001, b"attach");
    if reply.is_none() {
        return;
    }
    // read /net/arp through the wire: the neighbor's own table
    let walk = encode_tagged(
        9002,
        &Message::Walk {
            fid: 5000,
            newfid: 5001,
            path: vec![String::from("net"), String::from("arp")],
        },
    );
    if roundtrip(&mut wire, &walk, 9002, b"walk net/arp").is_none() {
        return;
    }
    let open = encode_tagged(
        9003,
        &Message::Open {
            fid: 5001,
            mode: 0,
        },
    );
    if roundtrip(&mut wire, &open, 9003, b"open net/arp").is_none() {
        return;
    }
    let read = encode_tagged(
        9004,
        &Message::Read {
            fid: 5001,
            offset: 0,
            count: 800,
        },
    );
    let arp_body = match roundtrip(&mut wire, &read, 9004, b"read net/arp") {
        Some((_, Message::ReadReply { data })) => data,
        Some(_) => {
            post_line(board, b"ether: the neighbor's arp came back wrong");
            return;
        }
        None => return,
    };
    let entries = arp_body.iter().filter(|b| **b == b'\n').count();
    let mut line = Vec::with_capacity(48);
    line.extend_from_slice(b"ether: the neighbor's arp, ");
    num_out(entries as u32, &mut line);
    line.extend_from_slice(b" entries");
    post_line(board, &line);
    if find_slice(&arp_body, b"10.0.3.2") {
        post_line(board, b"ether: the neighbor knows us");
    }
    // write /net/udp/echo through the wire: the neighbor rings our bell
    let walk = encode_tagged(
        9005,
        &Message::Walk {
            fid: 5000,
            newfid: 5002,
            path: vec![
                String::from("net"),
                String::from("udp"),
                String::from("echo"),
            ],
        },
    );
    if roundtrip(&mut wire, &walk, 9005, b"walk net/udp/echo").is_none() {
        return;
    }
    let open = encode_tagged(
        9006,
        &Message::Open {
            fid: 5002,
            mode: 1,
        },
    );
    if roundtrip(&mut wire, &open, 9006, b"open net/udp/echo").is_none() {
        return;
    }
    let write = encode_tagged(
        9007,
        &Message::Write {
            fid: 5002,
            offset: 0,
            data: Vec::from(&b"10.0.3.2 9 hello stranger"[..]),
        },
    );
    if roundtrip(&mut wire, &write, 9007, b"write net/udp/echo").is_none() {
        return;
    }
    // the neighbor's epitaph, read through the wire
    let walk = encode_tagged(
        9008,
        &Message::Walk {
            fid: 5000,
            newfid: 5003,
            path: vec![String::from("epitaph")],
        },
    );
    if roundtrip(&mut wire, &walk, 9008, b"walk epitaph").is_none() {
        return;
    }
    let open = encode_tagged(
        9009,
        &Message::Open {
            fid: 5003,
            mode: 0,
        },
    );
    if roundtrip(&mut wire, &open, 9009, b"open epitaph").is_none() {
        return;
    }
    let read = encode_tagged(
        9010,
        &Message::Read {
            fid: 5003,
            offset: 0,
            count: 400,
        },
    );
    match roundtrip(&mut wire, &read, 9010, b"read epitaph") {
        Some((_, Message::ReadReply { data })) => {
            let mut line = Vec::with_capacity(48);
            line.extend_from_slice(b"ether: the neighbor's epitaph, ");
            num_out(data.len() as u32, &mut line);
            line.extend_from_slice(b" bytes");
            post_line(board, &line);
        }
        Some(_) => {
            post_line(board, b"ether: the neighbor's epitaph came back wrong");
            return;
        }
        None => return,
    }
    let clunk = encode_tagged(9011, &Message::Clunk { fid: 5001 });
    if roundtrip(&mut wire, &clunk, 9011, b"clunk").is_none() {
        return;
    }
    // hang up, politely
    tcp_close(&mut wire);
    let mut spins = 0u32;
    let closed = wait_steps(&mut spins, || {
        poll_once();
        unsafe { core::ptr::addr_of!(TCP).as_ref().unwrap().is_none() }
    });
    if closed {
        post_line(board, b"ether: the errand is done");
    } else {
        post_line(board, b"ether: the errand hung up into silence");
    }
}

// roundtrip(): one 9P question over the wire, one answer back
fn roundtrip(
    wire: &mut Wire,
    ask: &[u8],
    tag: u16,
    step: &[u8],
) -> Option<(u16, Message)> {
    if !tcp_send(wire, ask) {
        return None;
    }
    let mut spins = 0u32;
    if !wait_steps(&mut spins, || {
        poll_once();
        stream_peek()
    }) {
        return None;
    }
    let frame = stream_frame().unwrap();
    match decode_reply_tagged(&frame) {
        Some((t, msg)) if t == tag => Some((t, msg)),
        _ => None,
    }
}

fn find_slice(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

// --- the tick: the door side's breaths --------------------------------

// tick(): one breath of the ether, called every pass of the driver's
// loop. The board discipline is one writer per ring, always: the
// gravekeeper writes every ask on req, the driver writes every answer
// on rsp — a knock when a stranger's frame lands, the answer to
// whatever the gravekeeper asked last. Nobody steals anybody's mail.
pub(crate) fn tick(eboard: &Board, board: &Board) {
    poll_once();
    unsafe {
        if let Some(line) = STRAY_LINE.take() {
            post_line(board, &line);
        }
        if let Some(line) = STRANGER_LINE.take() {
            post_line(board, &line);
        }
    }
    // a stranger's frame landed: knock, and hold it for the pull
    unsafe {
        let q_empty = core::ptr::addr_of!(STRANGER_Q).as_ref().unwrap().is_none();
        if q_empty {
            if let Some(frame) = stream_frame() {
                *core::ptr::addr_of_mut!(STRANGER_Q).as_mut().unwrap() = Some(frame);
                let knock = Vec::from(&[0u8, 0, 0, 0][..]); // op 0: not a verb, a knock
                while !eboard.post(&eboard.rsp, &knock) {
                    yield_breath();
                }
                post_line(board, b"ether: a knock for the gravekeeper");
            }
        }
    }
    // the gravekeeper's asks, answered one at a time
    let mut ask = Vec::new();
    if eboard.read(&eboard.req, &mut ask) && !ask.is_empty() {
        {
            let hex = b"0123456789abcdef";
            let mut line = Vec::from(&b"ether: an ask landed, op 0x"[..]);
            line.push(hex[(ask[0] >> 4) as usize]);
            line.push(hex[(ask[0] & 0xf) as usize]);
            line.extend_from_slice(b", ");
            num_out(ask.len() as u32, &mut line);
            line.extend_from_slice(b" bytes");
            post_line(board, &line);
        }
        if let Some(frame) = decode_venti(&ask) {
            if frame.op == EV_NOTE {
                // the gravekeeper's whisper, said through the driver's mouth
                post_line(board, &frame.data);
                return;
            }
            let zero = [0u8; 20];
            let out = match frame.op {
                EV_SERVE9P => {
                    let taken = unsafe {
                        core::ptr::addr_of_mut!(STRANGER_Q)
                            .as_mut()
                            .unwrap()
                            .take()
                    };
                    let body = taken.unwrap_or_default();
                    if body.is_empty() {
                        post_line(board, b"ether: the gravekeeper found the door empty");
                    } else {
                        post_line(board, b"ether: the gravekeeper took the frame");
                    }
                    encode_venti(EV_SERVE9P | REPLY_FLAG, 0, &zero, &body)
                }
                EV_PUT9P => {
                    // the gravekeeper's answer rides to the stranger; no
                    // reply comes back, the wire is one way here
                    if let Some(mut wire) = net::the_wire() {
                        if !tcp_send(&mut wire, &frame.data) {
                            post_line(board, b"ether: the answer found no open line");
                        } else {
                            post_line(board, b"ether: the answer went down the wire");
                        }
                    }
                    return;
                }
                EV_ARP => {
                    let mut text = Vec::new();
                    unsafe {
                        let n = *core::ptr::addr_of!(ARP_N);
                        for i in 0..n {
                            ip_text(&ARP_IP[i], &mut text);
                            text.push(b' ');
                            let mut mac_text = [0u8; 17];
                            net::mac_text(&ARP_MAC[i], &mut mac_text);
                            text.extend_from_slice(&mac_text);
                            text.push(b'\n');
                        }
                    }
                    encode_venti(EV_ARP | REPLY_FLAG, 0, &zero, &text)
                }
                EV_UDP_ECHO => {
                    let ip = [frame.score[0], frame.score[1], frame.score[2], frame.score[3]];
                    let port = ((frame.score[4] as u16) << 8) | frame.score[5] as u16;
                    if let Some(mut wire) = net::the_wire() {
                        udp_send(&mut wire, &ip, port, ERRAND_PORT + 2, &frame.data);
                    }
                    encode_venti(EV_UDP_ECHO | REPLY_FLAG, 0, &zero, &[])
                }
                _ => encode_venti(VR_FAIL | REPLY_FLAG, 0, &zero, b"no such errand"),
            };
            while !eboard.post(&eboard.rsp, &out) {
                yield_breath();
            }
        }
    }
}
