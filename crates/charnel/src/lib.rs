//! The charnel house: bones laid out in order, bones given back.
//!
//! The holes follow MINIX 1, src/mm/alloc.c: an ordered list of free
//! intervals, the first one long enough wins and is carved from its
//! bottom, and every return is inserted in order and merged with the
//! neighbours it touches. MINIX 1 was released for teaching; the morgue
//! keeps it in donors.toml under [minix-1], and this file is the Rust
//! shape of that algorithm, not a line-for-line carry.
#![cfg_attr(not(test), no_std)]

pub struct Holes<const CAP: usize> {
    base: [u64; CAP],
    len: [u64; CAP],
    n: usize,
}

impl<const CAP: usize> Holes<CAP> {
    pub const fn new() -> Self {
        Holes {
            base: [0; CAP],
            len: [0; CAP],
            n: 0,
        }
    }

    pub fn seed(&mut self, base: u64, len: u64) {
        self.base[0] = base;
        self.len[0] = len;
        self.n = 1;
    }

    // take(): alloc_mem(). The first hole that fits, carved from its
    // bottom; the alignment gap stays behind as its own hole, the tail
    // beyond the ask goes back on the list.
    pub fn take(&mut self, size: u64, align: u64) -> Option<u64> {
        if size == 0 {
            return None;
        }
        for i in 0..self.n {
            let aligned = (self.base[i] + align - 1) & !(align - 1);
            let skip = aligned - self.base[i];
            if skip + size > self.len[i] {
                continue;
            }
            let at = aligned;
            let rest = self.len[i] - skip - size;
            if skip > 0 {
                self.len[i] = skip;
            } else {
                self.remove(i);
            }
            if rest > 0 {
                self.give(at + size, rest);
            }
            return Some(at);
        }
        None
    }

    // take_high(): the same first-fit scan, carved from the hole's TOP
    // instead of its bottom. MINIX alloc_mem() takes from the bottom;
    // the kernel window takes from the top because the ground just
    // under the memmap's ceiling is the only ground twenty boots have
    // proven empty. The tail below the carve stays as the hole.
    pub fn take_high(&mut self, size: u64, align: u64) -> Option<u64> {
        if size == 0 {
            return None;
        }
        for i in 0..self.n {
            let at = (self.base[i] + self.len[i] - size) & !(align - 1);
            if at < self.base[i] {
                continue;
            }
            let rest = at - self.base[i];
            if rest == 0 {
                self.remove(i);
            } else {
                self.len[i] = rest;
            }
            return Some(at);
        }
        None
    }

    // give(): free_mem(). The interval lands in order and merges with
    // the neighbour above and the neighbour below; no hole list grows
    // without a real reason.
    pub fn give(&mut self, base: u64, len: u64) -> bool {
        if len == 0 {
            return true;
        }
        if self.n >= CAP {
            return false;
        }
        let mut at = self.n;
        for i in 0..self.n {
            if self.base[i] > base {
                at = i;
                break;
            }
        }
        let mut j = self.n;
        while j > at {
            self.base[j] = self.base[j - 1];
            self.len[j] = self.len[j - 1];
            j -= 1;
        }
        self.base[at] = base;
        self.len[at] = len;
        self.n += 1;
        if at + 1 < self.n && self.base[at] + self.len[at] == self.base[at + 1] {
            self.len[at] += self.len[at + 1];
            self.remove(at + 1);
        }
        if at > 0 && self.base[at - 1] + self.len[at - 1] == self.base[at] {
            self.len[at - 1] += self.len[at];
            self.remove(at);
        }
        true
    }

    fn remove(&mut self, at: usize) {
        let mut j = at;
        while j + 1 < self.n {
            self.base[j] = self.base[j + 1];
            self.len[j] = self.len[j + 1];
            j += 1;
        }
        self.n -= 1;
    }

    pub fn total(&self) -> u64 {
        let mut free = 0;
        for i in 0..self.n {
            free += self.len[i];
        }
        free
    }

    pub fn snapshot(&self, out: &mut [(u64, u64)]) -> usize {
        let n = self.n.min(out.len());
        for i in 0..n {
            out[i] = (self.base[i], self.len[i]);
        }
        n
    }

    pub fn restore(&mut self, snap: &[(u64, u64)]) {
        self.n = 0;
        for i in 0..snap.len().min(CAP) {
            let (base, len) = snap[i];
            if len > 0 {
                self.base[self.n] = base;
                self.len[self.n] = len;
                self.n += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seed_carves_from_the_bottom() {
        let mut h = Holes::<8>::new();
        h.seed(0x1000, 0x10000);
        assert_eq!(h.take(0x1000, 0x1000), Some(0x1000));
        assert_eq!(h.take(0x1000, 0x1000), Some(0x2000));
        assert_eq!(h.total(), 0xE000);
    }

    #[test]
    fn the_return_merges_with_its_neighbours() {
        let mut h = Holes::<8>::new();
        h.seed(0x0000, 0x3000);
        let a = h.take(0x1000, 0x1000).unwrap();
        let b = h.take(0x1000, 0x1000).unwrap();
        let c = h.take(0x1000, 0x1000).unwrap();
        assert_eq!(h.total(), 0);
        assert!(h.give(a, 0x1000));
        assert!(h.give(c, 0x1000));
        assert_eq!(h.n_free(), 2);
        assert!(h.give(b, 0x1000));
        assert_eq!(h.n_free(), 1);
        assert_eq!(h.total(), 0x3000);
    }

    #[test]
    fn alignment_gaps_stay_on_the_list() {
        let mut h = Holes::<8>::new();
        h.seed(0x1001, 0x2000);
        let at = h.take(0x100, 0x1000).unwrap();
        assert_eq!(at, 0x2000);
        assert!(h.take(0xF00, 1).is_some());
        assert_eq!(h.total(), 0x1000);
    }

    #[test]
    fn the_list_refuses_to_grow_past_its_cap() {
        let mut h = Holes::<2>::new();
        assert!(h.give(0x5000, 0x1000));
        assert!(h.give(0x1000, 0x1000));
        assert!(h.give(0x3000, 0x1000) == false);
        assert_eq!(h.total(), 0x2000);
    }

    #[test]
    fn the_high_carve_descends_from_the_ceiling() {
        let mut h = Holes::<8>::new();
        h.seed(0x1000, 0x5000);
        assert_eq!(h.take_high(0x1000, 0x1000), Some(0x5000));
        assert_eq!(h.take_high(0x1000, 0x1000), Some(0x4000));
        assert_eq!(h.total(), 0x3000);
        assert!(h.give(0x5000, 0x1000));
        assert_eq!(h.take_high(0x1000, 0x1000), Some(0x3000));
    }

    #[test]
    fn the_crypt_carries_the_holes() {
        let mut h = Holes::<4>::new();
        h.seed(0x0000, 0x5000);
        h.take(0x1000, 0x1000);
        h.take(0x800, 0x1000);
        let mut snap = [(0u64, 0u64); 4];
        let n = h.snapshot(&mut snap);
        let mut back = Holes::<4>::new();
        back.restore(&snap[..n]);
        assert_eq!(back.total(), h.total());
        assert_eq!(back.take(0x1000, 0x1000), h.take(0x1000, 0x1000));
    }

    impl<const CAP: usize> Holes<CAP> {
        fn n_free(&self) -> usize {
            self.n
        }
    }
}
