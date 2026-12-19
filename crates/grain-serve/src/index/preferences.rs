//! An account's preferences as the index keeps them: `preference`, a JSON
//! value by key, and `notification_pref`, a row for each kind of
//! notification set apart from the default. Neither is rebuilt from the
//! network.

use super::Index;
use rusqlite::{Connection, OptionalExtension, params};

/// The `preference` key of the groups whose invites an account dismissed
/// in Grain: a JSON array of `{group}`.
pub const DISMISSED_INVITES: &str = "dismissedInvites";

/// The `preference` key of the announcements an account dismissed in
/// Grain: a JSON array of `{notice}`.
pub const DISMISSED_NOTICES: &str = "dismissedNotices";

/// The `preference` key of who may start a conversation with an account
/// on Grain (`chatPref`'s `allowIncoming`): a JSON string, `all`,
/// `follows` or `none`; none kept is `follows` ([`crate::chat`]).
pub const ALLOW_INCOMING: &str = "allowIncoming";

/// The `preference` key of what an account sees of labelled galleries and
/// stories (`contentFiltersPref`): a JSON object, `adultContent` a boolean
/// and each of `porn`, `sexual`, `graphicMedia` and `nudity` `ignore`,
/// `warn` or `hide`; none kept is adult content off, each at its default
/// ([`crate::read::moderation::unfiltered`]).
pub const CONTENT_FILTERS: &str = "contentFilters";

/// The `preference` key of the years an account shared of its Wrapped
/// ([`crate::read::wrapped`]), as `shareYearInReview` still keeps them for
/// the app builds that call it, though nothing reads them: every year is
/// anyone's to see. A JSON array of years, in order.
pub const WRAPPED_SHARED: &str = "wrappedShared";

/// How a kind of notification reaches an account, as `notification_pref`
/// keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationPref {
    pub kind: String,
    pub push: bool,
    pub in_app: bool,
    /// Only from accounts it follows.
    pub from_follows: bool,
}

/// An account's preferences.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preferences {
    /// Each `preference` key it set, and its value as JSON.
    pub values: Vec<(String, String)>,
    pub notifications: Vec<NotificationPref>,
}

impl Index {
    /// `did`'s preferences of `keys`, and how each kind of notification
    /// reaches it, by key and kind.
    pub fn preferences(&self, did: &str, keys: &[&str]) -> rusqlite::Result<Preferences> {
        read(&self.db.lock().unwrap(), did, keys)
    }

    /// Sets `did`'s preferences of `keys` to `to`, as of `now`, at once:
    /// a key of `keys` that `to` leaves out is unset, and so is a kind of
    /// notification. Keys outside `keys` are left as they are.
    pub fn put_preferences(
        &self,
        did: &str,
        keys: &[&str],
        to: &Preferences,
        now: &str,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        replace(&tx, did, keys, true, to, now)?;
        tx.commit()
    }

