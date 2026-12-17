//! Grain's feature flags as HUD last said them ([`crate::flags`]):
//! `flag`, each flag HUD declares and each grain-serve gates on, and
//! whether it is on for all; `flag_member`, the accounts it is on for. A
//! gated flag with no gate kept gates nothing ([`crate::flags::gate`]).
//! All of it is HUD's to say again, but `flag_change`, each change to who
//! a flag is on for as grain-serve saw it, kept for good: the only record
//! of when a flag went on ([`super::usage`]).

use super::Index;
use crate::flags::{GATED, State};
use rusqlite::{OptionalExtension, params};

impl Index {
    /// Gates each of `names` that has no gate kept: off for everyone, until
    /// [`Index::set_flags`] says otherwise. One kept stays as it was.
    pub fn gate(&self, names: &[&str]) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        for name in names {
            db.execute(
                "INSERT OR IGNORE INTO flag (name, all_on) VALUES (?1, 0)",
                [name],
            )?;
        }
        Ok(())
    }

    /// Drops the gates of `names`: each on for everyone.
    pub fn ungate(&self, names: &[&str]) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for name in names {
            tx.execute("DELETE FROM flag_member WHERE name = ?1", [name])?;
            tx.execute("DELETE FROM flag WHERE name = ?1", [name])?;
        }
        tx.commit()
    }

    /// Keeps each flag as `states` say, whole, as one step: a flag not
    /// among them is no longer kept, unless it is one of [`GATED`], whose
    /// gate stays as it was. A flag whose state is not what its last
    /// change said ([`changed`]) has a change kept, at now.
    pub fn set_flags<N: AsRef<str>>(&self, states: &[(N, State)]) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let now = grain::keys::now_iso();
        for (name, state) in states {
            let name = name.as_ref();
            tx.execute(
                "INSERT OR REPLACE INTO flag (name, all_on) VALUES (?1, ?2)",
                params![name, state.all],
            )?;
            tx.execute("DELETE FROM flag_member WHERE name = ?1", [name])?;
            for did in &state.dids {
                tx.execute(
                    "INSERT OR IGNORE INTO flag_member (name, did) VALUES (?1, ?2)",
                    [name, did.as_str()],
                )?;
            }
            let sql = "SELECT count(*) FROM flag_member WHERE name = ?1";
            let accounts: i64 = tx.query_row(sql, [name], |r| r.get(0))?;
            let sql = "SELECT all_on, accounts FROM flag_change WHERE name = ?1
              ORDER BY at DESC LIMIT 1";
            let last = tx
                .query_row(sql, [name], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            if changed(last, (state.all, accounts)) {
                tx.execute(
                    "INSERT OR REPLACE INTO flag_change (name, at, all_on, accounts)
                      VALUES (?1, ?2, ?3, ?4)",
                    params![name, now, state.all, accounts],
                )?;
            }
        }
        let kept: Vec<String> = {
            let mut stmt = tx.prepare("SELECT name FROM flag")?;
            let names = stmt.query_map([], |r| r.get(0))?;
            names.collect::<rusqlite::Result<_>>()?
        };
        let said = |kept: &str| states.iter().any(|(name, _)| name.as_ref() == kept);
        for name in kept {
            if !said(&name) && !GATED.contains(&name.as_str()) {
                tx.execute("DELETE FROM flag_member WHERE name = ?1", [&name])?;
                tx.execute("DELETE FROM flag WHERE name = ?1", [&name])?;
            }
        }
        tx.commit()
    }

    /// Whether the flag `name` is on for `did`, as [`crate::flags::gate`]
    /// holds it.
    pub fn flag_on(&self, name: &str, did: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap();
        let sql = format!("SELECT {}", crate::flags::gate(name, "?1"));
        db.query_row(&sql, [did], |r| r.get(0))
    }
}

/// Whether a flag's state `now`, `(on for all, accounts)`, is a change
/// from what its `last` change said, if it had one.
pub fn changed(last: Option<(bool, i64)>, now: (bool, i64)) -> bool {
    last != Some(now)
}
