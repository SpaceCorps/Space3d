//! Stable particle submission order for the GPU jobs, CPU pool and render-time bridges.
//! Each stream owns separate scratch. Compare the complete eligible sequence every frame,
//! including the slot in case an emitter was replaced. Only the ordering survives a match.

type Key = (u32, u64, u32);

#[derive(Default)]
pub(crate) struct DrawOrder {
    input: Vec<Key>,
    sorted: Vec<Key>,
}

impl DrawOrder {
    pub(crate) fn capacity(&self) -> usize {
        self.input.capacity() + self.sorted.capacity()
    }

    pub(crate) fn update(&mut self, keys: impl Iterator<Item = Key>) -> &[Key] {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn changing_eligibility_and_remapped_layers_match_a_fresh_sort() {
        let mut order = DrawOrder::default();
        for frame in 0..96u32 {
            let mut keys: Vec<Key> = (0..256)
                .filter(|&i| (frame / 3 + i) % 7 != 2)
                .map(|i| ((i + frame / 4) % 5, u64::from(i % 11), i))
                .collect();
            let sorted = order.update(keys.iter().copied());
            keys.sort_unstable();
            assert_eq!(sorted, keys);
        }
    }
}
