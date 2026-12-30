// SPDX-License-Identifier: GPL-3.0-only
//! Everything that can go wrong talking to AdGuard Home, sorted into what the user can act on (AghError.kt).

use crate::i18n::{f, t};

#[derive(Debug, Clone, PartialEq)]
pub enum AghError {
    /// No route, DNS failure, refused or timed out.
    Unreachable,
    /// A change went out and no answer came: it may have been carried out.
    NoAnswer,
    /// The certificate isn't trusted by the phone and hasn't been pinned.
    UntrustedCertificate,
    /// The server now presents a different certificate from the pinned one.
    PinMismatch,
    /// 401: wrong username or password.
    Unauthorized,
    /// The saved password can't be opened any more, though the keyring answered and AdCtrl is unlocked. Nothing was sent: an empty
    /// password would count as a wrong one on the server.
    PasswordDamaged,
    /// No password is saved for this server (yet: it came with imported settings). Nothing was sent.
    PasswordMissing,
    /// 403 or 429 to the status itself, with its wording: the sign-in is wrong (older versions), or the address is blocked for a while.
    SignInRefused(Option<String>),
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
    /// AdGuard Home answered without something AdCtrl has to know before a change. That is never taken for "empty".
    Incomplete,
    /// What the change is about was removed or renamed on the server meanwhile; nothing was changed.
    Gone,
    /// Only listed clients may use AdGuard Home and this is the last one: without it the list is empty, and then everybody may.
    LastAllowed,
    /// The custom rules aren't the ones the editor was opened with any more; nothing was saved.
    RulesChanged,
    /// The keyring, which keeps the password, didn't answer; nothing was sent.
    Keyring,
    /// Any other error status, with AdGuard Home's text.
    Server(u16, Option<String>),
}

impl std::fmt::Display for AghError {
    fn fmt(&self, fm: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(fm, "{self:?}")
    }
}
impl std::error::Error for AghError {}

/// AdGuard Home's own words about an error, readable: a JSON body's "message" (or "error"), never a
/// web page, at most 300 characters.
fn clean_detail(d: &str) -> Option<String> {
    let d = d.trim();
    if d.is_empty() || d.starts_with('<') {
        return None;
    }
    let text = if d.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(d).ok()?;
        ["message", "error", "msg"].iter().find_map(|k| v.get(*k).and_then(|x| x.as_str()).map(str::to_string))?
    } else {
        d.to_string()
    };
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(if text.chars().count() > 300 { format!("{}…", text.chars().take(300).collect::<String>()) } else { text.to_string() })
}

impl AghError {
    /// A message the user can act on; [host] names the server.
    pub fn message(&self, host: &str) -> String {
        let base = match self {
            AghError::Unreachable => f("Can't reach {host}. Check the address and that your phone is on a network that can reach it.", &[("host", &host)]),
            AghError::NoAnswer => f("{host} gave no answer, so it isn't known whether this was done. Refresh and look first.", &[("host", &host)]),
            AghError::UntrustedCertificate => f("The certificate of {host} isn't trusted.", &[("host", &host)]),
            AghError::PinMismatch => f("{host} presents a different certificate from the one you trusted. AdCtrl stopped connecting to protect your password.", &[("host", &host)]),
            AghError::Unauthorized => t("Wrong username or password. After several wrong passwords (5 by default), AdGuard Home blocks sign-ins from your address for a while (15 minutes by default), even with the right password.").into(),
            AghError::SignInRefused(_) => t("AdGuard Home refuses this sign-in. The username or password is wrong, or it blocks your address for a while after several wrong ones (15 minutes by default). AdCtrl doesn't keep trying: wait, then try again.").into(),
            AghError::PasswordDamaged => t("The saved sign-in for this server can't be read any more. Enter it again.").into(),
            AghError::PasswordMissing => t("No password is saved for this server on this phone. Enter it to sign in.").into(),
            AghError::Forbidden(_) => t("AdGuard Home refused this request.").into(),
            AghError::NotAdGuard => f("{host} answered, but not like AdGuard Home. Check the address and port: it's the one you open AdGuard Home's web interface on.", &[("host", &host)]),
            AghError::Redirect(None) => f("{host} answered with a redirect. AdCtrl never follows redirects, so enter the address AdGuard Home actually runs on (often its https:// address).", &[("host", &host)]),
            AghError::Redirect(Some(to)) => f("{host} redirects to {to}. AdCtrl never follows redirects, so enter that address instead (often the https:// one).", &[("host", &host), ("to", to)]),
            AghError::TooOld(v) => f("This server runs AdGuard Home {version}. AdCtrl needs {minimum} or newer: update AdGuard Home, then tap Retry.", &[("version", v), ("minimum", &"v0.107.37")]),
            AghError::CleartextRefused => f("AdCtrl won't use plain HTTP for {host}: it's only allowed for addresses on your own network or Tailscale, with the server's HTTP switch on.", &[("host", &host)]),
            AghError::BlockedHost => t("AdCtrl only connects to the servers you added, so this request wasn't sent.").into(),
            AghError::ReadOnly => t("This server is in read-only mode, so nothing was changed. Turn read-only mode off to make changes.").into(),
            AghError::Cancelled => t("Cancelled: the change wasn't confirmed with your fingerprint or app PIN, so nothing was sent.").into(),
            AghError::Keyring => t("This phone's keyring isn't answering, so the password of this server can't be read. It's still there. Try again.").to_string(),
            AghError::TimedPauseUnsupported => f("{host} can't pause protection for a set time. Choose \"Until I turn it back on\" instead.", &[("host", &host)]),
            AghError::Incomplete => f("{host} gave an incomplete answer, so nothing was changed.", &[("host", &host)]),
            AghError::Gone => t("This was removed or renamed on the server meanwhile. Nothing was changed.").into(),
            AghError::LastAllowed => t("This is the only client that may use AdGuard Home. Without it the list would be empty, and then every device could use AdGuard Home. Nothing was changed.").into(),
            AghError::RulesChanged => t("The rules on the server have changed").into(),
            AghError::Server(code, _) => f("AdGuard Home returned an error ({code}).", &[("code", code)]),
        };
        let detail = match self {
            AghError::Forbidden(d) | AghError::SignInRefused(d) | AghError::Server(_, d) => d.clone(),
            _ => None,
        };
        match detail.as_deref().and_then(clean_detail) {
            Some(d) => format!("{base}\n\n{d}"),
            None => base,
        }
    }

