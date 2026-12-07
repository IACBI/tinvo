//! Reading audio at another speed, with a long windowed sinc.

use super::{Part, Stopped};

/// Zero crossings of the kernel on each side.
const HALF: usize = 24;
/// Kernel values per crossing.
const STEPS: usize = 512;
/// The cutoff as a fraction of the lower of the two Nyquist frequencies.
const CUTOFF: f64 = 0.95;
/// The Kaiser window's shape: sidelobes about 90 dB down.
const BETA: f64 = 9.0;

/// The zeroth-order modified Bessel function.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..60 {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum += term;
    }
    sum
}

/// A Kaiser-windowed sinc from its centre out, one value past its end.
fn kernel() -> &'static [f32] {
    static TABLE: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        (0..=HALF * STEPS + 1)
            .map(|i| {
                let x = i as f64 / STEPS as f64;
                let edge = 1.0 - (x / HALF as f64).powi(2);
                if edge <= 0.0 {
                    return 0.0;
                }
                let a = std::f64::consts::PI * x;
                let sinc = if i == 0 { 1.0 } else { a.sin() / a };
                (sinc * bessel_i0(BETA * edge.sqrt()) / bessel_i0(BETA)) as f32
            })
            .collect()
    })
}

/// `x` at `pos`, low-passed to `cutoff` of its Nyquist frequency; silent
/// outside it.
fn read(x: &[f32], pos: f64, cutoff: f64) -> f32 {
    let table = kernel();
    let reach = HALF as f64 / cutoff;
    let lo = (pos - reach).ceil().max(0.0) as usize;
    let hi = ((pos + reach).floor().min(x.len() as f64 - 1.0)) as i64;
    let mut sum = 0.0;
    for (i, &v) in x.iter().enumerate().take((hi + 1).max(0) as usize).skip(lo) {
        let d = (i as f64 - pos).abs() * cutoff * STEPS as f64;
        let k = d as usize;
        if k <= HALF * STEPS {
            let (a, b) = (table[k], table[k + 1]);
            sum += v * (a + (b - a) * (d - k as f64) as f32);
        }
    }
    sum * cutoff as f32
}

/// `out` frames of `x` read `step` frames apart from its first on.
pub fn resample(x: &[f32], step: f64, out: usize) -> Vec<f32> {
    if step == 1.0 {
        return (0..out).map(|i| x.get(i).copied().unwrap_or(0.0)).collect();
    }
    let cutoff = CUTOFF * (1.0 / step).min(1.0);
    (0..out).map(|i| read(x, i as f64 * step, cutoff)).collect()
}

/// [`resample`], which `part` follows.
pub fn resample_part(x: &[f32], step: f64, out: usize, part: &Part) -> Result<Vec<f32>, Stopped> {
    if step == 1.0 {
        return Ok(resample(x, step, out));
    }
    let cutoff = CUTOFF * (1.0 / step).min(1.0);
    let mut y = Vec::with_capacity(out);
    for i in 0..out {
        if i % 65_536 == 0 {
            part.at(i, out)?;
        }
        y.push(read(x, i as f64 * step, cutoff));
    }
    Ok(y)
}

/// The weights that read audio `frac` (0 to 1) of a frame past a frame, for
/// the frames from `FRACTION / 2 - 1` before it on.
pub const FRACTION: usize = 32;

/// See [`FRACTION`].
pub fn fraction(frac: f64) -> [f32; FRACTION] {
    let half = (FRACTION / 2) as f64;
    let mut w = [0.0f32; FRACTION];
    for (i, w) in w.iter_mut().enumerate() {
        let x = i as f64 - (half - 1.0) - frac;
        let edge = 1.0 - (x / half).powi(2);
        if edge > 0.0 {
            let a = std::f64::consts::PI * x;
            let sinc = if x == 0.0 { 1.0 } else { a.sin() / a };
            *w = (sinc * bessel_i0(BETA * edge.sqrt()) / bessel_i0(BETA)) as f32;
        }
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, rate: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| (std::f64::consts::TAU * hz * i as f64 / rate).sin() as f32).collect()
    }

    #[test]
    fn reading_faster_or_slower_moves_a_tone_and_folds_nothing_back() {
        for step in [0.5, 0.8409, 1.0, 1.1892, 2.0] {
            let x = sine(1000.0, 48_000.0, 20_000);
            let y = resample(&x, step, (20_000.0 / step) as usize);
            let want = sine(1000.0 * step, 48_000.0, y.len());
            for i in 200..y.len() - 200 {
                assert!((y[i] - want[i]).abs() < 2e-3, "step {step}, frame {i}: {} {}", y[i], want[i]);
            }
        }
        // 20 kHz, read twice as fast, would fold back to 8 kHz.
        let y = resample(&sine(20_000.0, 48_000.0, 20_000), 2.0, 10_000);
        assert!(y[200..9800].iter().all(|v| v.abs() < 1e-3));
    }

    #[test]
    fn a_fraction_of_a_frame_delays_by_it() {
        let x = sine(3000.0, 48_000.0, 400);
        for frac in [0.0, 0.25, 0.7] {
            let w = fraction(frac);
            let at = 200;
            let y: f32 = w.iter().enumerate().map(|(i, w)| w * x[at + i + 1 - FRACTION / 2]).sum();
            let want = (std::f64::consts::TAU * 3000.0 * (at as f64 + frac) / 48_000.0).sin() as f32;
            assert!((y - want).abs() < 1e-4, "{frac}: {y} {want}");
        }
    }
}
