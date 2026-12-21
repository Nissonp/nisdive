use serde::{Deserialize, Serialize};

use crate::text::contains_bounded;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyCategory {
    Banking,
    Healthcare,
    PasswordManager,
}

impl PrivacyCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Banking => "banking",
            Self::Healthcare => "healthcare",
            Self::PasswordManager => "password_manager",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMatchKind {
    Process,
    Title,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrivacyView {
    pub id: String,
    pub category: String,
    pub kind: String,
    pub pattern: String,
    pub locked: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct SeedRule {
    pub id: &'static str,
    pub category: PrivacyCategory,
    pub processes: &'static [&'static str],
    pub titles: &'static [&'static str],
}

/// Permanent never-capture rules.
///
/// Patterns are matched with word boundaries. Seeded rules cannot be removed
/// by a lane, a model, or a confirmation token.
pub fn seed_rules() -> &'static [SeedRule] {
    SEED
}

const SEED: &[SeedRule] = &[
    SeedRule {
        id: "seed.clinical.ehr",
        category: PrivacyCategory::Healthcare,
        processes: &[
            "mychart",
            "mychart.exe",
            "epic",
            "epic.exe",
            "hyperspace",
            "hyperspace.exe",
            "cerner",
            "cerner.exe",
            "powerchart",
            "powerchart.exe",
            "athenahealth",
            "athenahealth.exe",
            "athenanet",
            "eclinicalworks",
            "eclinicalworks.exe",
            "practicefusion",
            "practicefusion.exe",
            "allscripts",
            "allscripts.exe",
            "meditech",
            "meditech.exe",
        ],
        titles: &[
            "patient portal",
            "mychart",
            "my chart",
            "electronic health record",
            "health record",
            "epic hyperspace",
            "epic systems",
            "cerner",
            "powerchart",
            "athenahealth",
            "athenaone",
            "eclinicalworks",
            "practice fusion",
            "nextgen healthcare",
            "allscripts",
            "meditech",
            "ehr portal",
        ],
    },
    SeedRule {
        id: "seed.pm.1password",
        category: PrivacyCategory::PasswordManager,
        processes: &["1password", "1password.exe"],
        titles: &["1password"],
    },
    SeedRule {
        id: "seed.pm.bitwarden",
        category: PrivacyCategory::PasswordManager,
        processes: &["bitwarden", "bitwarden.exe"],
        titles: &["bitwarden"],
    },
    SeedRule {
        id: "seed.pm.keepass",
        category: PrivacyCategory::PasswordManager,
        processes: &["keepass", "keepass.exe", "keepassxc", "keepassxc.exe"],
        titles: &["keepass", "keepassxc"],
    },
    SeedRule {
        id: "seed.pm.lastpass",
        category: PrivacyCategory::PasswordManager,
        processes: &["lastpass", "lastpass.exe"],
        titles: &["lastpass"],
    },
    SeedRule {
        id: "seed.pm.dashlane",
        category: PrivacyCategory::PasswordManager,
        processes: &["dashlane", "dashlane.exe"],
        titles: &["dashlane"],
    },
    SeedRule {
        id: "seed.pm.keeper",
        category: PrivacyCategory::PasswordManager,
        processes: &["keeperpasswordmanager", "keeperpasswordmanager.exe"],
        titles: &["keeper password", "keeperpassword"],
    },
    SeedRule {
        id: "seed.pm.enpass",
        category: PrivacyCategory::PasswordManager,
        processes: &["enpass", "enpass.exe"],
        titles: &["enpass"],
    },
    SeedRule {
        id: "seed.pm.nordpass",
        category: PrivacyCategory::PasswordManager,
        processes: &["nordpass", "nordpass.exe"],
        titles: &["nordpass"],
    },
    SeedRule {
        id: "seed.pm.roboform",
        category: PrivacyCategory::PasswordManager,
        processes: &["roboform", "roboform.exe"],
        titles: &["roboform"],
    },
    SeedRule {
        id: "seed.pm.protonpass",
        category: PrivacyCategory::PasswordManager,
        processes: &["protonpass", "proton pass.exe"],
        titles: &["proton pass"],
    },
    SeedRule {
        id: "seed.pm.generic",
        category: PrivacyCategory::PasswordManager,
        processes: &["pwsafe", "pwsafe.exe", "msecure", "msecure.exe"],
        titles: &["password safe", "sticky password", "password manager"],
    },
    SeedRule {
        id: "seed.bank.bofa",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &["bank of america", "bankofamerica"],
    },
    SeedRule {
        id: "seed.bank.chase",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &["chase bank", "chase.com", "jpmorgan"],
    },
    SeedRule {
        id: "seed.bank.wellsfargo",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &["wells fargo", "wellsfargo"],
    },
    SeedRule {
        id: "seed.bank.capitalone",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &["capital one", "capitalone"],
    },
    SeedRule {
        id: "seed.bank.citi",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &["citibank", "citi.com", "citi bank"],
    },
    SeedRule {
        id: "seed.bank.amex",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &["american express", "americanexpress"],
    },
    SeedRule {
        id: "seed.bank.paypal",
        category: PrivacyCategory::Banking,
        processes: &["paypal", "paypal.exe"],
        titles: &["paypal"],
    },
    SeedRule {
        id: "seed.bank.venmo",
        category: PrivacyCategory::Banking,
        processes: &["venmo", "venmo.exe"],
        titles: &["venmo"],
    },
    SeedRule {
        id: "seed.bank.zelle",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &["zelle"],
    },
    SeedRule {
        id: "seed.bank.cashapp",
        category: PrivacyCategory::Banking,
        processes: &["cashapp", "cashapp.exe"],
        titles: &["cash app", "cashapp"],
    },
    SeedRule {
        id: "seed.bank.brokerage",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &[
            "charles schwab",
            "schwab.com",
            "fidelity investments",
            "fidelity.com",
            "vanguard.com",
            "etrade",
        ],
    },
    SeedRule {
        id: "seed.bank.retail",
        category: PrivacyCategory::Banking,
        processes: &[],
        titles: &[
            "navy federal",
            "us bank",
            "usbank",
            "pnc bank",
            "pnc.com",
            "td bank",
            "truist",
            "regions bank",
            "fifth third",
            "citizens bank",
            "huntington bank",
            "keybank",
            "ally bank",
            "goldman sachs",
            "hsbc",
            "barclays",
            "santander bank",
            "discover bank",
            "chime.com",
            "sofi.com",
            "coinbase",
            "online banking",
        ],
    },
];

