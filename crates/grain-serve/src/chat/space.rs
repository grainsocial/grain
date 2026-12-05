//! A conversation's space, read as a member of it: grain-serve is in each
//! conversation's member list under its own DID, reading, and buys each
//! credential with a delegation token it signs itself ([`AsGrain`]), with
//! the key its DID document names `#atproto` ([`crate::did`]), as a PDS
//! takes one from any DID whose document names a key so. No member's
//! session is asked for anything.
//!
//! Each credential registers grain-serve's notify endpoint
//! ([`crate::spaces::sync`]), and is kept with the groups' by space. With
//! it, a conversation's members are read from its authority's repo, as its
//! memberspace policy publishes them (`com.atproto.memberspace.member`,
//! a record a member keyed by their DID); its writers from its authority's
//! PDS; and each member's messages from their own PDS: their writes since
//! the revision last read (`listRepoOps`), else their repo whole
//! (`getRepo`), each vouched for by a MAC under a secret agreed with the
//! repo's KEM key (`#atproto_kem`), or, for a repo whose DID document
//! names none, its records as listed (`listRecords`).

use crate::App;
use crate::index::chat::{MESSAGE, Member, RepoAt};
use crate::spaces::sync::{Syncer, all, xrpc_at};
use anyhow::{Context, Result};
use atproto::keys::{Keypair, PublicKey};
use atproto::space::{LtHash, SpaceLabel, SpaceRef, WriterUpdate, standing_labels};
use atproto::space_auth::{self, Kind, Make, TokenError};
use atproto_client::sender::BoxFuture;
use atproto_client::space::{self, Change, Delegate, OplogFrom, Reader};
use atproto_client::xrpc::Xrpc;
use grain::crypto::P256Key;
use std::collections::HashMap;
use std::sync::Arc;

/// Where a memberspace publishes its member list, in its authority's repo.
pub const MEMBER: &str = "com.atproto.memberspace.member";

/// What an authority's labels are written as, in its repo in a space.
pub const LABEL: &str = "com.atproto.label.record";

/// The label that hides what it names.
pub const TAKEDOWN: &str = "!takedown";

/// The most pages of a repo's writes read at once: past them, it is read
/// whole.
const MOST_OPS_PAGES: usize = 100;

/// grain-serve, asking for credentials as a member under its own DID:
/// each delegation token signed with its `#atproto` key.
pub struct AsGrain {
    did: String,
    key: Keypair,
}

impl AsGrain {
    /// grain-serve as `did`, signing with `key`.
    pub fn new(did: &str, key: &P256Key) -> AsGrain {
        AsGrain {
            did: did.to_string(),
            key: key.keypair().clone(),
        }
    }

    /// A delegation token for `space`, made at `now`: from grain-serve's
    /// DID about the space, for its authority's PDS, lasting a minute and
    /// good once.
    pub fn token(&self, space: &SpaceRef, now: u64) -> Result<String, TokenError> {
        let sub = space.to_string();
        let aud = space_auth::space_host_aud(&space.authority);
        let make = Make {
            iss: &self.did,
            sub: &sub,
            aud: Some(&aud),
            ..Make::default()
        };
        space_auth::create(Kind::Delegation, &make, &self.key, now)
    }
}

impl Delegate for AsGrain {
    fn delegation_token<'a>(
        &'a self,
        space: &'a SpaceRef,
    ) -> BoxFuture<'a, Result<String, space::Error>> {
        let made = self.token(space, grain::keys::now_secs());
        Box::pin(async move { made.map_err(space::Error::Credential) })
    }
}

/// What a read of a member's repo found of their messages.
pub enum Read {
    /// Every one of them, and where the read came to, if it says.
    Whole {
        records: Vec<space::Record>,
        at: Option<RepoAt>,
    },
    /// Those changed since the revision read before, and where the read
    /// came to.
    Changes { changes: Vec<Change>, at: RepoAt },
}

impl Read {
    /// None of them: a repo with no messages there, or taken out.
    pub fn none() -> Read {
        Read::Whole {
            records: Vec::new(),
            at: None,
        }
    }
}

/// A conversation, as grain-serve reads it now.
pub struct Reading<'a> {
    app: &'a App,
    spaces: &'a Syncer,
    pub space: SpaceRef,
    named: String,
    /// Its authority's PDS.
    host: String,
    reader: Reader,
}