    /// Sets one kind of `did`'s preferences to `to`, as of `now`: its
    /// `keys`, and with `notifications` how each kind of notification
    /// reaches it, as [`Index::put_preferences`] sets them, leaving every
    /// other key and, without `notifications`, `notification_pref` as
    /// they are. Answers `did`'s preferences of `all` after, read in the
    /// same transaction, so a kind set at once beside it is never lost
    /// nor answered half set.
    pub fn set_preference(
        &self,
        did: &str,
        keys: &[&str],
        notifications: bool,
        to: &Preferences,
        all: &[&str],
        now: &str,
    ) -> rusqlite::Result<Preferences> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        replace(&tx, did, keys, notifications, to, now)?;
        let after = read(&tx, did, all)?;
        tx.commit()?;
        Ok(after)
    }

    /// Edits `did`'s preference of `key` as of `now`: `edit` is given what
    /// is kept there (none where nothing is) and answers the value to keep
    /// in its place, or none to leave it as it is. Answers `did`'s
    /// preferences of `all` after. Read, written and read again in one
    /// transaction, so an edit made at once beside it is never lost.
    pub fn edit_preference(
        &self,
        did: &str,
        key: &str,
        all: &[&str],
        now: &str,
        edit: impl FnOnce(Option<&str>) -> Option<String>,
    ) -> rusqlite::Result<Preferences> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let kept: Option<String> = tx
            .query_row(
                "SELECT value FROM preference WHERE did = ?1 AND key = ?2",
                params![did, key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(value) = edit(kept.as_deref()) {
            tx.execute(
                "INSERT INTO preference (did, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (did, key) DO UPDATE SET value = ?3, updated_at = ?4",
                params![did, key, value, now],
            )?;
        }
        let after = read(&tx, did, all)?;
        tx.commit()?;
        Ok(after)
    }

    /// Adds `group` to `did`'s invites dismissed, where it is not there
    /// already, as of `now`, read and written at once.
    pub fn dismiss_invite(&self, did: &str, group: &str, now: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let kept: Option<String> = tx
            .query_row(
                "SELECT value FROM preference WHERE did = ?1 AND key = ?2",
                params![did, DISMISSED_INVITES],
                |r| r.get(0),
            )
            .optional()?;
        let mut items: Vec<serde_json::Value> = kept
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        if !items.iter().any(|i| i["group"] == group) {
            items.push(serde_json::json!({ "group": group }));
            tx.execute(
                "INSERT INTO preference (did, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (did, key) DO UPDATE SET value = ?3, updated_at = ?4",
                params![
                    did,
                    DISMISSED_INVITES,
                    serde_json::Value::from(items).to_string(),
                    now
                ],
            )?;
        }
        tx.commit()
    }

    /// `did`'s `year` of Wrapped shared or not, as `shared` says, as of
    /// `now`, read and written at once; the key gone with its last year.
    pub fn share_year(
        &self,
        did: &str,
        year: i64,
        shared: bool,
        now: &str,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let kept: Option<String> = tx
            .query_row(
                "SELECT value FROM preference WHERE did = ?1 AND key = ?2",
                params![did, WRAPPED_SHARED],
                |r| r.get(0),
            )
            .optional()?;
        let mut years: Vec<i64> = kept
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        years.retain(|y| *y != year);
        if shared {
            years.push(year);
            years.sort_unstable();
        }
        match years.is_empty() {
            true => tx.execute(
                "DELETE FROM preference WHERE did = ?1 AND key = ?2",
                params![did, WRAPPED_SHARED],
            )?,
            false => tx.execute(
                "INSERT INTO preference (did, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (did, key) DO UPDATE SET value = ?3, updated_at = ?4",
                params![
                    did,
                    WRAPPED_SHARED,
                    serde_json::Value::from(years).to_string(),
                    now
                ],
            )?,
        };
        tx.commit()
    }
}

/// Whether `did` dismissed `group`'s invite, in `db`.
pub fn invite_dismissed(db: &Connection, did: &str, group: &str) -> rusqlite::Result<bool> {
    let found: Option<i64> = db
        .prepare_cached(
            "SELECT 1 FROM preference p, json_each(p.value) i
             WHERE p.did = ?1 AND p.key = ?2 AND json_extract(i.value, '$.group') = ?3",
        )?
        .query_row(params![did, DISMISSED_INVITES, group], |r| r.get(0))
        .optional()?;
    Ok(found.is_some())
}

/// Whether `did` dismissed the announcement `notice`, in `db`.
pub fn notice_dismissed(db: &Connection, did: &str, notice: &str) -> rusqlite::Result<bool> {
    let found: Option<i64> = db
        .prepare_cached(
            "SELECT 1 FROM preference p, json_each(p.value) n
             WHERE p.did = ?1 AND p.key = ?2 AND json_extract(n.value, '$.notice') = ?3",
        )?
        .query_row(params![did, DISMISSED_NOTICES, notice], |r| r.get(0))
        .optional()?;
    Ok(found.is_some())
}

