use std::collections::VecDeque;

/// Output that a browser has not acknowledged yet, addressed by byte offset.
///
/// The buffer never evicts: the PTY reader stops when it is full (see `pty.rs`), so everything
/// from the last acknowledged byte onwards is always available for a resume.
#[derive(Debug, Default)]
pub struct Replay {
    bytes: VecDeque<u8>,
    start: u64,
}

impl Replay {
    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }

    /// Oldest retained offset.
    pub fn start(&self) -> u64 {
        self.start
    }

    /// Offset one past the newest byte.
    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    /// Drops everything before `offset` and returns how many bytes that freed.
    /// Returns `None`, changing nothing, if `offset` is outside the retained range.
    pub fn release(&mut self, offset: u64) -> Option<usize> {
        if offset < self.start || offset > self.end() {
            return None;
        }
        let freed = (offset - self.start) as usize;
        self.bytes.drain(..freed);
        self.start = offset;
        Some(freed)
    }

    /// Copies up to `max` bytes beginning at `offset`, which must be in range.
    pub fn read(&self, offset: u64, max: usize) -> Vec<u8> {
        debug_assert!((self.start..=self.end()).contains(&offset));
        let from = (offset - self.start) as usize;
        let to = self.bytes.len().min(from + max);
        self.bytes.range(from..to).copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn rejects_offsets_outside_the_range() {
        let mut replay = Replay::default();
        replay.push(b"hello");
        assert_eq!(replay.release(6), None);
        assert_eq!(replay.release(3), Some(3));
        assert_eq!(replay.release(2), None, "already released");
        assert_eq!(replay.release(3), Some(0));
        assert_eq!(replay.read(3, 100), b"lo");
        assert_eq!((replay.start(), replay.end()), (3, 5));
    }

    proptest! {
        /// Whatever the chunking and acknowledgements, a reader sees the exact stream.
        #[test]
        fn any_resume_point_yields_the_exact_suffix(
            chunks in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..40), 0..20),
            cut in 0.0f64..=1.0,
            step in 1usize..17,
        ) {
            let all: Vec<u8> = chunks.concat();
            let mut replay = Replay::default();
            for chunk in &chunks { replay.push(chunk); }
            let from = (all.len() as f64 * cut) as u64;
            prop_assert_eq!(replay.release(from), Some(from as usize));
            let (mut at, mut seen) = (from, Vec::new());
            while at < replay.end() {
                let part = replay.read(at, step);
                at += part.len() as u64;
                seen.extend(part);
            }
            prop_assert_eq!(&seen[..], &all[from as usize..]);
        }
    }
}
