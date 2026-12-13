// SPDX-License-Identifier: GPL-3.0-only
//! An AdGuard Home version and the API features it has (AghVersion.kt, from openapi/CHANGELOG.md).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AghVersion {
    pub raw: String,
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub known: bool,
}

impl AghVersion {
    /// "v0.107.79" (and pre-releases); a version that can't be read counts as new enough for everything.
    pub fn parse(raw: &str) -> Self {
        let digits: Vec<u32> = raw
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .take(3)
            .filter_map(|s| s.parse().ok())
            .collect();
        // Only "a.b.c" counts: find three dot-separated numbers.
        let ok = digits.len() == 3 && raw.contains('.');
        if !ok {
            return Self { raw: raw.into(), major: 0, minor: 0, patch: 0, known: false };
        }
        Self { raw: raw.into(), major: digits[0], minor: digits[1], patch: digits[2], known: true }
    }

    fn at_least(&self, patch: u32) -> bool {
        !self.known || (self.major, self.minor, self.patch) >= (0, 107, patch)
    }
    pub fn supported(&self) -> bool { self.at_least(37) }
    pub fn protection_duration(&self) -> bool { self.at_least(27) }
    pub fn dhcp_update_lease(&self) -> bool { self.at_least(39) }
    pub fn load_balance_mode(&self) -> bool { self.at_least(44) }
    pub fn clients_search(&self) -> bool { self.at_least(56) }
    pub fn check_host_client(&self) -> bool { self.at_least(58) }
    pub fn cache_toggle(&self) -> bool { self.at_least(64) }
    pub fn rewrite_toggle(&self) -> bool { self.at_least(68) }
    pub fn stats_recent(&self) -> bool { self.at_least(72) }
    pub fn querylog_reason(&self) -> bool { self.at_least(77) }
    pub fn bootstrap_comments(&self) -> bool { self.at_least(79) }
}
