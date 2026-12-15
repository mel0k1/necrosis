#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use charnel::Holes;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

use seance::transport::{Board, SPAN_MSG};
use seance::{decode_request_tagged, encode_tagged, Dir, Message, Qid, VERSION_9P};

mod font;

// Graft holds the window model of a dead system. The vendored sources one
// floor down — vendor/rio/wctl.c and fsys.c — are the law this organ
// obeys: windows are files, wctl speaks the rio verbs, and every window
// keeps a cons of its own. The rectangles here are honest arithmetic AND
// pixels: the handover page carries the framebuffer's ground, and paint()
// lays every window onto it the way rio lays its own — border, title,
// paper — straight from ring 3.
const SCREEN_W: i32 = 1280;
const SCREEN_H: i32 = 800;
const BORDER: i32 = 4;
const FONT_H: i32 = 16;
const BIG: i32 = 4;
const WIN_CAP: usize = 8;
const WIN_NONE: usize = usize::MAX;
// wind.c's paper: each window keeps its own text grid, glyph cells at
// scale 1, scrolled from the bottom the way scrl.c climbs lines off.
const CELL: i32 = 8;
const GRID_COLS_MAX: usize = 56;
const GRID_ROWS_MAX: usize = 40;
const GRID_CAP: usize = GRID_COLS_MAX * GRID_ROWS_MAX;

const BOARD_ADDR: u64 = 0x3900_0000;
const HAND_ADDR: usize = 0x3A00_0000;
const GLYPH: u64 = 8;
const SCALE: u64 = 2;
const COAL: (u8, u8, u8) = (11, 11, 16);
const PAPER: (u8, u8, u8) = (232, 230, 224);
const INK: (u8, u8, u8) = (24, 22, 20);
const STEEL: (u8, u8, u8) = (172, 170, 164);
const STEEL_DIM: (u8, u8, u8) = (116, 114, 108);

struct Heap;

const POOL_LEN: usize = 65536;
static mut POOL: [u8; POOL_LEN] = [0; POOL_LEN];
static mut HOLES: Holes<96> = Holes::new();
static mut SEEDED: bool = false;

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() == 0 {
            return core::ptr::null_mut();
        }
        let holes = core::ptr::addr_of_mut!(HOLES).as_mut().unwrap();
        if !*core::ptr::addr_of_mut!(SEEDED).as_mut().unwrap() {
            holes.seed(
                core::ptr::addr_of_mut!(POOL).cast::<u8>() as u64,
                POOL_LEN as u64,
            );
            *core::ptr::addr_of_mut!(SEEDED).as_mut().unwrap() = true;
        }
        match holes.take(layout.size() as u64, layout.align() as u64) {
            Some(at) => core::ptr::addr_of_mut!(POOL).cast::<u8>().add(at as usize),
            None => core::ptr::null_mut(),
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        core::ptr::addr_of_mut!(HOLES)
            .as_mut()
            .unwrap()
            .give(ptr as u64, layout.size() as u64);
    }
}

#[global_allocator]
static HEAP: Heap = Heap;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe {
            asm!("pause", options(nomem, nostack, preserves_flags));
        }
    }
}

const FILE_NONE: u8 = 0;
const FILE_WCTL: u8 = 1;
const FILE_CONS: u8 = 2;
const FILE_WINID: u8 = 3;
const FILE_WSYS: u8 = 4;

const FID_CAP: usize = 64;
static mut FID_KEY: [u32; FID_CAP] = [0; FID_CAP];
static mut FID_KIND: [u8; FID_CAP] = [FILE_NONE; FID_CAP];
static mut FID_WIN: [usize; FID_CAP] = [WIN_NONE; FID_CAP];
const IOUNIT: u32 = (SPAN_MSG - 32) as u32;

#[derive(Clone, Copy)]
struct Win {
    id: u32,
    minx: i32,
    miny: i32,
    maxx: i32,
    maxy: i32,
    hidden: bool,
    current: bool,
    name: [u8; 8],
    name_len: usize,
    cols: usize,
    rows: usize,
    cursor: usize,
    text: [u8; GRID_CAP],
}

impl Win {
    const fn empty() -> Win {
        Win {
            id: 0,
            minx: 0,
            miny: 0,
            maxx: 0,
            maxy: 0,
            hidden: false,
            current: false,
            name: [0; 8],
            name_len: 0,
            cols: 1,
            rows: 1,
            cursor: 0,
            text: [b' '; GRID_CAP],
        }
    }
}

