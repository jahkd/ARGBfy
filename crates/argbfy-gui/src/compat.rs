//! Replacement for one C library function, so the GUI runs on RHEL 9.
//!
//! The Linux packages use the C library of Ubuntu 22.04 for the build. There,
//! `hypotf` has the version GLIBC_2.35, and RHEL 9 has glibc 2.34. This program
//! has no other symbol that is newer than 2.34. The linker uses this function
//! and not the one from the C library.

/// Length of the vector (x, y). The calculation in f64 cannot overflow.
#[no_mangle]
pub extern "C" fn hypotf(x: f32, y: f32) -> f32 {
    // The C standard requires infinity here, also when the other value is NaN.
    if x.is_infinite() || y.is_infinite() {
        return f32::INFINITY;
    }
    let (x, y) = (f64::from(x), f64::from(y));
    (x * x + y * y).sqrt() as f32
}

#[cfg(test)]
mod tests {
    #[test]
    fn hypot_of_the_standard_library_uses_the_replacement() {
        for (x, y, want) in [
            (3.0_f32, 4.0_f32, 5.0_f32),
            (-3.0, 4.0, 5.0),
            (0.0, 0.0, 0.0),
            (3e30, 4e30, 5e30),
            (3e-30, 4e-30, 5e-30),
            (f32::MAX, f32::MAX, f32::INFINITY),
            (f32::NAN, f32::NEG_INFINITY, f32::INFINITY),
        ] {
            // black_box stops a calculation at compile time.
            let got = std::hint::black_box(x).hypot(std::hint::black_box(y));
            assert!(
                got == want || (got / want - 1.0).abs() < 1e-6,
                "{x} {y}: {got}"
            );
        }
        assert!(f32::NAN.hypot(1.0).is_nan());
    }
}
