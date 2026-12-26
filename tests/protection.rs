#![cfg(feature = "protection")]

use orivelle_native::protection::{Limits, open, seal};
use std::io::ErrorKind;

const LIMITS: Limits = Limits {
    plaintext: 1024,
    ciphertext: 8192,
};

#[test]
fn reject_invalid_sizes_and_purposes_before_calling_the_os() {
    for (context, input) in [("", "x"), ("x", "")] {
        assert_eq!(
            seal(context.as_bytes(), input.as_bytes(), LIMITS)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            open(context.as_bytes(), input.as_bytes(), LIMITS)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }
    assert!(seal(b"x", &[0; 1025], LIMITS).is_err());
    assert!(open(b"x", &[0; 8193], LIMITS).is_err());
    let empty_budget = Limits {
        ciphertext: 0,
        ..LIMITS
    };
    assert_eq!(
        seal(b"x", b"y", empty_budget).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
}

#[cfg(not(windows))]
#[test]
fn no_plaintext_fallback() {
    assert_eq!(
        seal(b"context", b"record", LIMITS).unwrap_err().kind(),
        ErrorKind::Unsupported
    );
    assert_eq!(
        open(b"context", b"record", LIMITS).unwrap_err().kind(),
        ErrorKind::Unsupported
    );
}

#[cfg(windows)]
#[test]
fn user_protection_is_context_bound_bounded_and_redacted() {
    for data in [
        &[0xAB; 32][..],
        b"synthetic\0variable-sized data",
        &[4; 1024],
    ] {
        let protected = seal(b"client/one", data, LIMITS).unwrap();
        assert_ne!(protected, data);
        let clear = open(b"client/one", &protected, LIMITS).unwrap();
        assert_eq!(clear.as_bytes(), data);
        assert_eq!(format!("{clear:?}"), "SecretBytes([REDACTED])");
        assert!(open(b"client/two", &protected, LIMITS).is_err());
        assert!(open(b"client/one", &protected[..protected.len() / 2], LIMITS).is_err());
        let too_small = Limits {
            plaintext: data.len() - 1,
            ..LIMITS
        };
        assert_eq!(
            open(b"client/one", &protected, too_small)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
        assert!(
            seal(
                b"client/one",
                data,
                Limits {
                    ciphertext: 1,
                    ..LIMITS
                }
            )
            .is_err()
        );
    }
}