static mut NW: usize = 0;
static mut WINS: [Win; WIN_CAP] = [Win::empty(); WIN_CAP];
static mut NEXT_ID: u32 = 0;
static mut CASCADE: usize = 0;

fn wins() -> &'static mut [Win] {
    unsafe {
        let nw = *core::ptr::addr_of!(NW).as_ref().unwrap();
        let wins = core::ptr::addr_of_mut!(WINS).as_mut().unwrap();
        &mut wins[..nw]
    }
}

fn win_by_id(id: u32) -> Option<usize> {
    wins().iter().position(|w| w.id == id)
}

fn remember(fid: u32, kind: u8, win: usize) -> bool {
    unsafe {
        let keys = core::ptr::addr_of_mut!(FID_KEY).as_mut().unwrap();
        let kind_at = core::ptr::addr_of_mut!(FID_KIND).as_mut().unwrap();
        let win_at = core::ptr::addr_of_mut!(FID_WIN).as_mut().unwrap();
        let mut free = FID_CAP;
        for i in 0..FID_CAP {
            if keys[i] == fid && kind_at[i] != FILE_NONE {
                kind_at[i] = kind;
                win_at[i] = win;
                return true;
            }
            if kind_at[i] == FILE_NONE && free == FID_CAP {
                free = i;
            }
        }
        if free == FID_CAP {
            return false;
        }
        keys[free] = fid;
        kind_at[free] = kind;
        win_at[free] = win;
        true
    }
}

fn recall(fid: u32) -> (u8, usize) {
    unsafe {
        let keys = core::ptr::addr_of_mut!(FID_KEY).as_mut().unwrap();
        let kind_at = core::ptr::addr_of_mut!(FID_KIND).as_mut().unwrap();
        let win_at = core::ptr::addr_of_mut!(FID_WIN).as_mut().unwrap();
        for i in 0..FID_CAP {
            if keys[i] == fid && kind_at[i] != FILE_NONE {
                return (kind_at[i], win_at[i]);
            }
        }
        (FILE_NONE, WIN_NONE)
    }
}

fn forget(fid: u32) {
    unsafe {
        let keys = core::ptr::addr_of_mut!(FID_KEY).as_mut().unwrap();
        let kind_at = core::ptr::addr_of_mut!(FID_KIND).as_mut().unwrap();
        for i in 0..FID_CAP {
            if keys[i] == fid && kind_at[i] != FILE_NONE {
                kind_at[i] = FILE_NONE;
            }
        }
    }
}

// The rio arithmetic, wctl.c: a window must sit inside the screen, show
// border and title, and stay reasonable in size.
fn goodrect(minx: i32, miny: i32, maxx: i32, maxy: i32) -> bool {
    if maxx <= minx || maxy <= miny {
        return false;
    }
    let dx = maxx - minx;
    let dy = maxy - miny;
    if dx < 100 || dy < 3 * FONT_H {
        return false;
    }
    if dx >= SCREEN_W && dy >= SCREEN_H {
        return false;
    }
    if dx > BIG * SCREEN_W || dy > BIG * SCREEN_W {
        return false;
    }
    true
}

// newrect(): the cascade — each new window opens a little south-east of
// the last, ten steps and back, as wctl.c does it.
fn newrect() -> (i32, i32, i32, i32) {
    unsafe {
        let i = *core::ptr::addr_of!(CASCADE).as_ref().unwrap();
        let dx = 600.min(SCREEN_W - 2 * BORDER);
        let dy = 400.min(SCREEN_H - 2 * BORDER);
        let minx = 32 + 16 * (i as i32);
        let miny = 32 + 16 * (i as i32);
        *core::ptr::addr_of_mut!(CASCADE).as_mut().unwrap() = (i + 1) % 10;
        (minx, miny, minx + dx, miny + dy)
    }
}

// shift(): pull the rectangle back onto the screen, whole, as
// rectonscreen() does.
fn shift(minp: &mut i32, maxp: &mut i32, min: i32, max: i32) {
    if *minp < min {
        *maxp += min - *minp;
        *minp = min;
    }
    if *maxp > max {
        *minp += max - *maxp;
        *maxp = max;
    }
}

fn onscreen(minx: i32, miny: i32, maxx: i32, maxy: i32) -> (i32, i32, i32, i32) {
    let mut minx = minx;
    let mut miny = miny;
    let mut maxx = maxx;
    let mut maxy = maxy;
    shift(&mut minx, &mut maxx, 0, SCREEN_W);
    shift(&mut miny, &mut maxy, 0, SCREEN_H);
    (minx, miny, maxx, maxy)
}

