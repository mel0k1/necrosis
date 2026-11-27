#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

pub const VERSION_9P: &str = "9P2000";

const T_VERSION: u8 = 100;
const T_ATTACH: u8 = 104;
const T_WALK: u8 = 110;
const T_READ: u8 = 116;
const T_WRITE: u8 = 118;
const T_CLUNK: u8 = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Version {
        msize: u32,
        version: String,
    },
    Attach {
        fid: u32,
        afid: u32,
        uname: String,
        aname: String,
    },
    Walk {
        fid: u32,
        newfid: u32,
        path: Vec<String>,
    },
    Read {
        fid: u32,
        offset: u64,
        count: u32,
    },
    Write {
        fid: u32,
        offset: u64,
        data: Vec<u8>,
    },
    Clunk {
        fid: u32,
    },
}

pub fn encode(msg: &Message) -> Vec<u8> {
    let mut out = Vec::new();
    match msg {
        Message::Version { msize, version } => {
            put_u8(&mut out, T_VERSION);
            put_u32(&mut out, *msize);
            put_str(&mut out, version);
        }
        Message::Attach {
            fid,
            afid,
            uname,
            aname,
        } => {
            put_u8(&mut out, T_ATTACH);
            put_u32(&mut out, *fid);
            put_u32(&mut out, *afid);
            put_str(&mut out, uname);
            put_str(&mut out, aname);
        }
        Message::Walk { fid, newfid, path } => {
            put_u8(&mut out, T_WALK);
            put_u32(&mut out, *fid);
            put_u32(&mut out, *newfid);
            put_u16(&mut out, path.len() as u16);
            for name in path {
                put_str(&mut out, name);
            }
        }
        Message::Read { fid, offset, count } => {
            put_u8(&mut out, T_READ);
            put_u32(&mut out, *fid);
            put_u64(&mut out, *offset);
            put_u32(&mut out, *count);
        }
        Message::Write { fid, offset, data } => {
            put_u8(&mut out, T_WRITE);
            put_u32(&mut out, *fid);
            put_u64(&mut out, *offset);
            put_u32(&mut out, data.len() as u32);
            out.extend_from_slice(data);
        }
        Message::Clunk { fid } => {
            put_u8(&mut out, T_CLUNK);
            put_u32(&mut out, *fid);
        }
    }
    out
}

pub fn decode(data: &[u8]) -> Option<Message> {
    let mut r = Reader { data, pos: 0 };
    let msg = match r.u8()? {
        T_VERSION => Message::Version {
            msize: r.u32()?,
            version: r.str()?,
        },
        T_ATTACH => Message::Attach {
            fid: r.u32()?,
            afid: r.u32()?,
            uname: r.str()?,
            aname: r.str()?,
        },
        T_WALK => {
            let fid = r.u32()?;
            let newfid = r.u32()?;
            let count = r.u16()? as usize;
            let mut path = Vec::new();
            for _ in 0..count {
                path.push(r.str()?);
            }
            Message::Walk { fid, newfid, path }
        }
        T_READ => Message::Read {
            fid: r.u32()?,
            offset: r.u64()?,
            count: r.u32()?,
        },
        T_WRITE => {
            let fid = r.u32()?;
            let offset = r.u64()?;
            let len = r.u32()? as usize;
            let payload = r.bytes(len)?.to_vec();
            Message::Write {
                fid,
                offset,
                data: payload,
            }
        }
        T_CLUNK => Message::Clunk { fid: r.u32()? },
        _ => return None,
    };
    if r.pos != data.len() {
        return None;
    }
    Some(msg)
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Option<u8> {
        let value = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(value)
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.bytes(2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.bytes(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Option<u64> {
        let b = self.bytes(8)?;
        Some(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let slice = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    fn str(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        let s = core::str::from_utf8(self.bytes(n)?).ok()?;
        Some(String::from(s))
    }
}

fn put_u8(buf: &mut Vec<u8>, value: u8) {
    buf.push(value);
}

fn put_u16(buf: &mut Vec<u8>, value: u16) {
    buf.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(buf: &mut Vec<u8>, value: u32) {
    buf.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(buf: &mut Vec<u8>, value: u64) {
    buf.extend_from_slice(&value.to_le_bytes());
}

fn put_str(buf: &mut Vec<u8>, s: &str) {
    put_u16(buf, s.len() as u16);
    buf.extend_from_slice(s.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(msg: Message) {
        let bytes = encode(&msg);
        assert_eq!(decode(&bytes), Some(msg));
    }

    #[test]
    fn version_roundtrip() {
        roundtrip(Message::Version {
            msize: 8192,
            version: String::from(VERSION_9P),
        });
    }

    #[test]
    fn attach_roundtrip() {
        roundtrip(Message::Attach {
            fid: 3,
            afid: 0,
            uname: String::from("necromancer"),
            aname: String::from("morgue"),
        });
    }

    #[test]
    fn walk_roundtrip() {
        roundtrip(Message::Walk {
            fid: 3,
            newfid: 4,
            path: vec![String::from("donors"), String::from("plan9")],
        });
    }

    #[test]
    fn read_roundtrip() {
        roundtrip(Message::Read {
            fid: 4,
            offset: 9,
            count: 512,
        });
    }

    #[test]
    fn write_roundtrip() {
        roundtrip(Message::Write {
            fid: 4,
            offset: 9,
            data: vec![1, 2, 3],
        });
    }

    #[test]
    fn clunk_roundtrip() {
        roundtrip(Message::Clunk { fid: 4 });
    }

    #[test]
    fn truncated_input_fails() {
        let bytes = encode(&Message::Clunk { fid: 7 });
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn unknown_type_fails() {
        assert_eq!(decode(&[255]), None);
    }
}
