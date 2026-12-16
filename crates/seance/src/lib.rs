#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod transport;
pub mod venti;

use alloc::string::String;
use alloc::vec::Vec;

pub const VERSION_9P: &str = "9P2000";

const T_ERROR: u8 = 107;
const T_VERSION: u8 = 100;
const T_ATTACH: u8 = 104;
const T_WALK: u8 = 110;
const T_FLUSH: u8 = 108;
const R_FLUSH: u8 = 109;
const T_OPEN: u8 = 112;
const R_OPEN: u8 = 113;
const T_CREATE: u8 = 114;
const R_CREATE: u8 = 115;
const T_READ: u8 = 116;
const R_READ: u8 = 117;
const T_WRITE: u8 = 118;
const R_WRITE: u8 = 119;
const T_CLUNK: u8 = 120;
const T_STAT: u8 = 124;
const R_STAT: u8 = 125;
const T_WSTAT: u8 = 126;
const R_WSTAT: u8 = 127;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Version {
        msize: u32,
        version: String,
    },
    Error {
        text: String,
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
    ReadReply {
        data: Vec<u8>,
    },
    Write {
        fid: u32,
        offset: u64,
        data: Vec<u8>,
    },
    WriteReply {
        count: u32,
    },
    Clunk {
        fid: u32,
    },
    Flush {
        oldtag: u16,
    },
    FlushReply,
    Open {
        fid: u32,
        mode: u8,
    },
    OpenReply {
        qid: Qid,
        iounit: u32,
    },
    Create {
        fid: u32,
        name: String,
        mode: u8,
        perm: u32,
    },
    CreateReply {
        qid: Qid,
        iounit: u32,
    },
    Stat {
        fid: u32,
    },
    StatReply {
        stat: Dir,
    },
    Wstat {
        fid: u32,
        stat: Dir,
    },
    WstatReply,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qid {
    pub typ: u8,
    pub vers: u32,
    pub path: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dir {
    pub qid: Qid,
    pub mode: u32,
    pub atime: u32,
    pub mtime: u32,
    pub length: u64,
    pub name: String,
    pub uid: String,
    pub gid: String,
    pub muid: String,
}

pub fn encode(msg: &Message) -> Vec<u8> {
    let mut out = Vec::new();
    match msg {
        Message::Version { msize, version } => {
            put_u8(&mut out, T_VERSION);
            put_u32(&mut out, *msize);
            put_str(&mut out, version);
        }
        Message::Error { text } => {
            put_u8(&mut out, T_ERROR);
            put_str(&mut out, text);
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
        Message::ReadReply { data } => {
            put_u8(&mut out, R_READ);
            put_u32(&mut out, data.len() as u32);
            out.extend_from_slice(data);
        }
        Message::Write { fid, offset, data } => {
            put_u8(&mut out, T_WRITE);
            put_u32(&mut out, *fid);
            put_u64(&mut out, *offset);
            put_u32(&mut out, data.len() as u32);
            out.extend_from_slice(data);
        }
        Message::WriteReply { count } => {
            put_u8(&mut out, R_WRITE);
            put_u32(&mut out, *count);
        }
        Message::Clunk { fid } => {
            put_u8(&mut out, T_CLUNK);
            put_u32(&mut out, *fid);
        }
        Message::Flush { oldtag } => {
            put_u8(&mut out, T_FLUSH);
            put_u16(&mut out, *oldtag);
        }
        Message::FlushReply => {
            put_u8(&mut out, R_FLUSH);
        }
        Message::Open { fid, mode } => {
            put_u8(&mut out, T_OPEN);
            put_u32(&mut out, *fid);
            put_u8(&mut out, *mode);
        }
        Message::OpenReply { qid, iounit } => {
            put_u8(&mut out, R_OPEN);
            put_qid(&mut out, qid);
            put_u32(&mut out, *iounit);
        }
        Message::Create {
            fid,
            name,
            mode,
            perm,
        } => {
            put_u8(&mut out, T_CREATE);
            put_u32(&mut out, *fid);
            put_str(&mut out, name);
            put_u8(&mut out, *mode);
            put_u32(&mut out, *perm);
        }
        Message::CreateReply { qid, iounit } => {
            put_u8(&mut out, R_CREATE);
            put_qid(&mut out, qid);
            put_u32(&mut out, *iounit);
        }
        Message::Stat { fid } => {
            put_u8(&mut out, T_STAT);
            put_u32(&mut out, *fid);
        }
        Message::StatReply { stat } => {
            put_u8(&mut out, R_STAT);
            put_dir(&mut out, stat);
        }
        Message::Wstat { fid, stat } => {
            put_u8(&mut out, T_WSTAT);
            put_u32(&mut out, *fid);
            put_dir(&mut out, stat);
        }
        Message::WstatReply => {
            put_u8(&mut out, R_WSTAT);
        }
    }
    out
}

pub fn decode(data: &[u8]) -> Option<Message> {
    let mut r = Reader { data, pos: 0 };
    let kind = r.u8()?;
    let msg = parse(kind, &mut r, Mode::Request)?;
    if r.pos != data.len() {
        return None;
    }
    Some(msg)
}

pub fn encode_tagged(tag: u16, msg: &Message) -> Vec<u8> {
    let body = encode(msg);
    let mut out = Vec::with_capacity(body.len() + 6);
    put_u32(&mut out, (body.len() + 6) as u32);
    out.push(body[0]);
    put_u16(&mut out, tag);
    out.extend_from_slice(&body[1..]);
    out
}

pub fn decode_tagged(data: &[u8]) -> Option<(u16, Message)> {
    let mut r = Reader { data, pos: 0 };
    if r.u32()? as usize != data.len() {
        return None;
    }
    let kind = r.u8()?;
    let tag = r.u16()?;
    let msg = parse(kind, &mut r, Mode::Request)?;
    if r.pos != data.len() {
        return None;
    }
    Some((tag, msg))
}

pub fn decode_request(data: &[u8]) -> Option<Message> {
    let mut r = Reader { data, pos: 0 };
    let kind = r.u8()?;
    let msg = parse(kind, &mut r, Mode::Request)?;
    if r.pos != data.len() {
        return None;
    }
    Some(msg)
}

pub fn decode_request_tagged(data: &[u8]) -> Option<(u16, Message)> {
    let mut r = Reader { data, pos: 0 };
    if r.u32()? as usize != data.len() {
        return None;
    }
    let kind = r.u8()?;
    let tag = r.u16()?;
    let msg = parse(kind, &mut r, Mode::Request)?;
    if r.pos != data.len() {
        return None;
    }
    Some((tag, msg))
}

pub fn decode_reply(data: &[u8]) -> Option<Message> {
    let mut r = Reader { data, pos: 0 };
    let kind = r.u8()?;
    let msg = parse(kind, &mut r, Mode::Reply)?;
    if r.pos != data.len() {
        return None;
    }
    Some(msg)
}

pub fn decode_reply_tagged(data: &[u8]) -> Option<(u16, Message)> {
    let mut r = Reader { data, pos: 0 };
    if r.u32()? as usize != data.len() {
        return None;
    }
    let kind = r.u8()?;
    let tag = r.u16()?;
    let msg = parse(kind, &mut r, Mode::Reply)?;
    if r.pos != data.len() {
        return None;
    }
    Some((tag, msg))
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Request,
    Reply,
}

fn parse(kind: u8, r: &mut Reader, mode: Mode) -> Option<Message> {
    let msg = match kind {
        T_VERSION => Message::Version {
            msize: r.u32()?,
            version: r.str()?,
        },
        T_ERROR => Message::Error { text: r.str()? },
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
        T_READ => match mode {
            Mode::Request => Message::Read {
                fid: r.u32()?,
                offset: r.u64()?,
                count: r.u32()?,
            },
            Mode::Reply => return None,
        },
        R_READ => match mode {
            Mode::Reply => {
                let n = r.u32()?;
                Message::ReadReply {
                    data: r.bytes(n as usize)?.to_vec(),
                }
            }
            Mode::Request => return None,
        },
        T_WRITE => match mode {
            Mode::Request => {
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
            Mode::Reply => return None,
        },
        R_WRITE => match mode {
            Mode::Reply => Message::WriteReply {
                count: r.u32()?,
            },
            Mode::Request => return None,
        },
        T_CLUNK => Message::Clunk { fid: r.u32()? },
        T_FLUSH => match mode {
            Mode::Request => Message::Flush { oldtag: r.u16()? },
            Mode::Reply => return None,
        },
        R_FLUSH => match mode {
            Mode::Reply => Message::FlushReply,
            Mode::Request => return None,
        },
        T_OPEN => match mode {
            Mode::Request => Message::Open {
                fid: r.u32()?,
                mode: r.u8()?,
            },
            Mode::Reply => return None,
        },
        R_OPEN => match mode {
            Mode::Reply => Message::OpenReply {
                qid: parse_qid(r)?,
                iounit: r.u32()?,
            },
            Mode::Request => return None,
        },
        T_CREATE => match mode {
            Mode::Request => {
                let fid = r.u32()?;
                let name = r.str()?;
                let open_mode = r.u8()?;
                let perm = r.u32()?;
                Message::Create {
                    fid,
                    name,
                    mode: open_mode,
                    perm,
                }
            }
            Mode::Reply => return None,
        },
        R_CREATE => match mode {
            Mode::Reply => Message::CreateReply {
                qid: parse_qid(r)?,
                iounit: r.u32()?,
            },
            Mode::Request => return None,
        },
        T_STAT => match mode {
            Mode::Request => Message::Stat { fid: r.u32()? },
            Mode::Reply => return None,
        },
        R_STAT => match mode {
            Mode::Reply => Message::StatReply {
                stat: parse_dir(r)?,
            },
            Mode::Request => return None,
        },
        T_WSTAT => match mode {
            Mode::Request => {
                let fid = r.u32()?;
                let stat = parse_dir(r)?;
                Message::Wstat { fid, stat }
            }
            Mode::Reply => return None,
        },
        R_WSTAT => match mode {
            Mode::Reply => Message::WstatReply,
            Mode::Request => return None,
        },
        _ => return None,
    };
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

fn put_qid(buf: &mut Vec<u8>, qid: &Qid) {
    put_u8(buf, qid.typ);
    put_u32(buf, qid.vers);
    put_u64(buf, qid.path);
}

fn parse_qid(r: &mut Reader) -> Option<Qid> {
    Some(Qid {
        typ: r.u8()?,
        vers: r.u32()?,
        path: r.u64()?,
    })
}

fn put_dir(buf: &mut Vec<u8>, dir: &Dir) {
    let mut body = Vec::new();
    put_u16(&mut body, 0);
    put_u32(&mut body, 0);
    put_qid(&mut body, &dir.qid);
    put_u32(&mut body, dir.mode);
    put_u32(&mut body, dir.atime);
    put_u32(&mut body, dir.mtime);
    put_u64(&mut body, dir.length);
    put_str(&mut body, &dir.name);
    put_str(&mut body, &dir.uid);
    put_str(&mut body, &dir.gid);
    put_str(&mut body, &dir.muid);
    put_u16(buf, body.len() as u16);
    buf.extend_from_slice(&body);
}

fn parse_dir(r: &mut Reader) -> Option<Dir> {
    let n = r.u16()? as usize;
    let body = r.bytes(n)?;
    let mut s = Reader { data: body, pos: 0 };
    let _typ = s.u16()?;
    let _dev = s.u32()?;
    let qid = parse_qid(&mut s)?;
    let mode = s.u32()?;
    let atime = s.u32()?;
    let mtime = s.u32()?;
    let length = s.u64()?;
    let name = s.str()?;
    let uid = s.str()?;
    let gid = s.str()?;
    let muid = s.str()?;
    if s.pos != body.len() {
        return None;
    }
    Some(Dir {
        qid,
        mode,
        atime,
        mtime,
        length,
        name,
        uid,
        gid,
        muid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(msg: Message) {
        let bytes = encode(&msg);
        assert_eq!(decode(&bytes), Some(msg));
    }

    fn tagged_roundtrip(tag: u16, msg: Message) {
        let bytes = encode_tagged(tag, &msg);
        assert_eq!(decode_tagged(&bytes), Some((tag, msg)));
    }

    #[test]
    fn version_roundtrip() {
        roundtrip(Message::Version {
            msize: 8192,
            version: String::from(VERSION_9P),
        });
    }

    #[test]
    fn error_roundtrip() {
        roundtrip(Message::Error {
            text: String::from("the grave is silent"),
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
    fn read_reply_roundtrip() {
        let bytes = encode(&Message::ReadReply {
            data: b"the corpse breathes on its own".to_vec(),
        });
        assert_eq!(
            decode_reply(&bytes),
            Some(Message::ReadReply {
                data: b"the corpse breathes on its own".to_vec()
            })
        );
    }

    #[test]
    fn request_reply_directions_are_strict() {
        let req = encode_tagged(
            5,
            &Message::Read {
                fid: 2,
                offset: 0,
                count: 200,
            },
        );
        assert_eq!(
            decode_request_tagged(&req),
            Some((
                5,
                Message::Read {
                    fid: 2,
                    offset: 0,
                    count: 200
                }
            ))
        );
        let rep = encode_tagged(5, &Message::ReadReply { data: vec![7; 12] });
        assert_eq!(
            decode_reply_tagged(&rep),
            Some((5, Message::ReadReply { data: vec![7; 12] }))
        );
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
    fn flush_roundtrip() {
        roundtrip(Message::Flush { oldtag: 9 });
    }

    fn epitaph_dir() -> Dir {
        Dir {
            qid: Qid {
                typ: 0,
                vers: 0,
                path: 1,
            },
            mode: 0o444,
            atime: 0,
            mtime: 0,
            length: 84,
            name: String::from("epitaph"),
            uid: String::from("necromancer"),
            gid: String::from("graveyard"),
            muid: String::from("necromancer"),
        }
    }

    #[test]
    fn stat_roundtrips() {
        roundtrip(Message::Stat { fid: 3 });
        roundtrip(Message::Wstat {
            fid: 3,
            stat: epitaph_dir(),
        });
    }

    #[test]
    fn open_reply_roundtrip() {
        let msg = Message::OpenReply {
            qid: Qid {
                typ: 0x80,
                vers: 3,
                path: 9,
            },
            iounit: 240,
        };
        let bytes = encode_tagged(2, &msg);
        assert_eq!(decode_reply_tagged(&bytes), Some((2, msg)));
    }

    #[test]
    fn stat_directions_are_strict() {
        let req = encode_tagged(4, &Message::Stat { fid: 2 });
        assert_eq!(
            decode_request_tagged(&req),
            Some((4, Message::Stat { fid: 2 }))
        );
        assert_eq!(decode_reply_tagged(&req), None);
        let rep = encode_tagged(4, &Message::StatReply {
            stat: epitaph_dir(),
        });
        assert_eq!(
            decode_reply_tagged(&rep),
            Some((
                4,
                Message::StatReply {
                    stat: epitaph_dir()
                }
            ))
        );
        assert_eq!(decode_request_tagged(&rep), None);
    }

    #[test]
    fn tagged_version_roundtrip() {
        tagged_roundtrip(
            7,
            Message::Version {
                msize: 448,
                version: String::from(VERSION_9P),
            },
        );
    }

    #[test]
    fn tagged_read_reply_roundtrip() {
        let msg = Message::ReadReply { data: vec![9; 200] };
        let bytes = encode_tagged(9, &msg);
        assert_eq!(decode_reply_tagged(&bytes), Some((9, msg)));
    }

    #[test]
    fn tagged_frames_carry_their_size() {
        let msg = Message::ReadReply { data: vec![3; 40] };
        let bytes = encode_tagged(6, &msg);
        let size = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        assert_eq!(size, bytes.len());
        assert_eq!(decode_reply_tagged(&bytes), Some((6, msg)));
        let mut lying = bytes.clone();
        lying[0] += 1;
        assert_eq!(decode_reply_tagged(&lying), None);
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

    #[test]
    fn board_moves_frames_both_ways() {
        let mut place = [0u8; 4096];
        let board: &mut transport::Board = unsafe { &mut *(place.as_mut_ptr() as *mut _) };
        board.init();
        assert!(board.prove());
        let frame = encode_tagged(3, &Message::Clunk { fid: 2 });
        for _ in 0..transport::SLOT_COUNT {
            assert!(board.post(&board.req, &frame));
        }
        assert!(board.post(&board.req, &frame) == false);
        let mut seen = Vec::new();
        assert!(board.read(&board.req, &mut seen));
        assert_eq!(decode_tagged(&seen), Some((3, Message::Clunk { fid: 2 })));
        while board.read(&board.req, &mut seen) {}
        assert!(board.read(&board.req, &mut seen) == false);
        let reply = encode_tagged(3, &Message::Error {
            text: String::from("hush"),
        });
        assert!(board.post(&board.rsp, &reply));
        assert!(board.read(&board.rsp, &mut seen));
        assert_eq!(
            decode_tagged(&seen),
            Some((
                3,
                Message::Error {
                    text: String::from("hush")
                }
            ))
        );
        assert!(board.read(&board.rsp, &mut seen) == false);
    }

    #[test]
    fn frames_longer_than_a_slot_travel_in_chains() {
        let mut place = [0u8; 4096];
        let board: &mut transport::Board = unsafe { &mut *(place.as_mut_ptr() as *mut _) };
        board.init();
        let mut body = Vec::new();
        for i in 0..700u32 {
            body.push((i % 251) as u8);
        }
        assert!(body.len() > transport::MAX_MSG);
        assert!(board.post(&board.req, &body));
        let mut back = Vec::new();
        assert!(board.read(&board.req, &mut back));
        assert_eq!(back, body);
        assert!(board.read(&board.req, &mut back) == false);
        let full = vec![7u8; transport::SPAN_MSG];
        assert!(board.post(&board.req, &full));
        assert!(board.post(&board.req, &full) == false);
        let mut drained = Vec::new();
        assert!(board.read(&board.req, &mut drained));
        assert_eq!(drained, full);
        assert!(board.read(&board.req, &mut drained) == false);
    }

    #[test]
    fn board_refuses_oversized_frames() {
        let mut place = [0u8; 4096];
        let board: &mut transport::Board = unsafe { &mut *(place.as_mut_ptr() as *mut _) };
        board.init();
        let big = vec![0u8; transport::SPAN_MSG + 1];
        assert!(board.post(&board.req, &big) == false);
    }
}
