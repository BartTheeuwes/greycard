//! Planes kept only where they are wanted. What [`super::shift_edge`]
//! works out is read near a mask's edge and nowhere else, and that is a
//! small part of the frame for most masks: a plane of twenty channels
//! over all of it is mostly memory asked for and thrown away.

use rayon::prelude::*;

/// Where nothing is kept.
const NONE: u32 = u32::MAX;

/// The places of a grid `w` by `h` that are kept, in the order of its
/// rows. A plane over them is a `Vec` with one value a place.
pub(super) struct Kept {
    w: usize,
    h: usize,
    slots: Vec<u32>,
    places: Vec<(u32, u32)>,
}

impl Kept {
    /// The places `flags` sets.
    pub(super) fn new(flags: &[bool], w: usize, h: usize) -> Self {
        assert_eq!(flags.len(), w * h);
        let mut slots = vec![NONE; w * h];
        // Each run of rows is numbered from how many places are before it,
        // so the runs are made side by side.
        let many = (w * 32).max(1);
        let counts: Vec<usize> = flags
            .par_chunks(many)
            .map(|f| f.iter().filter(|f| **f).count())
            .collect();
        let firsts = counts.iter().scan(0, |next, n| {
            *next += n;
            Some(*next - n)
        });
        let firsts: Vec<usize> = firsts.collect();
        let places = slots
            .par_chunks_mut(many)
            .zip(flags.par_chunks(many))
            .enumerate()
            .flat_map_iter(|(c, (slots, flags))| {
                let mut places = Vec::with_capacity(counts[c]);
                for (i, _) in flags.iter().enumerate().filter(|(_, f)| **f) {
                    slots[i] = (firsts[c] + places.len()) as u32;
                    let k = c * many + i;
                    places.push(((k % w) as u32, (k / w) as u32));
                }
                places
            })
            .collect();
        Self {
            w,
            h,
            slots,
            places,
        }
    }

    /// The plane of `f` at every place kept.
    pub(super) fn plane<T: Send>(&self, f: impl Fn(usize, usize) -> T + Sync) -> Vec<T> {
        self.places
            .par_iter()
            .with_min_len(64)
            .map(|&(x, y)| f(x as usize, y as usize))
            .collect()
    }

    /// `plane` at (`x`, `y`), if that place is kept.
    pub(super) fn at<'a, T>(&self, plane: &'a [T], x: usize, y: usize) -> Option<&'a T> {
        plane.get(self.slots[y * self.w + x] as usize)
    }

    /// The sum of `plane` over the places kept of row `y`'s `xs`.
    fn along<const N: usize>(
        &self,
        plane: &[[f32; N]],
        y: usize,
        xs: std::ops::Range<usize>,
    ) -> [f32; N] {
        let mut acc = [0.0f32; N];
        let kept = self.slots[y * self.w..][xs].iter();
        for v in kept.filter_map(|&s| plane.get(s as usize)) {
            add(&mut acc, v);
        }
        acc
    }
}

fn add<const N: usize>(acc: &mut [f32; N], v: &[f32; N]) {
    for (acc, v) in acc.iter_mut().zip(v) {
        *acc += v;
    }
}

/// The mean of `plane`, kept `from`, over a (2r+1)² window clamped to
/// the grid at each place `to` keeps, a place not kept counting as
/// nothing: by direct sums along the rows and then down the columns.
pub(super) fn box_mean<const N: usize>(
    plane: &[[f32; N]],
    from: &Kept,
    to: &Kept,
    r: usize,
) -> Vec<[f32; N]> {
    let (w, h) = (from.w, from.h);
    let flags: Vec<bool> = to.slots.iter().map(|&s| s != NONE).collect();
    let between = Kept::new(&around(&flags, w, h, 0, r), w, h);
    let rows = between.plane(|x, y| {
        let (a, b) = (x.saturating_sub(r), (x + r + 1).min(w));
        from.along(plane, y, a..b).map(|v| v / (b - a) as f32)
    });
    to.plane(|x, y| {
        let (a, b) = (y.saturating_sub(r), (y + r + 1).min(h));
        let mut acc = [0.0f32; N];
        for v in (a..b).filter_map(|y| between.at(&rows, x, y)) {
            add(&mut acc, v);
        }
        acc.map(|v| v / (b - a) as f32)
    })
}

