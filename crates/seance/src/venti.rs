use alloc::vec::Vec;
use core::fmt::Write as _;

pub const VR_READ: u8 = 0x11;
pub const VR_WRITE: u8 = 0x21;
pub const VR_SYNC: u8 = 0x41;
pub const REPLY_FLAG: u8 = 0x80;
pub const VT_DATA: u8 = 0x08;

pub type Score = [u8; 20];

pub struct VentiFrame {
    pub op: u8,
    pub btype: u8,
    pub score: Score,
    pub data: Vec<u8>,
}

fn sha1_round(w: &[u32; 80], state: &mut [u32; 5]) {
    let (mut a, mut b, mut c, mut d, mut e) =
        (state[0], state[1], state[2], state[3], state[4]);
    let mut i = 0;
    while i < 80 {
        let (f, k) = if i < 20 {
            ((b & c) | ((!b) & d), 0x5A827999u32)
        } else if i < 40 {
            (b ^ c ^ d, 0x6ED9EBA1)
        } else if i < 60 {
            ((b & c) | (b & d) | (c & d), 0x8F1BBCDC)
        } else {
            (b ^ c ^ d, 0xCA62C1D6)
        };
        let tmp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(w[i]);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = tmp;
        i += 1;
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}

pub fn sha1(data: &[u8]) -> Score {
    let mut h: [u32; 5] = [
        0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0,
    ];
    let mut offset = 0usize;
    let mut block = [0u8; 64];
    while offset + 64 <= data.len() {
        block[..64].copy_from_slice(&data[offset..offset + 64]);
        absorb(&block, &mut h);
        offset += 64;
    }
    let tail = data.len() - offset;
    block = [0u8; 64];
    block[..tail].copy_from_slice(&data[offset..]);
    block[tail] = 0x80;
    if tail >= 56 {
        absorb(&block, &mut h);
        block = [0u8; 64];
    }
    let bits = (data.len() as u64).wrapping_mul(8);
    block[56..60].copy_from_slice(&((bits >> 32) as u32).to_be_bytes());
    block[60..64].copy_from_slice(&(bits as u32).to_be_bytes());
    absorb(&block, &mut h);
    let mut score = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        score[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    score
}

fn absorb(block: &[u8; 64], h: &mut [u32; 5]) {
    let mut w = [0u32; 80];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([
            block[i * 4],
            block[i * 4 + 1],
            block[i * 4 + 2],
            block[i * 4 + 3],
        ]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    sha1_round(&w, h);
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
