use alloc::vec::Vec;
use core::fmt::Write as _;

pub const VR_READ: u8 = 0x11;
pub const VR_WRITE: u8 = 0x21;
pub const VR_SYNC: u8 = 0x41;
// The sepulcher ops: the crypt behind the cache. A disk answer always
// comes from the disk itself, never from the arena, or the reset proof
// would prove nothing.
pub const VR_READ_DISK: u8 = 0x12;
pub const VR_BURY_DISK: u8 = 0x22;
pub const VR_FAIL: u8 = 0x51;
pub const REPLY_FLAG: u8 = 0x80;
pub const VT_DATA: u8 = 0x08;
// The ether verbs (1.8): errands for the wire, riding the fifth board.
// The score slot carries an address where one is needed: ip in the first
// four bytes, the port big-endian in the next two.
pub const EV_ARP: u8 = 0x61; // dump the wire's arp table; the answer is text
pub const EV_UDP_ECHO: u8 = 0x62; // send one datagram the score names
pub const EV_SERVE9P: u8 = 0x63; // "give me a stranger's 9P frame" (the answer carries it)
pub const EV_NOTE: u8 = 0x7f; // the gravekeeper's whisper, echoed to the console
pub const EV_PUT9P: u8 = 0x64; // "send this 9P frame down the wire", no answer comes

pub type Score = [u8; 20];

pub struct VentiFrame {
    pub op: u8,
    pub btype: u8,
    pub score: Score,
    pub data: Vec<u8>,
}

// The Plan 9 organ: the real compression core from libsec's sha1block.c,
// vendored verbatim and compiled by build.rs. We do what Plan 9's own sha1()
// wrapper does: pad the message here, then hand the 64-byte blocks over.
extern "C" {
    fn _sha1block(p: *const u8, len: u64, s: *mut u32);
}

pub fn sha1(data: &[u8]) -> Score {
    let bits = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bits.to_be_bytes());

    let mut h: [u32; 5] = [
        0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0,
    ];
    unsafe {
        _sha1block(padded.as_ptr(), padded.len() as u64, h.as_mut_ptr());
    }
    let mut score = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        score[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    score
}

pub fn score_hex(score: &Score) -> [u8; 40] {
    let mut out = [0u8; 40];
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, byte) in score.iter().enumerate() {
        out[i * 2] = HEX[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX[(byte & 0xF) as usize];
    }
    out
}

pub fn encode_venti(op: u8, btype: u8, score: &Score, data: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(24 + data.len());
    frame.push(op);
    frame.push(btype);
    let size = data.len() as u16;
    frame.extend_from_slice(&size.to_le_bytes());
    frame.extend_from_slice(score);
    frame.extend_from_slice(data);
    frame
}

pub fn decode_venti(frame: &[u8]) -> Option<VentiFrame> {
    if frame.len() < 24 {
        return None;
    }
    let op = frame[0];
    let btype = frame[1];
    let size = u16::from_le_bytes([frame[2], frame[3]]) as usize;
    if frame.len() < 24 + size {
        return None;
    }
    let mut score = [0u8; 20];
    score.copy_from_slice(&frame[4..24]);
    Some(VentiFrame {
        op,
        btype,
        score,
        data: frame[24..24 + size].to_vec(),
    })
}

pub struct ScoreFmt(pub Score);

impl core::fmt::Display for ScoreFmt {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let hex = score_hex(&self.0);
        for byte in hex {
            f.write_char(byte as char)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known_answers() {
        assert_eq!(sha1(b"").hex(), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            sha1(b"requiem: the corpse breathes on its own").hex(),
            "cc0e863a99ed4b023fe6df15fb2020a9179b7dd2"
        );
        assert_eq!(
            sha1(b"necrosis: requiem 0.5").hex(),
            "b0a99ea418e6e1c6584808e7824fbb58efa53236"
        );
    }

    #[test]
    fn venti_roundtrip() {
        let score = sha1(b"requiem");
        let frame = encode_venti(VR_WRITE, VT_DATA, &score, b"requiem");
        let back = decode_venti(&frame).unwrap();
        assert_eq!(back.op, VR_WRITE);
        assert_eq!(back.btype, VT_DATA);
        assert_eq!(back.score, score);
        assert_eq!(back.data, b"requiem");
    }

    trait Hex {
        fn hex(&self) -> String;
    }

    impl Hex for Score {
        fn hex(&self) -> String {
            let mut s = String::new();
            for byte in score_hex(self) {
                s.push(byte as char);
            }
            s
        }
    }
}
