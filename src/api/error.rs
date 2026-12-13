// SPDX-License-Identifier: GPL-3.0-only
//! Everything that can go wrong talking to AdGuard Home, sorted into what the user can act on (AghError.kt).

use crate::i18n::{f, t};

#[derive(Debug, Clone, PartialEq)]
pub enum AghError {
    /// No route, DNS failure, refused or timed out.
    Unreachable,
    /// The certificate isn't trusted by the phone and hasn't been pinned.
    UntrustedCertificate,
    /// The server now presents a different certificate from the pinned one.
    PinMismatch,
    /// 401: wrong username or password.
    Unauthorized,
    /// 403, with AdGuard Home's own wording.
    Forbidden(Option<String>),
    /// The address answered, but not like AdGuard Home's API.
    NotAdGuard,
    /// A redirect (never followed), with the host it points to.
    Redirect(Option<String>),
    /// AdGuard Home is older than AdCtrl supports.
    TooOld(String),
    /// Plain HTTP to an address outside the user's own network, or without the server's HTTP switch.
    CleartextRefused,
    /// A request to a host that isn't a configured server; stopped before it was sent.
    BlockedHost,
    /// The server is in read-only mode; nothing was sent.
    ReadOnly,
    /// "Confirm changes" wasn't confirmed; nothing was sent.
    Cancelled,
    /// This AdGuard Home can't pause protection for a set time.
    TimedPauseUnsupported,
    /// Any other error status, with AdGuard Home's text.
    Server(u16, Option<String>),
}

impl std::fmt::Display for AghError {
    fn fmt(&self, fm: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(fm, "{self:?}")
    }
}
impl std::error::Error for AghError {}

impl AghError {
    /// A message the user can act on; [host] names the server.
    pub fn message(&self, host: &str) -> String {
        let base = match self {
            AghError::Unreachable => f("Can't reach {host}. Check the address and that your phone is on a network that can reach it.", &[("host", &host)]),
            AghError::UntrustedCertificate => f("The certificate of {host} isn't trusted.", &[("host", &host)]),
            AghError::PinMismatch => f("{host} presents a different certificate from the one you trusted. AdCtrl stopped connecting to protect your password.", &[("host", &host)]),
            AghError::Unauthorized => t("Wrong username or password. After several wrong passwords (5 by default), AdGuard Home blocks sign-ins from your address for a while (15 minutes by default), even with the right password.").into(),
            AghError::Forbidden(_) => t("AdGuard Home refused this request.").into(),
            AghError::NotAdGuard => f("{host} answered, but not like AdGuard Home. Check the address and port: it's the one you open AdGuard Home's web interface on.", &[("host", &host)]),
            AghError::Redirect(None) => f("{host} answered with a redirect. AdCtrl never follows redirects, so enter the address AdGuard Home actually runs on (often its https:// address).", &[("host", &host)]),
            AghError::Redirect(Some(to)) => f("{host} redirects to {to}. AdCtrl never follows redirects, so enter that address instead (often the https:// one).", &[("host", &host), ("to", to)]),
            AghError::TooOld(v) => f("This server runs AdGuard Home {version}. AdCtrl needs {minimum} or newer: update AdGuard Home, then tap Retry.", &[("version", v), ("minimum", &"v0.107.37")]),
            AghError::CleartextRefused => f("AdCtrl won't use plain HTTP for {host}: it's only allowed for addresses on your own network or Tailscale, with the server's HTTP switch on.", &[("host", &host)]),
            AghError::BlockedHost => t("AdCtrl only connects to the servers you added, so this request wasn't sent.").into(),
            AghError::ReadOnly => t("This server is in read-only mode, so nothing was changed. Turn read-only mode off to make changes.").into(),
            AghError::Cancelled => t("Cancelled: the change wasn't confirmed with your fingerprint or app PIN, so nothing was sent.").into(),
            AghError::TimedPauseUnsupported => f("{host} can't pause protection for a set time. Choose \"Until I turn it back on\" instead.", &[("host", &host)]),
            AghError::Server(code, _) => f("AdGuard Home returned an error ({code}).", &[("code", code)]),
        };
        let detail = match self {
            AghError::Forbidden(d) | AghError::Server(_, d) => d.clone(),
            _ => None,
        };
        match detail {
            Some(d) if !d.trim().is_empty() => format!("{base}\n\n{d}"),
            _ => base,
        }
    }

    /// Errors that say something about the whole connection (shown in the banner).
    pub fn affects_connection(&self) -> bool {
        !matches!(self, AghError::ReadOnly | AghError::Cancelled | AghError::Server(..) | AghError::Forbidden(_) | AghError::TimedPauseUnsupported)
    }
}
