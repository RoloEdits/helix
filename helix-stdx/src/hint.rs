/// Hints to the compiler that branch condition is likely to be true.
///
/// Returns the value passed to it.
///
/// Any use other than with `if` statements will probably not have an effect.
#[must_use]
#[inline(always)]
pub const fn likely(b: bool) -> bool {
    if b {
        true
    } else {
        std::hint::cold_path();
        false
    }
}

/// Hints to the compiler that branch condition is likely to be false.
///
/// Returns the value passed to it.
///
/// Any use other than with `if` statements will probably not have an effect.
#[must_use]
#[inline(always)]
pub const fn unlikely(b: bool) -> bool {
    if b {
        std::hint::cold_path();
        true
    } else {
        false
    }
}

/// Wrapper function for `unreachable!` that is marked as `cold` and `[inline(never)]`.
#[cold]
#[doc(hidden)]
#[track_caller]
#[inline(never)]
pub const fn __unreachable() -> ! {
    std::unreachable!()
}
