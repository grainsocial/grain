//! The feature flags grain-serve gates on, as HUD last said them
//! ([`crate::flags`]): `flag`, a gate kept for each, and whether it is on
//! for all; `flag_member`, the accounts it is on for. A flag with no gate
//! kept gates nothing ([`crate::flags::gate`]). All of it is HUD's to say
//! again.

use super::Index;
use crate::flags::State;
use rusqlite::params;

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

    /// Keeps each flag's gate as `states` say, whole, as one step.
    pub fn set_flags(&self, states: &[(&str, State)]) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for (name, state) in states {
            tx.execute(
                "INSERT OR REPLACE INTO flag (name, all_on) VALUES (?1, ?2)",
                params![name, state.all],
            )?;
            tx.execute("DELETE FROM flag_member WHERE name = ?1", [name])?;
            for did in &state.dids {
                tx.execute(
                    "INSERT OR IGNORE INTO flag_member (name, did) VALUES (?1, ?2)",
                    [name, &did.as_str()],
                )?;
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