impl<'a> Reading<'a> {
    /// `space`, read by `app` as grain-serve: refused for a server with no
    /// DID, no `#atproto` key or no notify endpoint (it reads no groups).
    pub async fn new(app: &'a App, space: &SpaceRef) -> Result<Reading<'a>> {
        let did = app.did.as_deref().context("this server has no DID")?;
        let key = app.admission.key.as_ref();
        let key = key.context("this server keeps no #atproto key")?;
        let groups = app.groups.as_deref();
        let spaces = &groups.context("this server has no notify endpoint")?.spaces;
        let host = grain::identity::resolve_pds(&app.ctx, &space.authority).await?;
        let named = space.to_string();
        let reader = Reader::new(space.clone(), xrpc_at(app, &host))
            .credentials(spaces.credentials.clone())
            .delegated(did, Arc::new(AsGrain::new(did, key)))
            .notifying(spaces.notify(&named));
        Ok(Reading {
            app,
            spaces,
            space: space.clone(),
            named,
            host,
            reader,
        })
    }

    /// Where `self` read the conversation: its authority's PDS.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The authority's records of `collection` in the conversation.
    async fn authority_records(&self, collection: &str) -> Result<Vec<space::Record>> {
        let at = xrpc_at(self.app, &self.host);
        let authority = &self.space.authority;
        let listing = self.reader.records(&at, authority, Some(collection));
        let listed = all(listing, collection).await;
        listed.context(format!("{collection} of {}", self.named))
    }

    /// The conversation's member list, as its authority publishes it in
    /// its own repo there, and only there: empty where it publishes none.
    pub async fn members(&self) -> Result<Vec<Member>> {
        let member = |r: space::Record| Member {
            did: member_did(&r.rkey),
            read: r.value["read"] == true,
            write: r.value["write"] == true,
        };
        let listed = self.authority_records(MEMBER).await?;
        Ok(listed.into_iter().map(member).collect())
    }

    /// The labels Grain's moderation account, `repo`, wrote in its own
    /// repo in the conversation, at its PDS: none where it wrote none.
    async fn labels_of(&self, repo: &str) -> Result<Vec<space::Record>> {
        let (at, _) = self.server_of(repo).await?;
        let listed = all(self.reader.records(&at, repo, Some(LABEL)), LABEL).await;
        listed.context(format!("{LABEL} of {repo} in {}", self.named))
    }

    /// What the `!takedown` labels standing in the conversation hide, as
    /// `standing_labels` reads them: a message by its URI, an account by
    /// its DID, the conversation by its space. Those in the authority's
    /// repo there, and in `moderation`'s, Grain's moderation account's,
    /// where its member list names it writing; labels in any other repo
    /// are not read.
    pub async fn takedowns(&self, moderation: Option<&str>) -> Result<Vec<String>> {
        let mut listed = self.authority_records(LABEL).await?;
        if let Some(moderation) = moderation {
            listed.extend(self.labels_of(moderation).await?);
        }
        let labels: Vec<SpaceLabel> = listed
            .iter()
            .filter_map(|r| SpaceLabel::from_json(&r.value).ok())
            .collect();
        let now = grain::keys::now_secs();
        let standing = standing_labels(&self.space, &labels, now).into_iter();
        let mut hidden: Vec<String> = standing
            .filter(|l| l.val == TAKEDOWN)
            .map(|l| l.uri.clone())
            .collect();
        hidden.sort();
        hidden.dedup();
        Ok(hidden)
    }

    /// Each repo that wrote in the conversation, and the revision it is
    /// at, none for one taken out; the space read as at the newest
    /// revision listed.
    pub async fn writers(&self) -> Result<HashMap<String, Option<String>>> {
        let listed = all(self.reader.writers(None), "the writers").await;
        let listed = listed.context(format!("the writers of {}", self.named))?;
        if let Some(newest) = listed.iter().map(WriterUpdate::space_rev).max() {
            self.spaces.seen(&self.named, newest);
        }
        let at = |update: WriterUpdate| match update {
            WriterUpdate::Write(w) => (w.repo, Some(w.repo_rev)),
            WriterUpdate::Removed(r) => (r.repo, None),
        };
        Ok(listed.into_iter().map(at).collect())
    }

    /// Where `repo`'s records are, its PDS, and the KEM key its document
    /// names, if it names one.
    pub async fn server_of(&self, repo: &str) -> Result<(Xrpc, Option<PublicKey>)> {
        let ctx = &self.app.ctx;
        let doc = ctx.resolver.document_now(repo).await?;
        let pds = atproto_client::identity::pds(repo, &doc, ctx.env.guard())?;
        let kem = atproto::did::kem_key(&doc).ok();
        Ok((xrpc_at(self.app, &pds), kem))
    }

    /// `repo`'s messages, read whole: its repo as its PDS vouches for it
    /// ([`Reading::vouched`]), or, where its document names no KEM key, its
    /// messages as listed ([`Reading::listed`]).
    pub async fn whole(&self, repo: &str, listed: Option<&str>) -> Result<Read> {
        let (at, kem) = self.server_of(repo).await?;
        match kem {
            Some(kem) => self.vouched(&at, repo, &kem).await,
            None => self.listed(&at, repo, listed).await,
        }
    }

    /// `repo`'s repo whole at `at`, its PDS, as it vouches for it under a
    /// secret agreed with `kem`, its KEM key (`getRepo`): its messages,
    /// and its revision and set hash, to read its writes since from.
    pub async fn vouched(&self, at: &Xrpc, repo: &str, kem: &PublicKey) -> Result<Read> {
        let got = self.reader.repo(at, (repo, kem)).await;
        let got = got.context(format!("{} of {repo}", self.named))?;
        let records = got.records.into_iter();
        Ok(Read::Whole {
            records: records.filter(|r| r.collection == MESSAGE).collect(),
            at: Some(RepoAt {
                rev: got.commit.rev,
                hash: Some(got.hash.state()),
            }),
        })
    }

    /// `repo`'s messages at `at`, its PDS, as it lists them
    /// (`listRecords`), vouched for by nothing but the credential, at
    /// `listed`, the revision its writer set entry says: with no set hash,
    /// so read whole the next time too.
    pub async fn listed(&self, at: &Xrpc, repo: &str, listed: Option<&str>) -> Result<Read> {
        let listing = self.reader.records(at, repo, Some(MESSAGE));
        let records = all(listing, "the messages").await;
        let records = records.context(format!("{} of {repo}", self.named))?;
        let at = listed.map(|rev| RepoAt {
            rev: rev.to_string(),
            hash: None,
        });
        Ok(Read::Whole { records, at })
    }

    /// `repo`'s messages changed since `from`, a read before that kept
    /// its set hash: refused where its document names no KEM key, or its
    /// writes run past [`MOST_OPS_PAGES`] pages (a log its PDS writes, read
    /// under the conversation's turn), for it to be read whole. A write
    /// whose value does not come to its CID reads as a deletion.
    pub async fn since(&self, repo: &str, from: &RepoAt) -> Result<Read> {
        let hash = from.hash.as_deref().unwrap_or_default();
        let hash = LtHash::from_state(hash)?;
        let (at, kem) = self.server_of(repo).await?;
        let kem = kem.context("no KEM key")?;
        let from = OplogFrom {
            since: Some(from.rev.clone()),
            hash,
            ..OplogFrom::default()
        };
        let log = self.reader.ops(&at, (repo, &kem), &from, MOST_OPS_PAGES);
        let log = log.await?;
        anyhow::ensure!(log.next.is_none(), "writes past {MOST_OPS_PAGES} pages");
        let (changes, _) = log.changes(|c| c == MESSAGE)?;
        let at = RepoAt {
            rev: log.commit.rev,
            hash: Some(log.hash.state()),
        };
        Ok(Read::Changes { changes, at })
    }
}

/// The DID a published member record is keyed by, as its PDS keys it: a
/// `did:web` with a port has its `%3A` as `:`, as a record key holds no
/// `%`.
pub fn member_did(rkey: &str) -> String {
    if let Some(rest) = rkey.strip_prefix("did:web:")
        && let Some((host, port)) = rest.split_once(':')
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        return format!("did:web:{host}%3A{port}");
    }
    rkey.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atproto::space_auth::{Expect, verify};

