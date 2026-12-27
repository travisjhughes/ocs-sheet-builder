//! Where the viewports of a sheet go in its free space.

/// How the viewports share the free space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    None,
    One,
    SideBySide,
    Stacked,
    Four,
    LargeAndTwo,
}

impl Arrangement {
    pub const ALL: [Arrangement; 6] = [
        Arrangement::None,
        Arrangement::One,
        Arrangement::SideBySide,
        Arrangement::Stacked,
        Arrangement::Four,
        Arrangement::LargeAndTwo,
    ];

    pub fn label(self) -> String {
        match self {
            Arrangement::None => t!("No viewport").into_owned(),
            Arrangement::One => "1".to_string(),
            Arrangement::SideBySide => t!("2 side by side").into_owned(),
            Arrangement::Stacked => t!("2 stacked").into_owned(),
            Arrangement::Four => "4".to_string(),
            Arrangement::LargeAndTwo => t!("1 large and 2 small").into_owned(),
        }
    }

    /// How many viewports it has.
    pub fn count(self) -> usize {
        match self {
            Arrangement::None => 0,
            Arrangement::One => 1,
            Arrangement::SideBySide | Arrangement::Stacked => 2,
            Arrangement::LargeAndTwo => 3,
            Arrangement::Four => 4,
        }
    }

    /// The frames in `free`, all as left, bottom, right and top in millimetres
    /// from the corner of the paper. None when one would be too small to use.
    pub fn frames(self, free: [f64; 4]) -> Option<Vec<[f64; 4]>> {
        /// The least width and height of a frame.
        const LEAST: f64 = 20.0;
        let [left, bottom, right, top] = free;
        let gap = 5.0_f64.min((right - left).min(top - bottom) * 0.1);
        // The two parts of a length that is split at `share`.
        let split = |from: f64, to: f64, share: f64| {
            let edge = from + (to - from - gap) * share;
            [(from, edge), (edge + gap, to)]
        };
        let x = (left + gap, right - gap);
        let y = (bottom + gap, top - gap);
        let [low, high] = split(y.0, y.1, 0.5);
        let halves = split(x.0, x.1, 0.5);
        let cells = match self {
            Arrangement::None => vec![],
            Arrangement::One => vec![(x, y)],
            Arrangement::SideBySide => vec![(halves[0], y), (halves[1], y)],
            Arrangement::Stacked => vec![(x, high), (x, low)],
            Arrangement::Four => {
                vec![(halves[0], high), (halves[1], high), (halves[0], low), (halves[1], low)]
            }
            Arrangement::LargeAndTwo => {
                let [large, small] = split(x.0, x.1, 2.0 / 3.0);
                vec![(large, y), (small, high), (small, low)]
            }
        };
        let is_large = |(from, to): (f64, f64)| to - from >= LEAST;
        cells
            .into_iter()
            .map(|(x, y)| (is_large(x) && is_large(y)).then_some([x.0, y.0, x.1, y.1]))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Arrangement as A;

    const FREE: [f64; 4] = [10.0, 50.0, 410.0, 287.0];

    fn check(own: Arrangement, right: &[[f64; 4]]) {
        let found = own.frames(FREE).unwrap();
        assert_eq!(found.len(), right.len(), "{own:?}");
        for (a, b) in found.iter().flatten().zip(right.iter().flatten()) {
            assert!((a - b).abs() < 1e-9, "{own:?}: {found:?}");
        }
    }

    #[test]
    fn one_frame_is_the_free_space_less_the_gap() {
        check(A::None, &[]);
        check(A::One, &[[15.0, 55.0, 405.0, 282.0]]);
    }

    #[test]
    fn frames_go_from_left_to_right_then_down() {
        check(A::SideBySide, &[[15.0, 55.0, 207.5, 282.0], [212.5, 55.0, 405.0, 282.0]]);
        check(A::Stacked, &[[15.0, 171.0, 405.0, 282.0], [15.0, 55.0, 405.0, 166.0]]);
        check(A::Four, &[
            [15.0, 171.0, 207.5, 282.0],
            [212.5, 171.0, 405.0, 282.0],
            [15.0, 55.0, 207.5, 166.0],
            [212.5, 55.0, 405.0, 166.0],
        ]);
        let edge = 15.0 + 385.0 * 2.0 / 3.0;
        check(A::LargeAndTwo, &[
            [15.0, 55.0, edge, 282.0],
            [edge + 5.0, 171.0, 405.0, 282.0],
            [edge + 5.0, 55.0, 405.0, 166.0],
        ]);
    }

    #[test]
    fn a_small_page_has_smaller_gaps_and_no_tiny_frames() {
        let small = [0.0, 0.0, 40.0, 30.0];
        assert_eq!(A::One.frames(small), Some(vec![[3.0, 3.0, 37.0, 27.0]]));
        assert_eq!(A::Four.frames(small), None);
        assert_eq!(A::None.frames([0.0, 0.0, 5.0, 5.0]), Some(Vec::new()));
        for own in A::ALL {
            let all = own.frames([0.0, 0.0, 200.0, 150.0]).unwrap();
            assert_eq!(all.len(), own.count());
            for (n, a) in all.iter().enumerate() {
                assert!(a[0] > 0.0 && a[1] > 0.0 && a[2] < 200.0 && a[3] < 150.0, "{own:?}");
                for b in &all[..n] {
                    let apart = a[0] >= b[2] || b[0] >= a[2] || a[1] >= b[3] || b[1] >= a[3];
                    assert!(apart, "{own:?}: {a:?} {b:?}");
                }
            }
        }
    }
}
