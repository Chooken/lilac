//! The memory that a tried function has: one row of bytes of our own, whose
//! addresses are numbers from [`FIRST`] on. Nothing outside of it has an address, so
//! nothing outside of it can be reached.

/// The first address, where the places of functions begin. 0 and what is close to it are nothing, and it is
/// larger than what programs count, so that a number is seldom taken for an address ([`Memory::is_there`]).
pub const FIRST: u64 = 0x1000_0000;

/// Something at an address that isn't there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoSuchAddress;

/// See the module.
pub struct Memory {
    bytes: Vec<u8>,
    /// For each byte, whether nobody knows what is in it. Empty until something isn't known.
    unknown: Vec<bool>,
    /// The most bytes there may be.
    most: usize,
}

impl Memory {
    /// Memory that begins with `stack` bytes for places, and may grow to `most`.
    pub fn new(stack: usize, most: usize) -> Self {
        Self {
            bytes: vec![0; stack.min(most)],
            unknown: Vec::new(),
            most,
        }
    }

    /// `size` more bytes, all 0, at a multiple of `align`. `None` past the limit.
    pub fn take(&mut self, size: u64, align: u64) -> Option<u64> {
        let align = usize::try_from(align.max(1)).ok()?;
        let start = self.bytes.len().checked_next_multiple_of(align)?;
        // One at least, so that no two things have the same address.
        let end = start.checked_add(usize::try_from(size.max(1)).ok()?)?;
        if end > self.most {
            return None;
        }
        self.bytes.resize(end, 0);
        if !self.unknown.is_empty() {
            self.unknown.resize(end, false);
        }
        Some(FIRST + start as u64)
    }

    #[inline]
    fn range(&self, address: u64, size: usize) -> Result<std::ops::Range<usize>, NoSuchAddress> {
        let start = usize::try_from(address.wrapping_sub(FIRST)).map_err(|_| NoSuchAddress)?;
        let end = start.checked_add(size).ok_or(NoSuchAddress)?;
        if end > self.bytes.len() {
            return Err(NoSuchAddress);
        }
        Ok(start..end)
    }

    /// The number of `size` bytes, 8 at most, at `address`.
    #[inline]
    pub fn read(&self, address: u64, size: u8) -> Result<u64, NoSuchAddress> {
        let start = usize::try_from(address.wrapping_sub(FIRST)).map_err(|_| NoSuchAddress)?;
        let from = self.bytes.get(start..).ok_or(NoSuchAddress)?;
        Ok(match size {
            8 => u64::from_le_bytes(*from.first_chunk().ok_or(NoSuchAddress)?),
            4 => u64::from(u32::from_le_bytes(
                *from.first_chunk().ok_or(NoSuchAddress)?,
            )),
            1 => u64::from(*from.first().ok_or(NoSuchAddress)?),
            _ => u64::from(u16::from_le_bytes(
                *from.first_chunk().ok_or(NoSuchAddress)?,
            )),
        })
    }

    /// Writes the lowest `size` bytes of `value`.
    #[inline]
    pub fn write(&mut self, address: u64, size: u8, value: u64) -> Result<(), NoSuchAddress> {
        let start = usize::try_from(address.wrapping_sub(FIRST)).map_err(|_| NoSuchAddress)?;
        let into = self.bytes.get_mut(start..).ok_or(NoSuchAddress)?;
        let bytes = value.to_le_bytes();
        match size {
            8 => *into.first_chunk_mut().ok_or(NoSuchAddress)? = bytes,
            4 => {
                let [low @ .., _, _, _, _] = bytes;
                *into.first_chunk_mut().ok_or(NoSuchAddress)? = low;
            }
            1 => *into.first_mut().ok_or(NoSuchAddress)? = bytes[0],
            _ => *into.first_chunk_mut().ok_or(NoSuchAddress)? = [bytes[0], bytes[1]],
        }
        Ok(())
    }

    /// The bytes from `address` on.
    pub fn slice(&self, address: u64, size: u64) -> Result<&[u8], NoSuchAddress> {
        let size = usize::try_from(size).map_err(|_| NoSuchAddress)?;
        if size == 0 {
            return Ok(&[]);
        }
        let range = self.range(address, size)?;
        Ok(&self.bytes[range])
    }

    /// The same, to write to.
    pub fn slice_mut(&mut self, address: u64, size: u64) -> Result<&mut [u8], NoSuchAddress> {
        let size = usize::try_from(size).map_err(|_| NoSuchAddress)?;
        if size == 0 {
            return Ok(&mut []);
        }
        let range = self.range(address, size)?;
        Ok(&mut self.bytes[range])
    }

    /// Whether there is a byte at `address`.
    pub fn is_there(&self, address: u64) -> bool {
        self.range(address, 1).is_ok()
    }

    /// Copies bytes, which may overlap.
    pub fn copy(&mut self, to: u64, from: u64, size: u64) -> Result<(), NoSuchAddress> {
        let size = usize::try_from(size).map_err(|_| NoSuchAddress)?;
        if size == 0 {
            return Ok(());
        }
        let from = self.range(from, size)?;
        let to = self.range(to, size)?.start;
        self.bytes.copy_within(from.clone(), to);
        if !self.unknown.is_empty() {
            self.unknown.copy_within(from, to);
        }
        Ok(())
    }

    /// Notes whether anybody knows what is in these bytes. What isn't there is left alone.
    #[inline]
    pub fn set_unknown(&mut self, address: u64, size: u64, is_unknown: bool) {
        if is_unknown && self.unknown.is_empty() {
            self.unknown = vec![false; self.bytes.len()];
        }
        if self.unknown.is_empty() {
            return;
        }
        if size == 8 {
            // Most are so large, and one word is much quicker than eight bytes.
            let start = usize::try_from(address.wrapping_sub(FIRST)).unwrap_or(usize::MAX);
            let flags = self.unknown.get_mut(start..);
            if let Some(flags) = flags.and_then(<[bool]>::first_chunk_mut) {
                *flags = [is_unknown; 8];
            }
            return;
        }
        let range = usize::try_from(size)
            .map_err(|_| NoSuchAddress)
            .and_then(|size| self.range(address, size));
        if let Ok(range) = range {
            self.unknown[range].fill(is_unknown);
        }
    }

    /// Whether any of these bytes isn't known.
    #[inline]
    pub fn is_unknown(&self, address: u64, size: u64) -> bool {
        if self.unknown.is_empty() {
            return false;
        }
        if size == 8 {
            let start = usize::try_from(address.wrapping_sub(FIRST)).unwrap_or(usize::MAX);
            let flags = self.unknown.get(start..);
            let flags = flags.and_then(<[bool]>::first_chunk);
            return flags.is_some_and(|flags: &[bool; 8]| *flags != [false; 8]);
        }
        let range = usize::try_from(size)
            .map_err(|_| NoSuchAddress)
            .and_then(|size| self.range(address, size));
        range.is_ok_and(|range| self.unknown[range].contains(&true))
    }
}