    /// Errors that say something about the whole connection (shown in the banner).
    pub fn affects_connection(&self) -> bool {
        !matches!(self, AghError::NoAnswer | AghError::ReadOnly | AghError::Cancelled | AghError::Server(..) | AghError::Forbidden(_) | AghError::TimedPauseUnsupported | AghError::Incomplete | AghError::Gone | AghError::LastAllowed | AghError::RulesChanged)
    }
}

/// What a change on several servers says about the ones where it didn't work (`some`, a translated text with
/// {servers}) and the ones that gave no answer.
pub fn failed_on_some(some: &'static str, failed: &[(crate::data::servers::Server, AghError)]) -> String {
    let names = |unknown: bool| failed.iter().filter(|(_, e)| (*e == AghError::NoAnswer) == unknown).map(|(s, _)| s.name.as_str()).collect::<Vec<_>>().join(", ");
    let (sure, unknown) = (names(false), names(true));
    let some = f(some, &[("servers", &sure)]);
    match (sure.is_empty(), unknown.is_empty()) {
        (_, true) => some,
        (true, false) => AghError::NoAnswer.message(&unknown),
        (false, false) => format!("{some}. {}", AghError::NoAnswer.message(&unknown)),
    }
}

#[cfg(test)]
mod tests {
    use super::clean_detail;

    #[test]
    fn servers_without_an_answer_arent_called_failed() {
        use super::{AghError, failed_on_some};
        let s = |n: &str, e: AghError| (crate::data::servers::Server { name: n.into(), ..Default::default() }, e);
        let on = "Couldn't change protection on: {servers}";
        assert_eq!(failed_on_some(on, &[s("A", AghError::Unreachable), s("B", AghError::ReadOnly)]), "Couldn't change protection on: A, B");
        assert_eq!(failed_on_some(on, &[s("A", AghError::NoAnswer)]), "A gave no answer, so it isn't known whether this was done. Refresh and look first.");
        assert_eq!(failed_on_some(on, &[s("A", AghError::NoAnswer), s("B", AghError::Unreachable)]), "Couldn't change protection on: B. A gave no answer, so it isn't known whether this was done. Refresh and look first.");
    }

    #[test]
    fn details_are_readable() {
        assert_eq!(clean_detail(r#"{"message":"mock failure"}"#).as_deref(), Some("mock failure"));
        assert_eq!(clean_detail("control: invalid upstream\n").as_deref(), Some("control: invalid upstream"));
        assert_eq!(clean_detail("<html><body>502 Bad Gateway</body></html>"), None);
        assert_eq!(clean_detail(r#"{"other": 1}"#), None);
        assert_eq!(clean_detail("   "), None);
        assert_eq!(clean_detail(&"é".repeat(400)).map(|s| s.chars().count()), Some(301));
    }
}