pub fn seed_views() -> Vec<PrivacyView> {
    let mut views = Vec::new();
    for rule in seed_rules() {
        for pattern in rule.processes {
            views.push(view(rule, PrivacyMatchKind::Process, pattern, true));
        }
        for pattern in rule.titles {
            views.push(view(rule, PrivacyMatchKind::Title, pattern, true));
        }
    }
    views
}

fn view(rule: &SeedRule, kind: PrivacyMatchKind, pattern: &str, locked: bool) -> PrivacyView {
    PrivacyView {
        id: rule.id.to_string(),
        category: rule.category.as_str().to_string(),
        kind: match kind {
            PrivacyMatchKind::Process => "process".into(),
            PrivacyMatchKind::Title => "title".into(),
        },
        pattern: pattern.to_string(),
        locked,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyHit {
    pub rule_id: String,
}

pub fn match_seed(process: &str, title: &str) -> Option<PrivacyHit> {
    for rule in seed_rules() {
        if rule_matches(rule, process, title) {
            return Some(PrivacyHit {
                rule_id: rule.id.to_string(),
            });
        }
    }
    None
}

fn rule_matches(rule: &SeedRule, process: &str, title: &str) -> bool {
    rule.processes.iter().any(|p| contains_bounded(process, p))
        || rule.titles.iter().any(|p| contains_bounded(title, p))
}

#[cfg(test)]
mod tests {
    use super::{match_seed, seed_rules, PrivacyCategory};

    #[test]
    fn seed_covers_the_three_required_categories() {
        let rules = seed_rules();
        assert!(rules.iter().any(|r| r.category == PrivacyCategory::Banking));
        assert!(rules
            .iter()
            .any(|r| r.category == PrivacyCategory::Healthcare));
        assert!(rules
            .iter()
            .any(|r| r.category == PrivacyCategory::PasswordManager));
    }

    #[test]
    fn preseeded_windows_match_and_lookalikes_do_not() {
        assert_eq!(
            match_seed("MyChart.exe", "Calendar")
                .unwrap()
                .rule_id,
            "seed.clinical.ehr"
        );
        assert_eq!(
            match_seed("chrome.exe", "Patient Portal — Schedule")
                .unwrap()
                .rule_id,
            "seed.clinical.ehr"
        );
        assert!(match_seed("1Password.exe", "Vault").is_some());
        assert!(match_seed("Bitwarden.exe", "").is_some());
        assert!(match_seed("KeePassXC.exe", "Database").is_some());
        assert!(match_seed("msedge.exe", "Bank of America - Sign in").is_some());
        assert!(match_seed("chrome.exe", "Chase Bank - Credit Card").is_some());
        assert!(match_seed("chrome.exe", "Wells Fargo - Accounts").is_some());
        assert!(match_seed("paypal.exe", "Home").is_some());
        assert!(match_seed("notepad.exe", "embankment photos").is_none());
        assert!(match_seed("notepad.exe", "citation draft").is_none());
        assert!(match_seed("notepad.exe", "the chaser").is_none());
        assert!(match_seed("notepad.exe", "epic fail").is_none());
        assert!(match_seed("notepad.exe", "Untitled").is_none());
    }
}