// The scanner: one word at a time, tabs and spaces between, the way
// word() walks the request in wctl.c.
fn word(buf: &[u8], mut at: usize) -> Option<(usize, usize)> {
    while at < buf.len() && (buf[at] == b' ' || buf[at] == b'\t' || buf[at] == b'\n') {
        at += 1;
    }
    let start = at;
    while at < buf.len() && buf[at] != b' ' && buf[at] != b'\t' && buf[at] != b'\n' {
        at += 1;
    }
    if start == at {
        return None;
    }
    Some((start, at))
}

fn word_is(buf: &[u8], span: (usize, usize), s: &[u8]) -> bool {
    buf[span.0..span.1] == *s
}

fn word_num(buf: &[u8], span: (usize, usize)) -> Option<i32> {
    let mut v: i32 = 0;
    let mut neg = false;
    let mut at = span.0;
    if at < span.1 && (buf[at] == b'-' || buf[at] == b'+') {
        neg = buf[at] == b'-';
        at += 1;
    }
    if at == span.1 {
        return None;
    }
    while at < span.1 {
        let c = buf[at];
        if !(b'0'..=b'9').contains(&c) {
            return None;
        }
        v = v * 10 + (c - b'0') as i32;
        at += 1;
    }
    Some(if neg { -v } else { v })
}

// window_new(): raise a window. The newest one is the current one, as
// wcurrent() makes it in rio.
fn window_new(minx: i32, miny: i32, maxx: i32, maxy: i32, hidden: bool) -> Result<(), &'static str> {
    let (minx, miny, maxx, maxy) = onscreen(minx, miny, maxx, maxy);
    if !goodrect(minx, miny, maxx, maxy) {
        return Err("bad rectangle in wctl request");
    }
    unsafe {
        let nw = *core::ptr::addr_of!(NW).as_ref().unwrap();
        if nw >= WIN_CAP {
            return Err("the screen is full of windows");
        }
        let id = *core::ptr::addr_of!(NEXT_ID).as_ref().unwrap() + 1;
        *core::ptr::addr_of_mut!(NEXT_ID).as_mut().unwrap() = id;
        let wins = core::ptr::addr_of_mut!(WINS).as_mut().unwrap();
        let w = &mut wins[nw];
        w.id = id;
        w.minx = minx;
        w.miny = miny;
        w.maxx = maxx;
        w.maxy = maxy;
        w.hidden = hidden;
        w.current = true;
        w.name[..2].copy_from_slice(b"rc");
        w.name_len = 2;
        fit_grid(w);
        grid_clear(w);
        for other in wins[..nw].iter_mut() {
            other.current = false;
        }
        *core::ptr::addr_of_mut!(NW).as_mut().unwrap() = nw + 1;
    }
    Ok(())
}

fn window_delete(id: u32) -> Result<(), &'static str> {
    unsafe {
        let nw = *core::ptr::addr_of!(NW).as_ref().unwrap();
        let wins = core::ptr::addr_of_mut!(WINS).as_mut().unwrap();
        let mut hit = WIN_NONE;
        for i in 0..nw {
            if wins[i].id == id {
                hit = i;
                break;
            }
        }
        if hit == WIN_NONE {
            return Err("no such window id");
        }
        for i in hit..nw - 1 {
            wins[i] = wins[i + 1];
        }
        wins[nw - 1] = Win::empty();
        *core::ptr::addr_of_mut!(NW).as_mut().unwrap() = nw - 1;
        // the list may have lost its current window: the newest one takes
        // the light, the way rio re-tops when a window dies
        let nw = *core::ptr::addr_of!(NW).as_ref().unwrap();
        if nw > 0 && !wins[..nw].iter().any(|w| w.current) {
            wins[nw - 1].current = true;
        }
    }
    Ok(())
}

