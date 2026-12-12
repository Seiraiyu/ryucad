//! The discrete Fourier transform, written here so its bits are ours:
//! radix-2 for power-of-two lengths, Bluestein's chirp for any other
//! (through a power-of-two convolution). Every twiddle is computed on its
//! own from libm (`ryu_math::sin_cos` of `2π·k/N`, `k` reduced mod `N`
//! first), never by a recurrence, so no error builds up along a row.

use crate::complex::C64;

/// `X[k] = Σ x[n]·e^{−2πikn/N}`, in place.
pub fn fft(x: &mut [C64]) {
    transform(x, -1.0);
}

/// `x[n] = (1/N)·Σ X[k]·e^{2πikn/N}`, in place.
pub fn ifft(x: &mut [C64]) {
    transform(x, 1.0);
    let k = 1.0 / x.len() as f64;
    for v in x.iter_mut() {
        *v = v.scale(k);
    }
}

fn transform(x: &mut [C64], sign: f64) {
    let n = x.len();
    if n <= 1 {
        return;
    }
    if n.is_power_of_two() {
        radix2(x, sign);
    } else {
        bluestein(x, sign);
    }
}

/// `e^{sign·2πi·k/n}`.
fn twiddle(k: usize, n: usize, sign: f64) -> C64 {
    let k = k % n;
    C64::polar(
        1.0,
        sign * 2.0 * std::f64::consts::PI * (k as f64) / (n as f64),
    )
}

fn radix2(x: &mut [C64], sign: f64) {
    let n = x.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            x.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        let w: Vec<C64> = (0..half).map(|k| twiddle(k, len, sign)).collect();
        for start in (0..n).step_by(len) {
            for k in 0..half {
                let a = x[start + k];
                let b = x[start + k + half] * w[k];
                x[start + k] = a + b;
                x[start + k + half] = a - b;
            }
        }
        len *= 2;
    }
}

fn bluestein(x: &mut [C64], sign: f64) {
    let n = x.len();
    let m = (2 * n - 1).next_power_of_two();
    // The chirp e^{sign·iπk²/n}, its angle from k² mod 2n (an exact
    // integer), so it stays small for large k.
    let chirp: Vec<C64> = (0..n)
        .map(|k| {
            let q = ((k as u128 * k as u128) % (2 * n as u128)) as f64;
            C64::polar(1.0, sign * std::f64::consts::PI * q / n as f64)
        })
        .collect();
    let mut a = vec![C64::ZERO; m];
    for k in 0..n {
        a[k] = x[k] * chirp[k];
    }
    let mut b = vec![C64::ZERO; m];
    b[0] = chirp[0].conj();
    for k in 1..n {
        b[k] = chirp[k].conj();
        b[m - k] = chirp[k].conj();
    }
    radix2(&mut a, -1.0);
    radix2(&mut b, -1.0);
    for k in 0..m {
        a[k] = a[k] * b[k];
    }
    radix2(&mut a, 1.0);
    let s = 1.0 / m as f64;
    for k in 0..n {
        x[k] = (a[k] * chirp[k]).scale(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(x: &[C64]) -> Vec<C64> {
        let n = x.len();
        (0..n)
            .map(|k| {
                let mut s = C64::ZERO;
                for (j, v) in x.iter().enumerate() {
                    s += *v * twiddle(j * k, n, -1.0);
                }
                s
            })
            .collect()
    }

    fn seeded(n: usize) -> Vec<C64> {
        let mut x = n as u64 + 11;
        let mut next = || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        };
        (0..n).map(|_| C64::new(next(), next())).collect()
    }

    #[test]
    fn every_length_agrees_with_the_naive_sum_and_inverts() {
        for n in [1, 2, 3, 4, 5, 7, 8, 12, 16, 31, 64, 100, 127, 2001] {
            let x = seeded(n);
            let mut y = x.clone();
            fft(&mut y);
            if n <= 128 {
                for (a, b) in y.iter().zip(naive(&x)) {
                    assert!((*a - b).abs() < 1e-9 * n as f64, "n {n}");
                }
            }
            ifft(&mut y);
            for (a, b) in y.iter().zip(&x) {
                assert!((*a - *b).abs() < 1e-12, "n {n}");
            }
        }
    }

    #[test]
    fn a_unit_impulse_is_flat_and_a_tone_is_one_bin() {
        let mut x = vec![C64::ZERO; 10];
        x[0] = C64::ONE;
        fft(&mut x);
        assert!(x.iter().all(|v| (*v - C64::ONE).abs() < 1e-15));
        let mut t: Vec<C64> = (0..12).map(|k| twiddle(3 * k, 12, 1.0)).collect();
        fft(&mut t);
        for (k, v) in t.iter().enumerate() {
            let want = if k == 3 { 12.0 } else { 0.0 };
            assert!((v.abs() - want).abs() < 1e-12, "bin {k}");
        }
    }
}
