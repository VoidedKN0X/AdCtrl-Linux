// SPDX-License-Identifier: GPL-3.0-only
//! What AdCtrl does with AdGuard Home's data, without any UI: rules, syntax checks, client pauses,
//! copying settings between servers, the attention list and the repositories' API calls.

pub mod attention;
pub mod dns_server;
pub mod known_lists;
pub mod ops;
pub mod psl;
pub mod rules;
pub mod sync;
pub mod syntax;
pub mod user_rules;
