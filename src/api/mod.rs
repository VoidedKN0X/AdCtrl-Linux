// SPDX-License-Identifier: GPL-3.0-only
//! AdGuard Home's REST API (/control/…), as the Android app uses it (data/api).

pub mod careful;
pub mod client;
pub mod error;
pub mod models;
pub mod signin;
pub mod tls;
pub mod version;

pub use client::AghClient;
pub use error::{AghError, failed_on_some};
pub use version::AghVersion;
