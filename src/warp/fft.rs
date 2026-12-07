//! A planned FFT over pairs of real signals, for the many short transforms
//! of [`super::stretch`] and [`super::pitch`].

use std::f64::consts::TAU;

/// The bins `0..=n/2` of a real signal's spectrum.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spectrum {
    pub re: Vec<f32>,
    pub im: Vec<f32>,
}

impl Spectrum {
    pub fn zeros(bins: usize) -> Self {
        Self { re: vec![0.0; bins], im: vec![0.0; bins] }
    }

    /// The squared magnitude of bin `k`.
    pub fn power(&self, k: usize) -> f32 {
        self.re[k] * self.re[k] + self.im[k] * self.im[k]
    }
}

/// Transforms of one power-of-two length.
#[derive(Clone, Debug)]
pub struct Plan {
    n: usize,
    reversed: Vec<u32>,
    /// Each stage's twiddles one after another: 1, 2, 4 ... n/2 of them.
    twiddles: Vec<(f32, f32)>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Plan {
    /// Transforms of `n` values, a power of two of at least 2.
    pub fn new(n: usize) -> Self {
        assert!(n.is_power_of_two() && n >= 2, "FFT length must be a power of two");
        let bits = n.trailing_zeros();
        let reversed = (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect();
        let mut twiddles = Vec::with_capacity(n - 1);
        let mut half = 1;
        while half < n {
            twiddles.extend((0..half).map(|k| {
                let (s, c) = (-TAU * k as f64 / (2 * half) as f64).sin_cos();
                (c as f32, s as f32)
            }));
            half *= 2;
        }
        Self { n, reversed, twiddles, re: vec![0.0; n], im: vec![0.0; n] }
    }

    pub fn bins(&self) -> usize {
        self.n / 2 + 1
    }

    /// The transform of `re + i im`, in place; with the two swapped, its
    /// inverse times `n`.
    fn run(reversed: &[u32], twiddles: &[(f32, f32)], re: &mut [f32], im: &mut [f32]) {
        for (i, &j) in reversed.iter().enumerate() {
            let j = j as usize;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let n = re.len();
        let (mut half, mut first) = (1, 0);
        while half < n {
            let w = &twiddles[first..first + half];
            for (re, im) in re.chunks_exact_mut(2 * half).zip(im.chunks_exact_mut(2 * half)) {
                let (ra, rb) = re.split_at_mut(half);
                let (ia, ib) = im.split_at_mut(half);
                for (k, &(wr, wi)) in w.iter().enumerate() {
                    let (tr, ti) = (rb[k] * wr - ib[k] * wi, rb[k] * wi + ib[k] * wr);
                    (rb[k], ib[k]) = (ra[k] - tr, ia[k] - ti);
                    (ra[k], ia[k]) = (ra[k] + tr, ia[k] + ti);
                }
            }
            first += half;
            half *= 2;
        }
    }

    /// The spectra of the real signals `a(i)` and `b(i)`, `i` from 0 to
    /// `n`, with one transform.
    pub fn forward(&mut self, f: impl Fn(usize) -> (f32, f32), a: &mut Spectrum, b: &mut Spectrum) {
        let n = self.n;
        for i in 0..n {
            (self.re[i], self.im[i]) = f(i);
        }
        Self::run(&self.reversed, &self.twiddles, &mut self.re, &mut self.im);
        for k in 0..self.bins() {
            let m = (n - k) % n;
            let (zr, zi, yr, yi) = (self.re[k], self.im[k], self.re[m], self.im[m]);
            (a.re[k], a.im[k]) = (0.5 * (zr + yr), 0.5 * (zi - yi));
            (b.re[k], b.im[k]) = (0.5 * (zi + yi), 0.5 * (yr - zr));
        }
    }

    /// The real signals the spectra `a` and `b` are of, with one transform.
    /// The imaginary parts of their first and last bins count for nothing.
    pub fn inverse(&mut self, a: &Spectrum, b: &Spectrum) -> (&[f32], &[f32]) {
        let n = self.n;
        for k in 0..self.bins() {
            let edge = k == 0 || 2 * k == n;
            let (ai, bi) = if edge { (0.0, 0.0) } else { (a.im[k], b.im[k]) };
            (self.re[k], self.im[k]) = (a.re[k] - bi, ai + b.re[k]);
            if !edge {
                (self.re[n - k], self.im[n - k]) = (a.re[k] + bi, b.re[k] - ai);
            }
        }
        Self::run(&self.reversed, &self.twiddles, &mut self.im, &mut self.re);
        let scale = 1.0 / n as f32;
        for x in self.re.iter_mut().chain(&mut self.im) {
            *x *= scale;
        }
        (&self.re, &self.im)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_real_signals_transform_together_and_back() {
        let n = 64;
        let a: Vec<f32> = (0..n).map(|i| ((i * 7 + 3) % 11) as f32 - 5.0).collect();
        let b: Vec<f32> = (0..n).map(|i| ((i * 5 + 1) % 13) as f32 - 6.0).collect();
        let mut plan = Plan::new(n);
        let (mut sa, mut sb) = (Spectrum::zeros(plan.bins()), Spectrum::zeros(plan.bins()));
        plan.forward(|i| (a[i], b[i]), &mut sa, &mut sb);
        for (x, s) in [(&a, &sa), (&b, &sb)] {
            for k in 0..=n / 2 {
                let (mut re, mut im) = (0.0, 0.0);
                for (t, &v) in x.iter().enumerate() {
                    let (s, c) = (-TAU * (k * t) as f64 / n as f64).sin_cos();
                    re += f64::from(v) * c;
                    im += f64::from(v) * s;
                }
                assert!((re as f32 - s.re[k]).abs() < 1e-3 && (im as f32 - s.im[k]).abs() < 1e-3, "bin {k}");
            }
        }
        let (x, y) = plan.inverse(&sa, &sb);
        for i in 0..n {
            assert!((x[i] - a[i]).abs() < 1e-5 && (y[i] - b[i]).abs() < 1e-5, "sample {i}");
        }
    }
}