// wctl_write(): the rio verbs, one line of wctl text. The parse follows
// parsewctl(): the verb first, then the parameters, the rectangle either
// absolute (-r), relative (-dx -dy -minx...) or the cascade default.
// A verb aimed at a window either names it with -id or borrows the one
// the fid holds, as writewctl() does with x->f->w.
fn wctl_write(buf: &[u8], fid: u32) -> Result<usize, &'static str> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(span) = word(buf, at) {
        spans.push(span);
        at = span.1;
    }
    if spans.is_empty() {
        return Err("unrecognized wctl command");
    }
    let verb = &buf[spans[0].0..spans[0].1];
    let mut minx = 0;
    let mut miny = 0;
    let mut maxx = 0;
    let mut maxy = 0;
    let mut dx = 0;
    let mut dy = 0;
    let mut rect_set = false;
    let mut hidden = false;
    let mut target: u32 = 0;
    let mut have_target = false;
    let mut i = 1;
    while i < spans.len() {
        let p = spans[i];
        if word_is(buf, p, b"-r") {
            let mut got = [0i32; 4];
            for k in 0..4 {
                i += 1;
                if i >= spans.len() {
                    return Err("missing or bad wctl parameter");
                }
                match word_num(buf, spans[i]) {
                    Some(v) => got[k] = v,
                    None => return Err("missing or bad wctl parameter"),
                }
            }
            minx = got[0];
            miny = got[1];
            maxx = got[2];
            maxy = got[3];
            rect_set = true;
        } else if word_is(buf, p, b"-dx") {
            i += 1;
            if i >= spans.len() {
                return Err("missing or bad wctl parameter");
            }
            dx = word_num(buf, spans[i]).ok_or("missing or bad wctl parameter")?;
        } else if word_is(buf, p, b"-dy") {
            i += 1;
            if i >= spans.len() {
                return Err("missing or bad wctl parameter");
            }
            dy = word_num(buf, spans[i]).ok_or("missing or bad wctl parameter")?;
        } else if word_is(buf, p, b"-hide") {
            hidden = true;
        } else if word_is(buf, p, b"-id") {
            i += 1;
            if i >= spans.len() {
                return Err("missing or bad wctl parameter");
            }
            target = word_num(buf, spans[i]).ok_or("no such window id")? as u32;
            have_target = true;
        } else if word_is(buf, p, b"-pid") {
            i += 1;
        } else {
            return Err("unrecognized wctl parameter");
        }
        i += 1;
    }
    if have_target && win_by_id(target).is_none() {
        return Err("no such window id");
    }
    if verb == b"new" {
        let (nminx, nminy, nmaxx, nmaxy) = if rect_set {
            (minx, miny, maxx, maxy)
        } else {
            let (a, b, c, d) = newrect();
            (a, b, if dx > 0 { a + dx } else { c }, if dy > 0 { b + dy } else { d })
        };
        window_new(nminx, nminy, nmaxx, nmaxy, hidden)?;
        return Ok(buf.len());
    }
    let (_kind, held) = recall(fid);
    let idx = if have_target {
        win_by_id(target).unwrap_or(WIN_NONE)
    } else if held != WIN_NONE && win_by_id_exists(held) {
        held
    } else {
        return Err("no such window id");
    };
    if idx == WIN_NONE || idx >= wins().len() {
        return Err("no such window id");
    }
    if verb == b"delete" {
        window_delete(wins()[idx].id)?;
        return Ok(buf.len());
    }
    if verb == b"current" {
        for (k, w) in wins().iter_mut().enumerate() {
            w.current = k == idx;
        }
        return Ok(buf.len());
    }
    if verb == b"hide" {
        if wins()[idx].hidden {
            return Err("window already hidden");
        }
        wins()[idx].hidden = true;
        return Ok(buf.len());
    }
    if verb == b"unhide" {
        if !wins()[idx].hidden {
            return Err("window not hidden");
        }
        wins()[idx].hidden = false;
        return Ok(buf.len());
    }
    if verb == b"move" || verb == b"resize" {
        let (w0, w1, w2, w3) = {
            let w = &wins()[idx];
            (w.minx, w.miny, w.maxx, w.maxy)
        };
        let (nminx, nminy, nmaxx, nmaxy) = if verb == b"move" {
            let (atx, aty) = if rect_set { (minx, miny) } else { (w0, w1) };
            (atx, aty, atx + (w2 - w0), aty + (w3 - w1))
        } else {
            let keep = if rect_set { (minx, miny) } else { (w0, w1) };
            let new_dx = if dx > 0 { dx } else { w2 - w0 };
            let new_dy = if dy > 0 { dy } else { w3 - w1 };
            (keep.0, keep.1, keep.0 + new_dx, keep.1 + new_dy)
        };
        let (nminx, nminy, nmaxx, nmaxy) = onscreen(nminx, nminy, nmaxx, nmaxy);
        if !goodrect(nminx, nminy, nmaxx, nmaxy) {
            return Err("bad rectangle in wctl request");
        }
        let w = &mut wins()[idx];
        w.minx = nminx;
        w.miny = nminy;
        w.maxx = nmaxx;
        w.maxy = nmaxy;
        // the paper follows the frame: a move keeps the words, a resize
        // refits the grid and lays a fresh sheet
        let (old_cols, old_rows) = (w.cols, w.rows);
        fit_grid(w);
        if w.cols != old_cols || w.rows != old_rows {
            grid_clear(w);
        }
        return Ok(buf.len());
    }
    if verb == b"scroll" || verb == b"noscroll" || verb == b"top" || verb == b"bottom" || verb == b"set" {
        return Ok(buf.len());
    }
    Err("unrecognized wctl command")
}

