//! `HashMap` and `HashSet` with a quick hash, for the compiler's own tables.
//! Most are keyed by the small numbers it gives things (a definition, a type,
//! a local), where the standard library's hash costs more than the lookup. It
//! resists keys picked to collide, which nobody gains by here.

use std::hash::{BuildHasherDefault, Hasher};

pub type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<QuickHasher>>;
pub type HashSet<T> = std::collections::HashSet<T, BuildHasherDefault<QuickHasher>>;

/// A multiplier whose bits are spread out: 2^64 over the golden ratio, odd.
const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;

/// Mixes each word in with one addition and one multiplication.
#[derive(Clone, Copy, Debug, Default)]
pub struct QuickHasher {
    state: u64,
}

impl QuickHasher {
    fn add(&mut self, word: u64) {
        self.state = (self.state.rotate_left(5) ^ word).wrapping_mul(SPREAD);
    }
}

impl Hasher for QuickHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks();
        for word in words {
            self.add(u64::from_le_bytes(*word));
        }

        if !rest.is_empty() {
            let mut all = [0; 8];
            all[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(all));
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.add(u64::from(value));
    }

    fn write_u16(&mut self, value: u16) {
        self.add(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }

    fn finish(&self) -> u64 {
        // A multiplication leaves its low bits the least mixed, and a table
        // picks its slot by them.
        self.state ^ (self.state >> 32)
    }
}

/// Hashes a file's contents to a number no two different ones share, but by a
/// chance too small to meet. Nothing resists contents made to collide.
#[derive(Clone, Copy, Debug)]
pub struct Fingerprint {
    state: u128,
}

/// 2^128 over the golden ratio, odd.
const WIDE_SPREAD: u128 = 0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835;

impl Default for Fingerprint {
    /// Not zero, where adding zeros would change nothing.
    fn default() -> Self {
        Self { state: WIDE_SPREAD }
    }
}

impl Fingerprint {
    /// Adds `bytes`, and how many there are, so `ab` then `c` is not `a` then
    /// `bc`.
    pub fn add(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks();
        for word in words {
            self.mix(u64::from_le_bytes(*word));
        }

        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        self.mix(u64::from_le_bytes(last));
        self.mix(bytes.len() as u64);
    }

    /// Each step can be undone, so two states that differ stay different until
    /// a later word differs too.
    fn mix(&mut self, word: u64) {
        self.state = (self.state ^ u128::from(word)).wrapping_mul(WIDE_SPREAD);
        self.state ^= self.state >> 64;
    }

    #[must_use]
    pub fn finish(&self) -> u128 {
        self.state
    }
}

/// So that whatever can be hashed can be added.
impl Hasher for Fingerprint {
    fn write(&mut self, bytes: &[u8]) {
        self.add(bytes);
    }

    fn write_u8(&mut self, value: u8) {
        self.mix(u64::from(value));
    }

    fn write_u16(&mut self, value: u16) {
        self.mix(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }

    fn write_usize(&mut self, value: usize) {
        self.mix(value as u64);
    }

    /// Half of it: [`Fingerprint::finish`] gives the whole.
    fn finish(&self) -> u64 {
        let bytes = self.state.to_le_bytes();
        let (words, _) = bytes.as_chunks();
        u64::from_le_bytes(words[0])
    }
}

/// The [`Fingerprint`] of `bytes`.
#[must_use]
pub fn fingerprint(bytes: &[u8]) -> u128 {
    let mut whole = Fingerprint::default();
    whole.add(bytes);
    whole.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers in a row, and with a gap, meet no more often in a table's slots
    /// than chance would have them.
    #[test]
    fn numbers_in_a_row_spread_out() {
        for step in [1, 8, 1 << 20, 1 << 32] {
            let mut slots = vec![0; 1024];
            for index in 0..1024 {
                let mut hasher = QuickHasher::default();
                hasher.write_u64(index * step);
                slots[(hasher.finish() % 1024) as usize] += 1;
            }
            let most = slots.iter().max();
            assert!(most < Some(&12), "step {step}: {most:?}");
        }
    }

    /// One bit anywhere, a word more, and the same bytes cut elsewhere all count.
    #[test]
    fn a_fingerprint_sees_every_change() {
        let whole = [7; 40];
        let mut all: HashSet<u128> = HashSet::from_iter([fingerprint(&whole)]);
        for at in 0..whole.len() * 8 {
            let mut changed = whole;
            changed[at / 8] ^= 1 << (at % 8);
            assert!(all.insert(fingerprint(&changed)), "bit {at}");
        }
        for length in 0..whole.len() {
            assert!(all.insert(fingerprint(&whole[..length])), "{length} bytes");
            let mut cut = Fingerprint::default();
            cut.add(&whole[..length]);
            cut.add(&whole[length..]);
            assert!(all.insert(cut.finish()), "cut at {length}");
        }
    }

    #[test]
    fn text_of_any_length_counts_whole() {
        let hash = |text: &str| {
            let mut hasher = QuickHasher::default();
            hasher.write(text.as_bytes());
            hasher.finish()
        };
        let texts = [
            "",
            "a",
            "b",
            "abcdefgh",
            "abcdefgi",
            "abcdefgha",
            "abcdefghb",
        ];
        let all: HashSet<u64> = texts.iter().map(|text| hash(text)).collect();
        assert_eq!(all.len(), texts.len());
    }
}