/// `flags` with every one set within `across` along the row and `down`
/// the column of one that is.
pub(super) fn around(flags: &[bool], w: usize, h: usize, across: usize, down: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    if w == 0 {
        return out;
    }
    out.par_chunks_mut(w).enumerate().for_each(|(y, line)| {
        let mut any = vec![false; w];
        for row in flags[y.saturating_sub(down) * w..(y + down + 1).min(h) * w].chunks(w) {
            for (any, f) in any.iter_mut().zip(row) {
                *any |= f;
            }
        }
        // How many places on is still within `across` of one that is set,
        // from the left and then from the right.
        let mut left = 0;
        for (o, &f) in line.iter_mut().zip(&any) {
            left = if f { across + 1 } else { left };
            *o = left > 0;
            left = left.saturating_sub(1);
        }
        let mut left = 0;
        for (o, &f) in line.iter_mut().zip(&any).rev() {
            left = if f { across + 1 } else { left };
            *o |= left > 0;
            left = left.saturating_sub(1);
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_is_read_back_and_the_rest_is_not() {
        let flags: Vec<bool> = (0..35).map(|k| k % 3 == 1).collect();
        let kept = Kept::new(&flags, 7, 5);
        let plane = kept.plane(|x, y| y * 7 + x);
        for (k, f) in flags.iter().enumerate() {
            assert_eq!(kept.at(&plane, k % 7, k / 7), f.then_some(&k));
        }
    }

    #[test]
    fn around_reaches_as_far_as_asked_each_way() {
        let (w, h) = (23usize, 17usize);
        let flags: Vec<bool> = (0..w * h)
            .map(|k| k == 5 * w + 4 || k == 15 * w + 22)
            .collect();
        for (across, down) in [(0, 0), (3, 0), (0, 2), (4, 3), (40, 40)] {
            let out = around(&flags, w, h, across, down);
            for (k, &o) in out.iter().enumerate() {
                let within = |x: usize, y: usize| {
                    (k % w).abs_diff(x) <= across && (k / w).abs_diff(y) <= down
                };
                assert_eq!(o, within(4, 5) || within(22, 15), "{across} {down} at {k}");
            }
        }
    }

    /// Kept everywhere it is the plain mean over the window, and kept in
    /// places it is that mean there.
    #[test]
    fn a_mean_over_what_is_kept_is_the_windows() {
        let (w, h, r) = (19usize, 11usize, 3usize);
        let value = |x: usize, y: usize| ((x * 31 + y * 17) % 13) as f32;
        let whole = Kept::new(&vec![true; w * h], w, h);
        let plane = whole.plane(|x, y| [value(x, y), 1.0]);
        let some: Vec<bool> = (0..w * h).map(|k| k % 5 == 2).collect();
        let to = Kept::new(&some, w, h);
        let means = box_mean(&plane, &whole, &to, r);
        for k in (0..w * h).filter(|k| some[*k]) {
            let (x, y) = (k % w, k / w);
            let xs = x.saturating_sub(r)..(x + r + 1).min(w);
            let ys = y.saturating_sub(r)..(y + r + 1).min(h);
            let n = (xs.len() * ys.len()) as f32;
            let sum: f32 = ys.flat_map(|y| xs.clone().map(move |x| value(x, y))).sum();
            let [mean, one] = to.at(&means, x, y).expect("kept");
            assert!((mean - sum / n).abs() < 1e-4 && (one - 1.0).abs() < 1e-6);
        }
    }
}