fn win_by_id_exists(idx: usize) -> bool {
    idx < wins().len()
}

// cons_write(): a window's cons takes the bytes like a console does —
// printable glyphs land on the paper cell by cell, a newline opens the
// next row, and when the cursor walks past the bottom scrl() climbs the
// paper one row and the oldest line is gone.
fn cons_write(win: usize, data: &[u8]) -> usize {
    let wins = wins();
    if win >= wins.len() {
        return 0;
    }
    let w = &mut wins[win];
    for &b in data {
        if b == b'\n' {
            let row = w.cursor / w.cols + 1;
            if row >= w.rows {
                scrl(w);
            } else {
                w.cursor = row * w.cols;
            }
        } else if (32..127).contains(&b) {
            if w.cursor >= w.cols * w.rows {
                scrl(w);
            }
            w.text[w.cursor] = b;
            w.cursor += 1;
        }
    }
    data.len()
}

// scrl(): the scrl.c move — every row slides one up, the last row is
// wiped clean, the cursor waits at its start.
fn scrl(w: &mut Win) {
    w.text.copy_within(w.cols..w.cols * w.rows, 0);
    let last = (w.rows - 1) * w.cols;
    w.text[last..last + w.cols].fill(b' ');
    w.cursor = last;
}

// fit_grid(): the paper follows the frame — glyph cells at scale 1
// across the interior, under the title bar.
fn fit_grid(w: &mut Win) {
    let inner_w = ((w.maxx - w.minx) - 2 * BORDER) as usize;
    let inner_h = ((w.maxy - w.miny) - 2 * BORDER - FONT_H) as usize;
    w.cols = (inner_w / CELL as usize).min(GRID_COLS_MAX);
    w.rows = (inner_h / CELL as usize).min(GRID_ROWS_MAX);
    if w.cols == 0 {
        w.cols = 1;
    }
    if w.rows == 0 {
        w.rows = 1;
    }
}

fn grid_clear(w: &mut Win) {
    w.text.fill(b' ');
    w.cursor = 0;
}

