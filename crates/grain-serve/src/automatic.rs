//! What grain does of its own, for an operator who cannot watch the
//! queues: actions taken at once and undone by negating them
//! ([`crate::index::automatic`]). A record reported by enough established
//! accounts is hidden as the last report arrives
//! ([`crate::moderation::create_report`]); an account whose records grain
//! labelled `porn` or `sexual` often enough is labelled itself, as a
//! loop that reads grain's new labels finds it ([`start`]). An admin reads
//! every action, and the holds of known-CSAM matches, with
//! `social.grain.admin.listAutomaticActions`.
//!
//! When the rules act ([`Rules`]) is the environment's to set, each a
//! whole number, `0` turning its rule off:
//!
//! - `GRAIN_AUTO_HIDE_REPORTS` (3): how many established accounts'
//!   reports hide a record, made within `GRAIN_AUTO_HIDE_HOURS` (24) hours;
//! - `GRAIN_AUTO_ESTABLISHED_DAYS` (30): how long the index must have held
//!   a reporter's Grain profile;
//! - `GRAIN_AUTO_REPEAT_LABELS` (3): how many of an account's records
//!   labelled automatically label it, records it posted (by their own
//!   `createdAt`) and grain labelled within `GRAIN_AUTO_REPEAT_DAYS` (7)
//!   days.

pub use crate::index::automatic::Rules;

use crate::App;
use std::sync::Arc;
use std::time::Duration;

/// How often [`start`] reads grain's new labels.
pub const EVERY: Duration = Duration::from_secs(60);

/// The variables [`rules`] reads, each with the field it sets.
pub const VARIABLES: [&str; 5] = [
    "GRAIN_AUTO_HIDE_REPORTS",
    "GRAIN_AUTO_HIDE_HOURS",
    "GRAIN_AUTO_ESTABLISHED_DAYS",
    "GRAIN_AUTO_REPEAT_LABELS",
    "GRAIN_AUTO_REPEAT_DAYS",
];

/// The rules the environment, read by `get`, sets ([`VARIABLES`]), each
/// left out its default; or what is wrong with one.
pub fn rules(get: impl Fn(&str) -> Option<String>) -> Result<Rules, String> {
    let mut rules = Rules::default();
    let [reports, hours, established, repeats, days] = VARIABLES;
    let number = |name: &str| -> Result<Option<u32>, String> {
        let given = get(name);
        let parsed = given.map(|v| v.parse::<u32>());
        parsed
            .transpose()
            .map_err(|_| format!("{name} takes a whole number"))
    };
    if let Some(n) = number(reports)? {
        rules.reports = n as usize;
    }
    if let Some(n) = number(hours)? {
        rules.report_hours = n;
    }
    if let Some(n) = number(established)? {
        rules.established_days = n;
    }
    if let Some(n) = number(repeats)? {
        rules.repeats = n as usize;
    }
    if let Some(n) = number(days)? {
        rules.repeat_days = n;
    }
    Ok(rules)
}

/// Starts labelling repeat offenders ([`crate::index::Index::repeat_offenders`])
/// as `app`'s labeler, reading its new labels each `every`, on the runtime
/// this is called on; whether it did. A server with no index or no DID,
/// whose labels these are, labels none.
pub fn start(app: Arc<App>, every: Duration) -> bool {
    let (Some(index), Some(src)) = (app.index.clone(), app.did.clone()) else {
        return false;
    };
    if app.automatic.repeats == 0 {
        return false;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        loop {
            tick.tick().await;
            let now = grain::keys::now_iso();
            match index.repeat_offenders(&src, &app.automatic, &now) {
                Ok(labelled) => {
                    for did in labelled {
                        tracing::info!(%did, "automatic: labelled a repeat offender");
                    }
                }
                Err(err) => tracing::warn!(error = %err, "automatic: reading labels failed"),
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_the_environments_or_their_defaults() {
        assert_eq!(rules(|_| None), Ok(Rules::default()));
        let given = [
            ("GRAIN_AUTO_HIDE_REPORTS", "5"),
            ("GRAIN_AUTO_HIDE_HOURS", "12"),
            ("GRAIN_AUTO_ESTABLISHED_DAYS", "60"),
            ("GRAIN_AUTO_REPEAT_LABELS", "0"),
            ("GRAIN_AUTO_REPEAT_DAYS", "14"),
        ];
        let set = rules(|name| {
            let found = given.iter().find(|(n, _)| *n == name);
            found.map(|(_, v)| v.to_string())
        });
        let want = Rules {
            reports: 5,
            report_hours: 12,
            established_days: 60,
            repeats: 0,
            repeat_days: 14,
        };
        assert_eq!(set, Ok(want));
        let wrong = rules(|name| (name == "GRAIN_AUTO_HIDE_HOURS").then(|| "soon".into()));
        assert_eq!(
            wrong,
            Err("GRAIN_AUTO_HIDE_HOURS takes a whole number".into())
        );
    }
}
