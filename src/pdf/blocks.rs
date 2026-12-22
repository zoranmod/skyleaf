//! A file read through a few blocks kept in memory. PDFium asks for small pieces (often 512
//! bytes); each would otherwise be a read of its own, slow from a network drive and, in the
//! Explorer worker, a call into the Shell's process. Shared with that worker.

const BLOCK: u64 = 64 * 1024;
const BLOCKS: usize = 32;

#[derive(Default)]
pub struct Blocks {
    /// Most recently used last.
    kept: Vec<(u64, Vec<u8>)>,
}

impl Blocks {
    /// Fills `out` from `pos` of a file `len` bytes long. `fetch` reads a whole piece at a
    /// position and says whether it did.
    pub fn read(&mut self, len: u64, pos: u64, out: &mut [u8], mut fetch: impl FnMut(u64, &mut [u8]) -> bool) -> bool {
        let Some(end) = pos.checked_add(out.len() as u64).filter(|&end| end <= len) else { return false };
        // Images and fonts arrive in one large request: read those straight.
        if out.len() as u64 >= 4 * BLOCK {
            return fetch(pos, out);
        }
        let mut at = pos;
        while at < end {
            let index = at / BLOCK;
            let Some(block) = self.block(len, index, &mut fetch) else { return false };
            let offset = (at - index * BLOCK) as usize;
            let n = (block.len() - offset).min((end - at) as usize);
            let from = (at - pos) as usize;
            out[from..from + n].copy_from_slice(&block[offset..offset + n]);
            at += n as u64;
        }
        true
    }

    fn block(&mut self, len: u64, index: u64, fetch: &mut impl FnMut(u64, &mut [u8]) -> bool) -> Option<&[u8]> {
        if let Some(i) = self.kept.iter().position(|(k, _)| *k == index) {
            let hit = self.kept.remove(i);
            self.kept.push(hit);
        } else {
            let start = index * BLOCK;
            let size = (len - start).min(BLOCK) as usize;
            let mut data = Vec::new();
            data.try_reserve_exact(size).ok()?;
            data.resize(size, 0);
            if !fetch(start, &mut data) { return None; }
            if self.kept.len() == BLOCKS {
                self.kept.remove(0);
            }
            self.kept.push((index, data));
        }
        self.kept.last().map(|(_, b)| b.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_return_the_same_bytes_as_the_file() {
        // Not a multiple of the block size, so the last block is short.
        let data: Vec<u8> = (0..BLOCK as usize * 40 + 777).map(|i| (i * 31 % 251) as u8).collect();
        let file = |pos: u64, out: &mut [u8]| {
            out.copy_from_slice(&data[pos as usize..][..out.len()]);
            true
        };
        let len = data.len() as u64;
        let mut blocks = Blocks::default();
        let mut seed = 7u64;
        for _ in 0..2000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let pos = (seed >> 33) % len;
            let max = [512, 3 * BLOCK, 5 * BLOCK][(seed % 3) as usize];
            let mut out = vec![0; ((seed >> 7) % max).min(len - pos) as usize];
            assert!(blocks.read(len, pos, &mut out, file));
            assert_eq!(out, data[pos as usize..][..out.len()]);
            assert!(blocks.kept.len() <= BLOCKS);
        }
        assert!(!blocks.read(len, len - 1, &mut [0; 2], file));
        // A failed read is not kept.
        let mut blocks = Blocks::default();
        assert!(!blocks.read(len, 0, &mut [0; 2], |_, _| false));
        assert!(blocks.read(len, 0, &mut [0; 2], file));
    }
}