    #[test]
    fn grain_signs_its_own_delegation_tokens_with_its_p256_key() {
        let key = P256Key::generate();
        let grain = AsGrain::new("did:web:grain.social", &key);
        let space = SpaceRef::parse("at:space/did:plc:a/social.grain.chat.convo/3l2fhtq5xwk2a");
        let space = space.unwrap();
        let now = grain::keys::now_secs();
        let token = grain.token(&space, now).unwrap();
        let header = token.split('.').next().unwrap();
        use base64::Engine;
        let header = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(header);
        let header: serde_json::Value = serde_json::from_slice(&header.unwrap()).unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["typ"], "atproto-space-delegation+jwt");
        assert_eq!(header["kid"], "#atproto");
        let expect = Expect {
            aud: Some("did:plc:a#atproto_pds"),
            sub: Some(&space.to_string()),
        };
        let said = verify(Kind::Delegation, &token, &key.public(), &expect, now).unwrap();
        assert_eq!(said.iss, "did:web:grain.social");
        assert_eq!(said.exp, now + 60);
        assert!(!said.jti.is_empty());
        // Single use is the PDS's to keep: each token is its own.
        let again = grain.token(&space, now).unwrap();
        let other = verify(Kind::Delegation, &again, &key.public(), &expect, now).unwrap();
        assert_ne!(said.jti, other.jti);
        // Not by another key, nor past its minute.
        let stranger = P256Key::generate();
        assert!(verify(Kind::Delegation, &token, &stranger.public(), &expect, now).is_err());
        assert!(verify(Kind::Delegation, &token, &key.public(), &expect, now + 120).is_err());
    }

    #[tokio::test]
    async fn a_delegate_gives_a_token_each_time_it_is_asked() {
        let key = P256Key::generate();
        let grain = AsGrain::new("did:web:grain.social", &key);
        let space = SpaceRef::parse("at:space/did:plc:a/social.grain.chat.convo/self").unwrap();
        let token = grain.delegation_token(&space).await.unwrap();
        assert_eq!(token.split('.').count(), 3);
    }

    #[test]
    fn a_member_is_named_by_its_did_whatever_its_key() {
        assert_eq!(member_did("did:plc:abc"), "did:plc:abc");
        assert_eq!(member_did("did:web:grain.social"), "did:web:grain.social");
        assert_eq!(
            member_did("did:web:localhost:2583"),
            "did:web:localhost%3A2583"
        );
        assert_eq!(member_did("did:web:a.test:x"), "did:web:a.test:x");
    }
}
