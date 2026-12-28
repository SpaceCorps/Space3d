use super::tables::Word;
use std::ops::Range;

type Key = (u32, u64, u32);

#[derive(Default)]
pub(super) struct DrawOrder {
    pub(super) input: Vec<Key>,
    pub(super) sorted: Vec<Key>,
}

impl DrawOrder {
    pub(super) fn update(&mut self, keys: impl Iterator<Item = Key>) -> &[Key] {
        let mut changed = false;
        let mut count = 0;
        for key in keys {
            if let Some(slot) = self.input.get_mut(count) {
                if *slot != key {
                    *slot = key;
                    changed = true;
                }
            } else {
                self.input.push(key);
                changed = true;
            }
            count += 1;
        }
        if changed || count != self.input.len() {
            self.input.truncate(count);
            self.sorted.clone_from(&self.input);
            self.sorted.sort_unstable();
        }
        &self.sorted
    }
}

// Compare contiguous blocks first so identical stretches can use the
// platform's vectorized byte comparison. Refine both edges to single words.
fn changed(new: &[Word], old: &[Word]) -> Range<usize> {
    const BLOCK: usize = 64;
    let mut lo = 0;
    let mut hi = new.len();
    while hi - lo >= BLOCK && new[lo..lo + BLOCK] == old[lo..lo + BLOCK] {
        lo += BLOCK;
    }
    while lo < hi && new[lo] == old[lo] {
        lo += 1;
    }
    while hi - lo >= BLOCK && new[hi - BLOCK..hi] == old[hi - BLOCK..hi] {
        hi -= BLOCK;
    }
    while lo < hi && new[hi - 1] == old[hi - 1] {
        hi -= 1;
    }
    lo..hi
}

/// A small patch to the static prefix and a moving job stream are often separated
/// by a megabyte of unchanged parameters. Skip that gap without scanning it.
/// An empty mirror means the GPU buffer was replaced and needs the entire table.
pub(super) fn table_ranges(
    new: &[Word],
    old: &[Word],
    dirty: Range<usize>,
    jobs_at: usize,
) -> [Option<Range<usize>>; 2] {
    const GAP: usize = 1024; // 16 KiB
    if old.len() < jobs_at || dirty.len() > GAP || jobs_at - dirty.end < GAP {
        return ranges(new, old, dirty.start);
    }
    let patch = changed(&new[dirty.clone()], &old[dirty.clone()]);
    if patch.is_empty() {
        return ranges(new, old, jobs_at);
    }
    let common = new.len().min(old.len());
    let jobs = changed(&new[jobs_at..common], &old[jobs_at..common]);
    let start = jobs_at + jobs.start;
    let end = if common < new.len() {
        new.len()
    } else {
        jobs_at + jobs.end
    };
    [
        Some(dirty.start + patch.start..dirty.start + patch.end),
        (start < end).then_some(start..end),
    ]
}

/// At most two staging copies. Split only if at least 16 KiB in the
/// middle is unchanged. Dense motion still uses a single upload.
pub(super) fn ranges(new: &[Word], old: &[Word], from: usize) -> [Option<Range<usize>>; 2] {
    let common = old.len().min(new.len());
    let from = from.min(common);
    let span = changed(&new[from..common], &old[from..common]);
    let lo = from + span.start;
    let hi = if common < new.len() { new.len() } else { from + span.end };
    if lo == hi {
        return [None, None];
    }
    const HALF: usize = 512;
    let mid = lo + (hi - lo) / 2;
    if hi - lo > 2 * HALF && mid + HALF <= common && new[mid - HALF..mid + HALF] == old[mid - HALF..mid + HALF] {
        let left = changed(&new[lo..mid], &old[lo..mid]);
        let right = changed(&new[mid..common.min(hi)], &old[mid..common.min(hi)]);
        return [Some(lo..lo + left.end), Some(mid + right.start..hi)];
    }
    [Some(lo..hi), None]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_entry_and_moving_jobs_reconstruct_the_table() {
        let jobs = 4096;
        for n in [0, 32, 500] {
            for old_len in [0, jobs, jobs + 16, jobs + 1024] {
                for patch in [0..24, 1104..1200, 4080..jobs, 0..jobs, jobs..jobs] {
                    let mut new = vec![[0; 4]; jobs + n];
                    new[patch.clone()].fill([2; 4]);
                    if n > 0 {
                        new[jobs + 2][1] = 4;
                    }
                    let mut gpu = vec![[0; 4]; old_len];
                    let updates = table_ranges(&new, &gpu, patch, jobs);
                    gpu.resize(new.len(), [u32::MAX; 4]);
                    for r in updates.into_iter().flatten() {
                        assert!(!r.is_empty());
                        gpu[r.clone()].copy_from_slice(&new[r]);
                    }
                    assert!(gpu == new);
                }
            }
        }
    }

    #[test]
    fn order_tracks_replacement_growth_shrink_and_reappearance() {
        let mut order = DrawOrder::default();
        for n in [0, 1000, 1000, 32, 0, 80, 80] {
            for serial in [0, 0, u64::MAX] {
                let mut keys: Vec<Key> = (0..n)
                    .map(|i| (i % 7, serial - u64::from(i % 2).min(serial), i))
                    .collect();
                let actual = order.update(keys.iter().copied());
                keys.sort_unstable();
                assert_eq!(actual, keys);
            }
        }
    }

    #[test]
    fn uploads_reconstruct_every_word_including_new_suffixes() {
        let mut old = Vec::new();
        for n in [0, 1, 63, 64, 65, 4097, 2048, 5100, 0] {
            let mut new = vec![[u32::MAX; 4]; n];
            for stride in [1, 5, 65, 1026, 4096] {
                for word in new.iter_mut().step_by(stride) {
                    word[1] ^= 1;
                }
                let mut gpu = old.clone();
                gpu.resize(n, [0; 4]);
                for r in ranges(&new, &old, 0).into_iter().flatten() {
                    assert!(!r.is_empty());
                    gpu[r.clone()].copy_from_slice(&new[r]);
                }
                assert_eq!(gpu, new);
                old.clone_from(&new);
                assert_eq!(ranges(&new, &old, n / 2), [None, None]);
            }
        }
        let old = vec![[0; 4]; 4096];
        let mut new = old.clone();
        new[1][0] = 9;
        new[4095][0] = 9;
        assert_eq!(ranges(&new, &old, 1), [Some(1..2), Some(4095..4096)]);
    }
}
