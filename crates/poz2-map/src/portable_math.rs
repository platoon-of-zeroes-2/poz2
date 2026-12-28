//! Sines, arctangents and the like that come out the same on every computer.
//!
//! `f32::sin`, `atan2`, `hypot`, `exp` and their kin call the maths library of the operating
//! system, and glibc and the Windows runtime round their last bit differently now and then. In a
//! lockstep match one such bit in one soldier's step is enough: a Linux and a Windows player drift
//! apart, and from then on each plays a match of their own. [`PortableMath`] answers with the pure
//! Rust `libm` instead, which is compiled into the game and is the same code everywhere.
//! Adding, multiplying, dividing, `sqrt` and rounding are exact by the IEEE standard and need no
//! stand-in.
//!
//! `clippy.toml` of this crate and of `poz2-sim` forbids the system's versions, so new code cannot bring them back.

/// The system maths functions a lockstep world may not use, computed the same everywhere.
pub trait PortableMath: Copy {
    #[must_use]
    fn psin(self) -> Self;
    #[must_use]
    fn pcos(self) -> Self;
    #[must_use]
    fn psin_cos(self) -> (Self, Self);
    #[must_use]
    fn ptan(self) -> Self;
    #[must_use]
    fn ptanh(self) -> Self;
    #[must_use]
    fn pasin(self) -> Self;
    /// The angle of the point (`x`, `self`), as `f32::atan2`.
    #[must_use]
    fn patan2(self, x: Self) -> Self;
    #[must_use]
    fn phypot(self, other: Self) -> Self;
    #[must_use]
    fn pexp(self) -> Self;
    #[must_use]
    fn pln(self) -> Self;
    #[must_use]
    fn ppowf(self, n: Self) -> Self;
}

impl PortableMath for f32 {
    #[inline]
    fn psin(self) -> Self {
        libm::sinf(self)
    }
    #[inline]
    fn pcos(self) -> Self {
        libm::cosf(self)
    }
    #[inline]
    fn psin_cos(self) -> (Self, Self) {
        (libm::sinf(self), libm::cosf(self))
    }
    #[inline]
    fn ptan(self) -> Self {
        libm::tanf(self)
    }
    #[inline]
    fn ptanh(self) -> Self {
        libm::tanhf(self)
    }
    #[inline]
    fn pasin(self) -> Self {
        libm::asinf(self)
    }
    #[inline]
    fn patan2(self, x: Self) -> Self {
        libm::atan2f(self, x)
    }
    #[inline]
    fn phypot(self, other: Self) -> Self {
        // Two squared `f32`s neither overflow nor underflow an `f64`, so no scaling is needed.
        let (a, b) = (f64::from(self), f64::from(other));
        (a * a + b * b).sqrt() as f32
    }
    #[inline]
    fn pexp(self) -> Self {
        libm::expf(self)
    }
    #[inline]
    fn pln(self) -> Self {
        libm::logf(self)
    }
    #[inline]
    fn ppowf(self, n: Self) -> Self {
        libm::powf(self, n)
    }
}

impl PortableMath for f64 {
    #[inline]
    fn psin(self) -> Self {
        libm::sin(self)
    }
    #[inline]
    fn pcos(self) -> Self {
        libm::cos(self)
    }
    #[inline]
    fn psin_cos(self) -> (Self, Self) {
        libm::sincos(self)
    }
    #[inline]
    fn ptan(self) -> Self {
        libm::tan(self)
    }
    #[inline]
    fn ptanh(self) -> Self {
        libm::tanh(self)
    }
    #[inline]
    fn pasin(self) -> Self {
        libm::asin(self)
    }
    #[inline]
    fn patan2(self, x: Self) -> Self {
        libm::atan2(self, x)
    }
    #[inline]
    fn phypot(self, other: Self) -> Self {
        libm::hypot(self, other)
    }
    #[inline]
    fn pexp(self) -> Self {
        libm::exp(self)
    }
    #[inline]
    fn pln(self) -> Self {
        libm::log(self)
    }
    #[inline]
    fn ppowf(self, n: Self) -> Self {
        libm::pow(self, n)
    }
}

#[cfg(test)]
mod tests {
    use super::PortableMath;

    /// The bits themselves: a build whose compiler, target or `libm` rounds another way fails here
    /// before it can play against one that does not.
    #[test]
    fn the_bits_are_the_same_on_every_platform() {
        let mut digest = 0xcbf2_9ce4_8422_2325_u64;
        let mut mix = |v: f32| digest = (digest ^ u64::from(v.to_bits())).wrapping_mul(0x0000_0100_0000_01b3);
        for i in -4000..4000_i32 {
            let a = i as f32 * 0.013_7;
            let b = (i % 97) as f32 * 1.31 + 0.25;
            let (s, c) = a.psin_cos();
            for v in [s, c, a.psin(), a.pcos(), a.ptan(), a.ptanh(), a.patan2(b), a.phypot(b), (a * 0.1).pexp()] {
                mix(v);
            }
            for v in [s.pasin(), b.abs().pln(), b.abs().ppowf(a * 0.1)] {
                mix(v);
            }
        }
        assert_eq!(digest, 0x2f96_7875_b47e_ea52, "{digest:#018x}");
    }

    #[test]
    fn it_is_the_maths_it_says_it_is() {
        for i in -300..300_i32 {
            let a = f64::from(i) * 0.021;
            let x = a as f32;
            assert!((f64::from(x.psin()) - a.psin()).abs() < 1e-6);
            assert!((x.psin().patan2(x.pcos()).psin() - x.psin()).abs() < 1e-5);
            assert!((x.phypot(3.0).powi(2) - (x * x + 9.0)).abs() < 1e-4);
            assert!((x.pexp().pln() - x).abs() < 1e-4);
        }
    }
}