/// `did`'s preferences of `keys` in `db`, as [`Index::preferences`].
fn read(db: &Connection, did: &str, keys: &[&str]) -> rusqlite::Result<Preferences> {
    let mut stmt = db.prepare(
        "SELECT key, value FROM preference WHERE did = ?1
         AND key IN (SELECT value FROM json_each(?2)) ORDER BY key",
    )?;
    let keys = serde_json::to_string(keys).expect("keys serialize");
    let values = stmt.query_map(params![did, keys], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let values = values.collect::<rusqlite::Result<_>>()?;
    let mut stmt = db.prepare(
        "SELECT kind, push, in_app, from_follows FROM notification_pref
         WHERE did = ?1 ORDER BY kind",
    )?;
    let notifications = stmt.query_map([did], |r| {
        Ok(NotificationPref {
            kind: r.get(0)?,
            push: r.get(1)?,
            in_app: r.get(2)?,
            from_follows: r.get(3)?,
        })
    })?;
    let notifications = notifications.collect::<rusqlite::Result<_>>()?;
    Ok(Preferences {
        values,
        notifications,
    })
}

/// Sets `did`'s preferences of `keys`, and with `notifications` its
/// `notification_pref`, to `to` in `db`, as of `now`.
fn replace(
    db: &Connection,
    did: &str,
    keys: &[&str],
    notifications: bool,
    to: &Preferences,
    now: &str,
) -> rusqlite::Result<()> {
    let all = serde_json::to_string(keys).expect("keys serialize");
    db.execute(
        "DELETE FROM preference WHERE did = ?1
         AND key IN (SELECT value FROM json_each(?2))",
        params![did, all],
    )?;
    if notifications {
        db.execute("DELETE FROM notification_pref WHERE did = ?1", [did])?;
    }
    for (key, value) in &to.values {
        db.execute(
            "INSERT INTO preference (did, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)",
            params![did, key, value, now],
        )?;
    }
    for n in &to.notifications {
        db.execute(
            "INSERT INTO notification_pref (did, kind, push, in_app, from_follows)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![did, n.kind, n.push, n.in_app, n.from_follows],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_are_set_all_at_once() {
        let index = Index::memory().unwrap();
        let keys = ["theme", "pinnedFeeds"];
        assert_eq!(
            index.preferences("did:plc:a", &keys).unwrap(),
            Preferences::default()
        );
        let db = || index.db.lock().unwrap();
        db().execute(
            "INSERT INTO preference VALUES ('did:plc:a', 'other', '1', 'x')",
            [],
        )
        .unwrap();
        let follows = NotificationPref {
            kind: "follows".into(),
            push: false,
            in_app: true,
            from_follows: true,
        };
        let to = Preferences {
            values: vec![("theme".into(), r#""dark""#.into())],
            notifications: vec![follows.clone()],
        };
        index
            .put_preferences("did:plc:a", &keys, &to, "now")
            .unwrap();
        assert_eq!(index.preferences("did:plc:a", &keys).unwrap(), to);
        index
            .put_preferences("did:plc:a", &keys, &Preferences::default(), "later")
            .unwrap();
        assert_eq!(
            index.preferences("did:plc:a", &keys).unwrap(),
            Preferences::default()
        );
        // A key it does not set is its own.
        let other = index.preferences("did:plc:a", &["other"]).unwrap();
        assert_eq!(other.values, [("other".to_string(), "1".to_string())]);
    }

    #[test]
    fn one_kind_is_set_beside_the_others() {
        let index = Index::memory().unwrap();
        let all = ["theme", "pinnedFeeds"];
        let follows = NotificationPref {
            kind: "follows".into(),
            push: false,
            in_app: true,
            from_follows: true,
        };
        let to = Preferences {
            values: vec![("theme".into(), r#""dark""#.into())],
            notifications: vec![follows.clone()],
        };
        index
            .put_preferences("did:plc:a", &all, &to, "now")
            .unwrap();
        let feeds = Preferences {
            values: vec![("pinnedFeeds".into(), "[]".into())],
            notifications: Vec::new(),
        };
        let after = index
            .set_preference("did:plc:a", &["pinnedFeeds"], false, &feeds, &all, "later")
            .unwrap();
        let both = vec![
            ("pinnedFeeds".to_string(), "[]".to_string()),
            ("theme".to_string(), r#""dark""#.to_string()),
        ];
        assert_eq!(after.values, both);
        assert_eq!(after.notifications, [follows]);
        let none = index
            .set_preference(
                "did:plc:a",
                &[],
                true,
                &Preferences::default(),
                &all,
                "later",
            )
            .unwrap();
        assert_eq!((none.values, none.notifications), (both, Vec::new()));
    }

    #[test]
    fn an_invite_dismissed_is_kept_once_beside_the_rest() {
        let index = Index::memory().unwrap();
        let theme = Preferences {
            values: vec![("theme".into(), r#""dark""#.into())],
            notifications: Vec::new(),
        };
        let keys = ["theme", DISMISSED_INVITES];
        index
            .put_preferences("did:plc:a", &keys, &theme, "now")
            .unwrap();
        let dismissed =
            |group: &str| invite_dismissed(&index.db.lock().unwrap(), "did:plc:a", group).unwrap();
        assert!(!dismissed("did:plc:g"));
        for _ in 0..2 {
            index
                .dismiss_invite("did:plc:a", "did:plc:g", "later")
                .unwrap();
        }
        index
            .dismiss_invite("did:plc:a", "did:plc:h", "later")
            .unwrap();
        assert!(dismissed("did:plc:g") && dismissed("did:plc:h"));
        assert!(!dismissed("did:plc:other"));
        let kept = index.preferences("did:plc:a", &keys).unwrap();
        assert_eq!(
            kept.values,
            [
                (
                    DISMISSED_INVITES.to_string(),
                    r#"[{"group":"did:plc:g"},{"group":"did:plc:h"}]"#.to_string()
                ),
                ("theme".to_string(), r#""dark""#.to_string()),
            ]
        );
    }
}
