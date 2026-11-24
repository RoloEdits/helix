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

/// Asserts the implication `a => b`: if `a` holds, `b` must also hold.
///
/// Doesn't check `b` when `a` is false.
///
/// Doesn't check anything outside of debug builds.
#[macro_export]
macro_rules! implies {
    ($a:expr => $b:expr $(,)?) => {
        #[cfg(debug_assertions)]
        {
            if $a && !$b {
                panic!("implication violated: {} => {}", stringify!($a), stringify!($b));
            }
        }
    };
    ($a:expr => $b:expr, $($arg:tt)+) => {
        #[cfg(debug_assertions)]
        {
            if $a && !$b {
                panic!("implication violated: {} => {}: {}", stringify!($a), stringify!($b), format_args!($($arg)+));
            }
        }
    };
}
