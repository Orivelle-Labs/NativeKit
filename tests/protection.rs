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

// An independent implementation checks the on-disk format in both directions.
// Only synthetic data crosses the process boundary. Windows PowerShell ships
// with the Windows targets running this test. The library never launches it.
#[cfg(windows)]
#[test]
fn windows_current_user_records_interoperate_without_an_envelope() {
    use std::path::PathBuf;
    use std::process::Command;
    let context = [0u8, 127, 255, 3];
    let message = [23u8; 32];
    let protected = seal(&context, &message, LIMITS).unwrap();
    if std::env::var("NATIVEKIT_USER_FIXTURE").as_deref() == Ok("true") {
        // The hosted Windows job checks only this synthetic record under a
        // second local identity. Cargo tests never provision OS accounts.
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::write(target.join("nativekit-scope.bin"), &protected).unwrap();
    }
    let shell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let result = Command::new(shell)
        .args(["-NoProfile", "-NonInteractive", "-Command", r#"
            $ErrorActionPreference = 'Stop'
            Add-Type -AssemblyName System.Security
            $bytes = [byte[]]($env:NATIVEKIT_SAMPLE -split ',')
            $purpose = [byte[]](0,127,255,3)
            $scope = [Security.Cryptography.DataProtectionScope]::CurrentUser
            $clear = [Security.Cryptography.ProtectedData]::Unprotect($bytes, $purpose, $scope)
            if ($clear.Length -ne 32 -or ($clear -ne 23).Count) { throw 'unexpected data' }
            $other = [Security.Cryptography.ProtectedData]::Protect([byte[]](99,0,61), $purpose, $scope)
            [Console]::Write($other -join ',')
        "#])
        .env("NATIVEKIT_SAMPLE", protected.iter().map(u8::to_string).collect::<Vec<_>>().join(","))
        .output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let bytes: Vec<u8> = std::str::from_utf8(&result.stdout)
        .unwrap()
        .trim()
        .split(',')
        .map(|b| b.parse().unwrap())
        .collect();
    assert_eq!(
        open(&context, &bytes, LIMITS).unwrap().as_bytes(),
        &[99, 0, 61]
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
