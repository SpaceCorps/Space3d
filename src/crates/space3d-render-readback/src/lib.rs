//! GPU transfers from renderer-owned resources into CPU-visible statistics and images.
//! The caller decides when to poll the device and when to wait for a capture.

pub mod capture;
pub mod culling;
