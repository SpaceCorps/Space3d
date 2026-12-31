//! Consume only the next visible sprites in the same pass, after depth sorting.
//! A layer fixes the pipeline, texture, uniforms and sort mode. Per-particle
//! sorted streams and strips use their own paths before these helpers run.

use crate::cpu::{DIRECT, PackItem};

/// The direct sprite shader fetches instance attributes only. Consecutive
/// records in the same buffer can use one slice with the same instance order.
pub(super) fn instances(first: &PackItem, items: &[PackItem], rest: &mut &[u32]) -> u32 {
    let mut count = first.count;
    while let Some((&i, tail)) = rest.split_first() {
        let next = &items[i as usize];
        if next.layer != first.layer || next.args != DIRECT || next.first != first.first + count {
            break;
        }
        count += next.count;
        *rest = tail;
    }
    count
}

/// Each GPU group keeps its own count and first instance. Only adjacent
/// DrawIndirectArgs in ascending order can be submitted as a single range.
pub(super) fn commands(first: &PackItem, items: &[PackItem], rest: &mut &[u32]) -> u32 {
    let mut count = 1;
    while let Some((&i, tail)) = rest.split_first() {
        let next = &items[i as usize];
        if next.layer != first.layer || next.args == DIRECT || next.args != first.args + count {
            break;
        }
        count += 1;
        *rest = tail;
    }
    count
}
