//! A radix-2 complex FFT, one and two dimensions, for the grain's
//! spectra and autocorrelations. Sizes are powers of two; the patches
//! are, and their zero-padded copies too.

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct C {
    pub re: f64,
    pub im: f64,
}

impl C {
    pub fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    pub fn norm_sqr(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
}

/// In place, unscaled both ways: an inverse after a forward multiplies
/// by `a.len()`.
pub fn fft(a: &mut [C], inverse: bool) {
    let n = a.len();
    assert!(n.is_power_of_two(), "an FFT of {n} points");
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            a.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2;
    while len <= n {
        let angle = sign * 2.0 * std::f64::consts::PI / len as f64;
        let w = C::new(angle.cos(), angle.sin());
        for start in (0..n).step_by(len) {
            let mut t = C::new(1.0, 0.0);
            for k in 0..len / 2 {
                let (p, q) = (start + k, start + k + len / 2);
                let v = C::new(
                    a[q].re * t.re - a[q].im * t.im,
                    a[q].re * t.im + a[q].im * t.re,
                );
                a[q] = C::new(a[p].re - v.re, a[p].im - v.im);
                a[p] = C::new(a[p].re + v.re, a[p].im + v.im);
                t = C::new(t.re * w.re - t.im * w.im, t.re * w.im + t.im * w.re);
            }
        }
        len <<= 1;
    }
}

/// An `n` by `n` array, row-major, rows then columns.
pub fn fft2(a: &mut [C], n: usize, inverse: bool) {
    assert_eq!(a.len(), n * n);
    for row in a.chunks_mut(n) {
        fft(row, inverse);
    }
    let mut column = vec![C::default(); n];
    for x in 0..n {
        for y in 0..n {
            column[y] = a[y * n + x];
        }
        fft(&mut column, inverse);
        for y in 0..n {
            a[y * n + x] = column[y];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the textbook sum, forward and back.
    #[test]
    fn the_fft_is_the_dft() {
        let n = 16;
        let x: Vec<C> = (0..n)
            .map(|i| {
                C::new(
                    (i as f64 * 0.7).sin() + 0.1 * i as f64,
                    (i as f64 * 1.3).cos(),
                )
            })
            .collect();
        let mut a = x.clone();
        fft(&mut a, false);
        for (k, got) in a.iter().enumerate() {
            let mut want = C::default();
            for (i, v) in x.iter().enumerate() {
                let t = -2.0 * std::f64::consts::PI * (i * k) as f64 / n as f64;
                want.re += v.re * t.cos() - v.im * t.sin();
                want.im += v.re * t.sin() + v.im * t.cos();
            }
            assert!((got.re - want.re).abs() < 1e-9 && (got.im - want.im).abs() < 1e-9);
        }
        fft(&mut a, true);
        for (got, want) in a.iter().zip(&x) {
            assert!((got.re / n as f64 - want.re).abs() < 1e-12);
        }
    }
}
