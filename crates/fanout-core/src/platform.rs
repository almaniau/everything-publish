//! Supported platforms and their static OAuth characteristics.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Every platform the app knows about, including ones that are manual-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformId {
    Bluesky,
    Mastodon,
    Youtube,
    FacebookPage,
    Instagram,
    Tiktok,
    Linkedin,
    X,
}

/// How the loopback OAuth redirect port is chosen for a platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedirectMode {
    /// Any free port per attempt (RFC 8252 section 7.3).
    Random,
    /// A port the user pre-registered in the platform's developer console.
    Fixed,
    /// The platform has no OAuth flow in this app.
    None,
}

impl PlatformId {
    pub const ALL: [PlatformId; 8] = [
        PlatformId::Bluesky,
        PlatformId::Mastodon,
        PlatformId::Youtube,
        PlatformId::FacebookPage,
        PlatformId::Instagram,
        PlatformId::Tiktok,
        PlatformId::Linkedin,
        PlatformId::X,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            PlatformId::Bluesky => "bluesky",
            PlatformId::Mastodon => "mastodon",
            PlatformId::Youtube => "youtube",
            PlatformId::FacebookPage => "facebook_page",
            PlatformId::Instagram => "instagram",
            PlatformId::Tiktok => "tiktok",
            PlatformId::Linkedin => "linkedin",
            PlatformId::X => "x",
        }
    }

    /// Default redirect mode, from the December 2026 platform research (PLAN.md section 5.4).
    pub fn default_redirect_mode(self) -> RedirectMode {
        match self {
            PlatformId::Youtube | PlatformId::Tiktok | PlatformId::Bluesky => RedirectMode::Random,
            PlatformId::FacebookPage | PlatformId::Linkedin | PlatformId::Mastodon => RedirectMode::Fixed,
            PlatformId::X | PlatformId::Instagram => RedirectMode::None,
        }
    }

    /// Whether the user must supply their own developer-app client ID.
    pub fn requires_client_id(self) -> bool {
        !self.is_manual_only() && !matches!(self, PlatformId::Bluesky | PlatformId::Mastodon)
    }

    /// Whether the platform's token endpoint needs a client secret for this app type.
    pub fn requires_client_secret(self) -> bool {
        self.requires_client_id()
    }

    /// Whether the credential is scoped to a specific server (Mastodon instance).
    pub fn requires_instance_url(self) -> bool {
        self == PlatformId::Mastodon
    }

    /// Platforms used through Assisted Manual mode: Fanout prepares the post and the user posts
    /// it. X has no free API; Instagram's API needs a Business account and a Facebook Page.
    pub fn is_manual_only(self) -> bool {
        matches!(self, PlatformId::X | PlatformId::Instagram)
    }

    /// Whether the app offers the platform at all. Facebook Pages were dropped on 2026-12-12;
    /// the id stays so stored rows still parse.
    pub fn is_offered(self) -> bool {
        self != PlatformId::FacebookPage
    }
}

impl fmt::Display for PlatformId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlatformId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        PlatformId::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| format!("unknown platform: {s:?}"))
    }
}

impl RedirectMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RedirectMode::Random => "random",
            RedirectMode::Fixed => "fixed",
            RedirectMode::None => "none",
        }
    }
}

impl FromStr for RedirectMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "random" => Ok(RedirectMode::Random),
            "fixed" => Ok(RedirectMode::Fixed),
            "none" => Ok(RedirectMode::None),
            other => Err(format!("unknown redirect mode: {other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instagram_is_assisted_manual_and_needs_no_developer_app() {
        let ig = PlatformId::Instagram;
        assert!(ig.is_manual_only());
        assert!(!ig.requires_client_id() && !ig.requires_client_secret());
        assert_eq!(ig.default_redirect_mode(), RedirectMode::None);
    }

    #[test]
    fn facebook_pages_are_no_longer_offered() {
        for p in PlatformId::ALL {
            assert_eq!(p.is_offered(), p != PlatformId::FacebookPage, "{p}");
        }
    }

    #[test]
    fn string_round_trip_for_every_platform() {
        for p in PlatformId::ALL {
            assert_eq!(p.as_str().parse::<PlatformId>(), Ok(p));
            assert_eq!(p.to_string(), p.as_str());
        }
    }

    #[test]
    fn serde_uses_the_same_names_as_storage() {
        for p in PlatformId::ALL {
            let json = serde_json::to_string(&p).expect("serializes");
            assert_eq!(json, format!("\"{}\"", p.as_str()));
        }
    }

    #[test]
    fn unknown_platform_is_rejected() {
        assert!("myspace".parse::<PlatformId>().is_err());
        assert!("".parse::<PlatformId>().is_err());
    }

    #[test]
    fn redirect_modes_match_platform_research() {
        use PlatformId::*;
        assert_eq!(Youtube.default_redirect_mode(), RedirectMode::Random);
        assert_eq!(Tiktok.default_redirect_mode(), RedirectMode::Random);
        assert_eq!(Bluesky.default_redirect_mode(), RedirectMode::Random);
        assert_eq!(FacebookPage.default_redirect_mode(), RedirectMode::Fixed);
        assert_eq!(Instagram.default_redirect_mode(), RedirectMode::None);
        assert_eq!(Linkedin.default_redirect_mode(), RedirectMode::Fixed);
        assert_eq!(Mastodon.default_redirect_mode(), RedirectMode::Fixed);
        assert_eq!(X.default_redirect_mode(), RedirectMode::None);
    }

    #[test]
    fn credential_requirements() {
        use PlatformId::*;
        // Bluesky uses a loopback client id; Mastodon registers itself per instance.
        assert!(!Bluesky.requires_client_id());
        assert!(!Mastodon.requires_client_id());
        assert!(!Instagram.requires_client_id());
        for p in [Youtube, FacebookPage, Tiktok, Linkedin] {
            assert!(p.requires_client_id(), "{p} needs a BYO client id");
            assert!(p.requires_client_secret(), "{p} token endpoint needs a secret");
        }
        assert!(Mastodon.requires_instance_url());
        assert!(!Youtube.requires_instance_url());
    }

    #[test]
    fn x_and_instagram_are_manual_only() {
        for p in PlatformId::ALL {
            assert_eq!(
                p.is_manual_only(),
                matches!(p, PlatformId::X | PlatformId::Instagram),
                "{p}"
            );
        }
    }

    #[test]
    fn redirect_mode_round_trip() {
        for m in [RedirectMode::Random, RedirectMode::Fixed, RedirectMode::None] {
            assert_eq!(m.as_str().parse::<RedirectMode>(), Ok(m));
        }
        assert!("sometimes".parse::<RedirectMode>().is_err());
    }
}