fn wctl_text() -> Vec<u8> {
    let mut out = Vec::new();
    for w in wins().iter() {
        push_num(&mut out, w.id as u32);
        out.push(b' ');
        push_num(&mut out, w.hidden as u32);
        out.push(b' ');
        push_num(&mut out, (!w.hidden) as u32);
        out.push(b' ');
        push_num(&mut out, w.current as u32);
        out.push(b' ');
        push_num(&mut out, w.minx as u32);
        out.push(b' ');
        push_num(&mut out, w.miny as u32);
        out.push(b' ');
        push_num(&mut out, w.maxx as u32);
        out.push(b' ');
        push_num(&mut out, w.maxy as u32);
        out.push(b' ');
        out.extend_from_slice(&w.name[..w.name_len]);
        out.push(b'\n');
    }
    out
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

fn serve(msg: &Message) -> Message {
    match msg {
        Message::Version { .. } => Message::Version {
            msize: SPAN_MSG as u32,
            version: String::from(VERSION_9P),
        },
        Message::Attach { fid, .. } => Message::Attach {
            fid: *fid,
            afid: 0,
            uname: String::from("necromancer"),
            aname: String::from("rio"),
        },
        Message::Walk { fid, newfid, path } => walk(*fid, *newfid, path),
        Message::Read { fid, offset, count } => read(*fid, *offset, *count),
        Message::Write { fid, offset, data } => write(*fid, *offset, data),
        Message::Clunk { fid } => {
            forget(*fid);
            Message::Clunk { fid: *fid }
        }
        Message::Open { fid, .. } => {
            let (kind, _win) = recall(*fid);
            if kind == FILE_NONE {
                Message::Error {
                    text: String::from("open a grave before opening it"),
                }
            } else {
                Message::OpenReply {
                    qid: file_qid(kind, _win),
                    iounit: IOUNIT,
                }
            }
        }
        Message::Stat { fid } => {
            let (kind, win) = recall(*fid);
            if kind == FILE_NONE {
                Message::Error {
                    text: String::from("open a grave before reading it"),
                }
            } else {
                Message::StatReply {
                    stat: file_dir(kind, win),
                }
            }
        }
        Message::Create { .. } => Message::Error {
            text: String::from("windows are born of wctl, not of create"),
        },
        Message::Wstat { .. } => Message::Error {
            text: String::from("the tree keeps its own names"),
        },
        Message::Flush { .. } => Message::FlushReply,
        _ => Message::Error {
            text: String::from("the tree is silent"),
        },
    }
}

fn walk(fid: u32, newfid: u32, path: &[String]) -> Message {
    forget(newfid);
    if path.len() == 1 && path[0] == "wctl" {
        return open_fid(fid, newfid, FILE_WCTL, WIN_NONE);
    }
    if path.len() == 1 && path[0] == "wsys" {
        return open_fid(fid, newfid, FILE_WSYS, WIN_NONE);
    }
    if path.len() == 3 && path[0] == "wsys" {
        let id: u32 = match path[1].parse() {
            Ok(id) => id,
            Err(_) => {
                return Message::Error {
                    text: String::from("no such window"),
                }
            }
        };
        let idx = match win_by_id(id) {
            Some(idx) => idx,
            None => {
                return Message::Error {
                    text: String::from("no such window"),
                }
            }
        };
        if path[2] == "cons" {
            return open_fid(fid, newfid, FILE_CONS, idx);
        }
        if path[2] == "winid" {
            return open_fid(fid, newfid, FILE_WINID, idx);
        }
    }
    Message::Error {
        text: String::from("no such grave"),
    }
}

fn open_fid(fid: u32, newfid: u32, kind: u8, win: usize) -> Message {
    if remember(newfid, kind, win) {
        Message::Walk {
            fid,
            newfid,
            path: Vec::new(),
        }
    } else {
        Message::Error {
            text: String::from("the ledger is full"),
        }
    }
}

fn read(fid: u32, offset: u64, count: u32) -> Message {
    let (kind, win) = recall(fid);
    let source: Vec<u8> = match kind {
        FILE_WCTL => wctl_text(),
        FILE_WINID => {
            if win >= wins().len() {
                return Message::Error {
                    text: String::from("open a window before reading it"),
                };
            }
            let id = wins()[win].id;
            let mut out = Vec::new();
            push_num(&mut out, id);
            out
        }
        FILE_CONS => {
            if win >= wins().len() {
                return Message::Error {
                    text: String::from("open a window before reading it"),
                };
            }
            cons_text(win)
        }
        _ => {
            return Message::Error {
                text: String::from("open a grave before reading it"),
            }
        }
    };
    let from = (offset as usize).min(source.len());
    let upto = from.saturating_add(count as usize).min(source.len());
    Message::ReadReply {
        data: source[from..upto].to_vec(),
    }
}

// cons_text(): the cons read is the console itself: every row the paper
// holds, trailing blanks trimmed, rows joined by newlines, the empty
// paper below the last line left out
fn cons_text(win: usize) -> Vec<u8> {
    let w = &wins()[win];
    let mut out = Vec::new();
    let mut last = w.rows;
    while last > 0 {
        let row = &w.text[(last - 1) * w.cols..(last - 1) * w.cols + w.cols];
        let nonblank = row.iter().any(|c| *c != b' ');
        if nonblank {
            break;
        }
        last -= 1;
    }
    for r in 0..last {
        if r > 0 {
            out.push(b'\n');
        }
        let row = &w.text[r * w.cols..r * w.cols + w.cols];
        let mut line = row;
        while line.len() > 0 && line[line.len() - 1] == b' ' {
            line = &line[..line.len() - 1];
        }
        out.extend_from_slice(line);
    }
    out
}

fn file_qid(kind: u8, win: usize) -> Qid {
    Qid {
        typ: if kind == FILE_WSYS { 0x80 } else { 0 },
        vers: 0,
        path: if win == WIN_NONE {
            kind as u64
        } else {
            (win as u64) * 256 + kind as u64
        },
    }
}

fn file_dir(kind: u8, win: usize) -> Dir {
    let (name, mode, length) = match kind {
        FILE_WCTL => ("wctl", 0o666, wctl_text().len() as u64),
        FILE_WSYS => ("wsys", 0x8000_0000 | 0o555, 0),
        FILE_WINID => {
            let mut out = Vec::new();
            if let Some(w) = wins().get(win) {
                push_num(&mut out, w.id);
            }
            ("winid", 0o444, out.len() as u64)
        }
        _ => (
            "cons",
            0o644,
            if win < wins().len() {
                cons_text(win).len() as u64
            } else {
                0
            },
        ),
    };
    Dir {
        qid: file_qid(kind, win),
        mode,
        atime: 0,
        mtime: 0,
        length,
        name: String::from(name),
        uid: String::from("necromancer"),
        gid: String::from("rio"),
        muid: String::from("necromancer"),
    }
}

fn write(fid: u32, _offset: u64, data: &[u8]) -> Message {
    let (kind, win) = recall(fid);
    match kind {
        FILE_WCTL => match wctl_write(data, fid) {
            Ok(n) => {
                // every accepted wctl verb changes what stands on the
                // screen: rio repaints, and so does graft
                paint();
                Message::WriteReply { count: n as u32 }
            }
            Err(text) => Message::Error {
                text: String::from(text),
            },
        },
        FILE_CONS => {
            let n = cons_write(win, data);
            // words on the paper change the picture as much as a verb does
            paint();
            Message::WriteReply { count: n as u32 }
        }
        _ => Message::Error {
            text: String::from("this file does not take words"),
        },
    }
}

// The framebuffer's ground, read from the handover page marrow laid
// before the summon. All-u64 fields, offsets fixed: magic, fb address,
// pitch, width, height, rotation, then the three channel masks packed
// size<<8|shift. A zero fb means voices only.
struct GraftScreen {
    addr: *mut u8,
    pitch: u64,
    log_w: u64,
    log_h: u64,
    rotation: u64,
    red: (u8, u8),
    green: (u8, u8),
    blue: (u8, u8),
}

static mut SCREEN: Option<GraftScreen> = None;

fn wake_screen() {
    unsafe {
        let base = HAND_ADDR as *const u64;
        let magic = core::ptr::read_volatile(base);
        if magic != 0x3154_4647 {
            return;
        }
        let fb = core::ptr::read_volatile(base.add(1));
        if fb == 0 {
            return;
        }
        let pitch = core::ptr::read_volatile(base.add(2));
        let width = core::ptr::read_volatile(base.add(3));
        let height = core::ptr::read_volatile(base.add(4));
        let rotation = core::ptr::read_volatile(base.add(5));
        let red = core::ptr::read_volatile(base.add(6));
        let green = core::ptr::read_volatile(base.add(7));
        let blue = core::ptr::read_volatile(base.add(8));
        let (log_w, log_h) = match rotation {
            1 | 3 => (height, width),
            _ => (width, height),
        };
        SCREEN = Some(GraftScreen {
            addr: fb as *mut u8,
            pitch,
            log_w,
            log_h,
            rotation,
            red: (red as u8, (red >> 8) as u8),
            green: (green as u8, (green >> 8) as u8),
            blue: (blue as u8, (blue >> 8) as u8),
        });
    }
}

fn place(screen: &GraftScreen, lx: u64, ly: u64) -> (u64, u64) {
    match screen.rotation {
        1 => (screen.log_h - 1 - ly, lx),
        2 => (screen.log_w - 1 - lx, screen.log_h - 1 - ly),
        3 => (ly, screen.log_w - 1 - lx),
        _ => (lx, ly),
    }
}

fn channel(value: u8, mask: (u8, u8)) -> u32 {
    let max = ((1u32 << mask.0) - 1) as u32;
    (value as u32 * max / 255) << mask.1
}

fn poke(screen: &GraftScreen, lx: u64, ly: u64, color: (u8, u8, u8)) {
    if lx >= screen.log_w || ly >= screen.log_h {
        return;
    }
    let (x, y) = place(screen, lx, ly);
    if x >= screen.log_w || y >= screen.log_h {
        return;
    }
    let pixel = channel(color.0, screen.red)
        | channel(color.1, screen.green)
        | channel(color.2, screen.blue);
    let offset = (y * screen.pitch + x * 4) as usize;
    unsafe {
        (screen.addr.add(offset) as *mut u32).write_volatile(pixel);
    }
}

// glyph(): the TempleOS font, public domain, one u64 per glyph, eight
// rows packed from the low byte up, bit 0 the leftmost pixel. The scale
// is the caller's word: the console writes at 2, the window paper at 1.
fn glyph(screen: &GraftScreen, ch: u8, px: u64, py: u64, color: (u8, u8, u8), scale: u64) {
    let rows = font::rows(ch);
    let mut gy = 0;
    while gy < 8 {
        let bits = rows[gy as usize];
        let mut gx = 0;
        while gx < 8 {
            if bits & (1 << gx) != 0 {
                let mut dy = 0;
                while dy < scale {
                    let mut dx = 0;
                    while dx < scale {
                        poke(screen, px + gx * scale + dx, py + gy * scale + dy, color);
                        dx += 1;
                    }
                    dy += 1;
                }
            }
            gx += 1;
        }
        gy += 1;
    }
}

fn label(screen: &GraftScreen, text: &[u8], px: u64, py: u64, color: (u8, u8, u8)) {
    let mut at = 0;
    for &ch in text {
        glyph(screen, ch, px + at, py, color, SCALE);
        at += GLYPH * SCALE;
    }
}

fn hline(screen: &GraftScreen, x0: u64, x1: u64, y: u64, color: (u8, u8, u8)) {
    let mut x = x0;
    while x < x1 {
        poke(screen, x, y, color);
        x += 1;
    }
}

fn vline(screen: &GraftScreen, x: u64, y0: u64, y1: u64, color: (u8, u8, u8)) {
    let mut y = y0;
    while y < y1 {
        poke(screen, x, y, color);
        y += 1;
    }
}

// paint(): the rio way — the painter owns the screen. Every repaint
// washes the ground and lays every window the table holds, border ink,
// title steel, paper inside, the label the rio way; the current one
// wears the brighter bar. A window that died leaves no ghost.
fn paint() {
    let screen = unsafe {
        match (*core::ptr::addr_of!(SCREEN)).as_ref() {
            Some(screen) => screen,
            None => return,
        }
    };
    let mut ly = 0;
    while ly < screen.log_h {
        let mut lx = 0;
        while lx < screen.log_w {
            poke(screen, lx, ly, COAL);
            lx += 1;
        }
        ly += 1;
    }
    for w in wins().iter() {
        if w.hidden {
            continue;
        }
        let (minx, miny, maxx, maxy) = (w.minx, w.miny, w.maxx, w.maxy);
        let bar = if w.current { STEEL } else { STEEL_DIM };
        let mut y = miny;
        while y < maxy {
            let mut x = minx;
            while x < maxx {
                let in_border = x < minx + BORDER
                    || x >= maxx - BORDER
                    || y < miny + BORDER
                    || y >= maxy - BORDER;
                let in_title = y < miny + BORDER + FONT_H;
                let color = if in_border {
                    INK
                } else if in_title {
                    bar
                } else {
                    PAPER
                };
                poke(screen, x as u64, y as u64, color);
                x += 1;
            }
            y += 1;
        }
        let top = (miny + BORDER) as u64;
        hline(screen, (minx + BORDER) as u64, (maxx - BORDER) as u64, top, bar);
        hline(
            screen,
            (minx + BORDER) as u64,
            (maxx - BORDER) as u64,
            top + FONT_H as u64 - 1,
            bar,
        );
        label(screen, b"rc", (minx + BORDER + 8) as u64, top, INK);
        // wind.c's interior: the window's own text, glyph cells on the
        // paper, row by row — the cons every window keeps
        let paper_top = (miny + BORDER + FONT_H) as u64;
        let left = (minx + BORDER) as u64;
        for r in 0..w.rows {
            for c in 0..w.cols {
                let ch = w.text[r * w.cols + c];
                if ch != b' ' {
                    glyph(
                        screen,
                        ch,
                        left + c as u64 * CELL as u64,
                        paper_top + r as u64 * CELL as u64,
                        INK,
                        1,
                    );
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn _graft_entry(board_addr: usize) -> ! {
    unsafe {
        asm!(
            "mov ds, ax",
            "mov es, ax",
            in("ax") 0x23u16,
            options(nostack, preserves_flags)
        );
    }
    wake_screen();
    let board = unsafe { &*(board_addr as *const Board) };
    loop {
        let mut frame = Vec::new();
        if board.read(&board.req, &mut frame) && !frame.is_empty() {
            if let Some((tag, msg)) = decode_request_tagged(&frame) {
                let reply = serve(&msg);
                let bytes = encode_tagged(tag, &reply);
                while !board.post(&board.rsp, &bytes) {
                    unsafe {
                        asm!("int 0x80");
                    }
                }
            }
        }
        unsafe {
            asm!("int 0x80");
        }
    }
}
