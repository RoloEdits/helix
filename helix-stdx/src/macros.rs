/// Indicates unreachable code.
///
/// This differs from [`std::unreachable`] in that it hints to the compiler that
/// this won't be reached (marked as [`cold`]), and outlines (`[inline(never)]`)
/// the generated code, so that the optimizer can (hopefully) improve code-gen.
#[macro_export]
macro_rules! unreachable {
    () => {{
        std::hint::cold_path();
        $crate::hint::__unreachable()
    }};
}

/// Indicates unreachable code, but only panics in debug mode.
#[macro_export]
macro_rules! debug_unreachable {
    ($($arg:tt)*) => {
        #[cfg(debug_assertions)]
        {
            if cfg!(debug_assertions) {
                unreachable!($($arg)*)
            }
        }
    };
}

/// Indicates that a condition might be true.
///
/// This is useful for indicating that some condition was considered; putting
/// a faux assert where one looks like it could have been.
#[macro_export]
macro_rules! maybe {
    ($cond:expr) => {
        #[cfg(debug_assertions)]
        {
            let cond = $cond;
            debug_assert!(cond || !cond);
        }
    };
}
