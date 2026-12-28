//! Player service request and response types shared by the client and the dedicated server.
//! Disable the default client feature to use the contracts without HTTP or local storage.

#![warn(missing_docs)]

pub mod api;
#[cfg(feature = "client")]
pub mod services;

#[cfg(test)]
mod tests;
