//! Which compiled copy of a CPU loop runs.
//!
//! The base target of an x86-64 build has registers of four floats, and
//! most processors have AVX2's of eight. A loop that gains from them is
//! compiled a second time for AVX2, from the same source, and the copy is
//! picked when the program runs. Only the width changes: Rust never fuses
//! a multiply and an add of its own accord, so each lane does the same
//! operations in the same order, and both copies give the same bits.

/// A copy of an op's loop. A value other than [`CpuCopy::BASE`] exists
/// only on a processor that has the features the copy is compiled for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CpuCopy(Kind);

#[derive(Clone, Copy, Debug)]
enum Kind {
    Base,
    #[cfg(target_arch = "x86_64")]
    Avx2,
}

impl CpuCopy {
    /// The copy for the build's own target, which runs everywhere.
    pub(crate) const BASE: Self = Self(Kind::Base);

    /// The AVX2 copy, on a processor that has it.
    pub(crate) fn avx2() -> Option<Self> {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            return Some(Self(Kind::Avx2));
        }
        None
    }

    /// The widest copy the processor has. The answer is kept by the
    /// standard library, so asking costs a load: fine once a block of
    /// pixels, not once a pixel.
    pub(crate) fn best() -> Self {
        Self::avx2().unwrap_or(Self::BASE)
    }

    /// Runs `body` compiled for this copy.
    ///
    /// `body`, and every function and closure of ours that its hot
    /// loops call, must be `#[inline(always)]`. One left out of line is
    /// compiled once, for the base target, and the AVX2 copy calls that.
    /// The bits are still right and only the speed is lost, so no test
    /// and no warning tells. Time each copy of a new loop, and look in
    /// its assembly for calls to functions of ours.
    #[inline(always)]
    pub(crate) fn run<R>(self, body: impl FnOnce() -> R) -> R {
        match self.0 {
            Kind::Base => body(),
            // SAFETY: the field is private, and in this module only
            // `avx2` makes this value, after it has seen that the
            // processor has the feature.
            #[cfg(target_arch = "x86_64")]
            Kind::Avx2 => unsafe { with_avx2(body) },
        }
    }
}

/// `body` compiled for AVX2.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn with_avx2<R>(body: impl FnOnce() -> R) -> R {
    body()
}
