//! Static platform facts shown in the setup wizard. Sourced from PLAN.md
//! section 4 (researched 2026-12-10); Phase 0 verification may revise them.

use crate::platform::{PlatformId, RedirectMode};
use serde::Serialize;

/// Free-tier verdict from the feasibility research.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// (a) Fully supported free.
    Full,
    /// (b) Supported with limitations (private-only, draft-only, quota, scope).
    Limited,
    /// (c) Not feasible free; Assisted Manual only.
    ManualOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformInfo {
    pub id: PlatformId,
    pub label: &'static str,
    pub verdict: Verdict,
    /// One-line free-tier reality for the wizard card.
    pub summary: &'static str,
    pub requires_client_id: bool,
    pub requires_client_secret: bool,
    pub requires_instance_url: bool,
    pub redirect_mode: RedirectMode,
    /// Date the facts were last checked, ISO 8601.
    pub verified_on: &'static str,
}

const VERIFIED_ON: &str = "2026-12-10";

pub fn info(p: PlatformId) -> PlatformInfo {
    use PlatformId::*;
    let (label, verdict, summary) = match p {
        Bluesky => (
            "Bluesky",
            Verdict::Full,
            "Free. Videos up to 10 minutes and 300 MB. Verify your email before the first upload. Reconnect every 2 weeks.",
        ),
        Mastodon => (
            "Mastodon",
            Verdict::Full,
            "Free. Limits depend on your server (default 99 MB video, 500 characters).",
        ),
        Youtube => (
            "YouTube",
            Verdict::Full,
            "Free. About 100 uploads per day per Google project. Set your OAuth app to In production or sign-ins expire after 7 days.",
        ),
        FacebookPage => (
            "Facebook Page",
            Verdict::Full,
            "Free for Pages you manage, with your Meta app left in Development mode. Personal profiles are not supported.",
        ),
        Instagram => (
            "Instagram",
            Verdict::ManualOnly,
            "No setup and no account changes. Fanout prepares each post; you click Share on Instagram.",
        ),
        Tiktok => (
            "TikTok",
            Verdict::Limited,
            "Videos go to your TikTok app as drafts; you finish posting from your phone.",
        ),
        Linkedin => (
            "LinkedIn",
            Verdict::Limited,
            "Personal profile only. You must reconnect every 60 days. Company Pages need LinkedIn approval.",
        ),
        X => (
            "X",
            Verdict::ManualOnly,
            "No free API since February 2026. Fanout prepares the file and caption; you post it yourself.",
        ),
    };
    PlatformInfo {
        id: p,
        label,
        verdict,
        summary,
        requires_client_id: p.requires_client_id(),
        requires_client_secret: p.requires_client_secret(),
        requires_instance_url: p.requires_instance_url(),
        redirect_mode: p.default_redirect_mode(),
        verified_on: VERIFIED_ON,
    }
}

/// Every offered platform in wizard order: fully supported first.
pub fn all() -> Vec<PlatformInfo> {
    let mut all: Vec<PlatformInfo> = PlatformId::ALL
        .into_iter()
        .filter(|p| p.is_offered())
        .map(info)
        .collect();
    all.sort_by_key(|i| match i.verdict {
        Verdict::Full => 0,
        Verdict::Limited => 1,
        Verdict::ManualOnly => 2,
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_platform_has_an_entry_consistent_with_platform_rules() {
        let all = all();
        assert_eq!(
            all.len(),
            PlatformId::ALL.len() - 1,
            "every platform but Facebook Pages"
        );
        assert!(all.iter().all(|i| i.id != PlatformId::FacebookPage));
        for p in PlatformId::ALL.into_iter().filter(|p| p.is_offered()) {
            let i = info(p);
            assert_eq!(i.id, p);
            assert!(!i.label.is_empty() && !i.summary.is_empty());
            assert_eq!(i.requires_client_id, p.requires_client_id());
            assert_eq!(i.requires_client_secret, p.requires_client_secret());
            assert_eq!(i.requires_instance_url, p.requires_instance_url());
            assert_eq!(i.redirect_mode, p.default_redirect_mode());
            assert_eq!(i.verified_on, "2026-12-10");
            assert!(all.contains(&i));
        }
    }

    #[test]
    fn verdicts_match_feasibility_research() {
        use PlatformId::*;
        for p in [Bluesky, Mastodon, Youtube] {
            assert_eq!(info(p).verdict, Verdict::Full, "{p}");
        }
        for p in [Tiktok, Linkedin] {
            assert_eq!(info(p).verdict, Verdict::Limited, "{p}");
        }
        assert!(info(Tiktok).summary.contains("drafts"), "{}", info(Tiktok).summary);
        assert_eq!(info(X).verdict, Verdict::ManualOnly);
        assert_eq!(info(Instagram).verdict, Verdict::ManualOnly);
        assert!(
            info(Instagram).summary.contains("No setup"),
            "{}",
            info(Instagram).summary
        );
    }

    #[test]
    fn wizard_order_is_by_verdict() {
        let rank = |v: Verdict| match v {
            Verdict::Full => 0,
            Verdict::Limited => 1,
            Verdict::ManualOnly => 2,
        };
        let ranks: Vec<u8> = all().iter().map(|i| rank(i.verdict)).collect();
        let mut sorted = ranks.clone();
        sorted.sort();
        assert_eq!(ranks, sorted);
    }
}
