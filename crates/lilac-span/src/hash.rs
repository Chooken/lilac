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
