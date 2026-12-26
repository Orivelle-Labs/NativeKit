//! Small, independently selectable primitives for native applications.
//!
//! Enable only the features you use. The default build has no dependencies.
//! The host application owns the UI event loop, data formats and lifecycle.

#![deny(missing_docs)]

#[cfg(all(
    feature = "filesystem",
    any(windows, target_os = "macos", target_os = "linux")
))]
pub mod filesystem;
#[cfg(feature = "geometry")]
pub mod geometry;
#[cfg(feature = "locking")]
pub mod locking;
#[cfg(feature = "protection")]
pub mod protection;

// Compile the public quick start with the same crate that consumers link.
#[cfg(all(doctest, feature = "geometry"))]
#[doc = include_str!("../README.md")]
mod quick_start {}
