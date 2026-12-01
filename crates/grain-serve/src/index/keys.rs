//! The keys grain-serve's OAuth client and groups hold, as the index keeps
//! them (`oauth_key`), which are not rebuilt from the network
//! ([`crate::groups`]).

use super::Index;
use rusqlite::OptionalExtension;

impl Index {
    /// The key `kid`, a private JWK as JSON, kept; or, with none kept,
    /// `made`, kept from then on. Whoever asks first keeps theirs.
    pub fn oauth_key(&self, kid: &str, made: impl FnOnce() -> String) -> rusqlite::Result<String> {
        let db = self.db.lock().unwrap();
        let sql = "SELECT jwk FROM oauth_key WHERE kid = ?1";
        if let Some(jwk) = db.query_row(sql, [kid], |r| r.get(0)).optional()? {
            return Ok(jwk);
        }
        let jwk = made();
        db.execute("INSERT INTO oauth_key VALUES (?1, ?2)", [kid, &jwk])?;
        Ok(jwk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_made_once() {
        let index = Index::memory().unwrap();
        let first = index.oauth_key("k", || "one".into()).unwrap();
        assert_eq!(first, "one");
        assert_eq!(index.oauth_key("k", || "two".into()).unwrap(), "one");
        assert_eq!(index.oauth_key("other", || "two".into()).unwrap(), "two");
    }
}
