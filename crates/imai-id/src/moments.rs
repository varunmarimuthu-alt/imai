// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! One frame per moment: a moment's frames show the same animal seconds apart, so only its
//! best-ranked pick is identified and the answer is shared with the rest of the moment.

/// For each moment (frames best-ranked first, as `imai_vision::bursts` ranks them), the frame
/// to identify and every frame that shares its answer. The frame is the best-ranked pick; a
/// moment without picks uses its best-ranked frame. Empty moments are skipped.
pub fn representatives<F: Fn(usize) -> bool>(
    moments: &[Vec<usize>],
    is_pick: F,
) -> Vec<(usize, Vec<usize>)> {
    moments
        .iter()
        .filter_map(|m| {
            let rep = m
                .iter()
                .copied()
                .find(|&f| is_pick(f))
                .or_else(|| m.first().copied())?;
            Some((rep, m.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_ranked_pick_speaks_for_its_moment() {
        let moments = vec![vec![4, 2, 3], vec![7], vec![]];
        let picks = [2usize, 3];
        let r = representatives(&moments, |f| picks.contains(&f));
        assert_eq!(r, vec![(2, vec![4, 2, 3]), (7, vec![7])]);
    }
}
