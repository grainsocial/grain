//! A space read as a member of it, the part conversations
//! ([`crate::chat`]) and private accounts ([`crate::private`]) share:
//! grain-serve is in each such space's member list under its own DID,
//! reading, and buys each credential with a delegation token it signs
//! itself ([`AsGrain`]), with the key its DID document names `#atproto`
//! ([`crate::did`]), as a PDS takes one from any DID whose document names
//! a key so. No member's session is asked for anything.
//!
//! Each credential registers grain-serve's notify endpoint
//! ([`crate::spaces::sync`]), and is kept with the groups' by space. With
//! it, a space's members are read from its authority's repo, as its
//! memberspace policy publishes them (`com.atproto.memberspace.member`,
//! a record a member keyed by their DID), whole or by that repo's writes
//! since the revision last read ([`Reading::members_since`]); its writers
//! from its authority's PDS; and each writer's records of the collections
//! its type holds ([`Reading::new`]'s `collections`) from their own PDS:
//! their writes since the revision last read (`listRepoOps`), else their
//! repo whole (`getRepo`), each vouched for by a MAC under a secret agreed
//! with the repo's KEM key (`#atproto_kem`), or, for a repo whose DID
//! document names none, its records as listed (`listRecords`).

use crate::App;
use crate::index::chat::{Member, RepoAt};
use crate::spaces::sync::{Syncer, all, refusal, xrpc_at};
use anyhow::{Context, Result};
use atproto::keys::{Keypair, PublicKey};
use atproto::space::{LtHash, SpaceLabel, SpaceRef, WriterUpdate, standing_labels};
use atproto::space_auth::{self, Kind, Make, TokenError};
use atproto_client::sender::BoxFuture;
use atproto_client::space::{self, Change, Delegate, Oplog, OplogFrom, Reader};
use atproto_client::xrpc::{Auth, Xrpc};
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

/// What a read of a writer's repo found of its records there.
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
    /// None of them: a repo with no records there, or taken out.
    pub fn none() -> Read {
        Read::Whole {
            records: Vec::new(),
            at: None,
        }
    }
}

/// What a read of a space's member list found, in its authority's repo
/// there.
pub enum Members {
    /// Every member, and where the read came to, if it says.
    Whole {
        members: Vec<Member>,
        at: Option<RepoAt>,
    },
    /// Those changed since the revision read before, by DID: each as it
    /// is now, or none for one taken off it; and where the read came to.
    Changes {
        changes: Vec<(String, Option<Member>)>,
        at: RepoAt,
    },
}

/// The repos a listing of a space's writer set named, each at the revision
/// it is at, none for one taken out; and the newest of the space's
/// revisions it listed.
pub type Writers = (HashMap<String, Option<String>>, Option<String>);

/// The member a published member record, keyed `rkey`, names.
fn member_of(rkey: &str, value: &serde_json::Value) -> Member {
    Member {
        did: member_did(rkey),
        read: value["read"] == true,
        write: value["write"] == true,
    }
}

/// Whether a repo's records in a space need no reading: its writer set
/// entry (`listed`, none where it lists none, `Some(None)` where taken
/// out) at the revision `kept` was read to, or it never wrote there and
/// nothing of it is kept.
pub fn unchanged(listed: Option<&Option<String>>, kept: Option<&RepoAt>) -> bool {
    match (listed, kept) {
        (Some(Some(rev)), Some(kept)) => *rev == kept.rev,
        (None, None) => true,
        _ => false,
    }
}

/// The CID `value`, a record's, comes to.
pub fn cid_of(value: &serde_json::Value) -> String {
    let record = atproto::drisl::Value::from_json(value);
    let bytes = record
        .map(|r| atproto::drisl::encode(&r))
        .unwrap_or_default();
    atproto::cid::Cid::of_cbor(&bytes).to_string()
}

/// A space, as grain-serve reads it now.
pub struct Reading<'a> {
    app: &'a App,
    spaces: &'a Syncer,
    pub space: SpaceRef,
    named: String,
    /// Its authority's PDS.
    host: String,
    reader: Reader,
    /// The collections of its type read of each writer.
    collections: &'static [&'static str],
}

impl<'a> Reading<'a> {
    /// `space`, its writers' records of `collections` read by `app` as
    /// grain-serve: refused for a server with no DID, no `#atproto` key or
    /// no notify endpoint (it reads no groups).
    pub async fn new(
        app: &'a App,
        space: &SpaceRef,
        collections: &'static [&'static str],
    ) -> Result<Reading<'a>> {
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
            collections,
        })
    }

    /// Where `self` read the space: its authority's PDS.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Whether `collection` is one of those read.
    fn wanted(&self, collection: &str) -> bool {
        self.collections.contains(&collection)
    }

    /// The authority's records of `collection` in the space.
    async fn authority_records(&self, collection: &str) -> Result<Vec<space::Record>> {
        let at = xrpc_at(self.app, &self.host);
        let authority = &self.space.authority;
        let listing = self.reader.records(&at, authority, Some(collection));
        let listed = all(listing, collection).await;
        listed.context(format!("{collection} of {}", self.named))
    }

    /// The space's member list, as its authority publishes it in its own
    /// repo there, and only there: empty where it publishes none.
    pub async fn members(&self) -> Result<Vec<Member>> {
        let listed = self.authority_records(MEMBER).await?;
        Ok(listed
            .iter()
            .map(|r| member_of(&r.rkey, &r.value))
            .collect())
    }

    /// The space's member list read on from `kept`, where a read before
    /// came to in its authority's repo there: the members its writes since
    /// changed, where that read kept the repo's set hash; else, or where
    /// those writes cannot be read or come to another commit than its PDS
    /// vouches for, whole ([`Reading::members_whole`]), at `listed`.
    pub async fn members_since(&self, kept: &RepoAt, listed: Option<&str>) -> Result<Members> {
        if kept.hash.is_none() {
            return self.members_whole(listed).await;
        }
        let read = async {
            let log = self.oplog(&self.space.authority, kept).await?;
            let (changes, _) = log.changes(|c| c == MEMBER)?;
            let changes = changes.into_iter().map(|c| {
                let now = c.value.map(|v| member_of(&c.rkey, &v));
                (member_did(&c.rkey), now)
            });
            let at = RepoAt {
                rev: log.commit.rev,
                hash: Some(log.hash.state()),
            };
            anyhow::Ok(Members::Changes {
                changes: changes.collect(),
                at,
            })
        };
        match read.await {
            Ok(changes) => Ok(changes),
            Err(e) => {
                tracing::info!(space = %self.named, error = %format!("{e:#}"), "a member list's changes failed to be read: read whole");
                self.members_whole(listed).await
            }
        }
    }

    /// The space's member list read whole: its authority's repo there as
    /// its PDS vouches for it (`getRepo`), its member records and its
    /// revision and set hash, to read its writes since from; or, where its
    /// document names no KEM key or that read fails, as listed
    /// ([`Reading::members`]), at `listed`, the revision its writer set
    /// entry says, with no set hash.
    pub async fn members_whole(&self, listed: Option<&str>) -> Result<Members> {
        let authority = self.space.authority.as_str();
        let (at, kem) = self.server_of(authority).await?;
        if let Some(kem) = kem {
            match self.reader.repo(&at, (authority, &kem)).await {
                Ok(got) => {
                    let published = got.records.iter().filter(|r| r.collection == MEMBER);
                    let members = published.map(|r| member_of(&r.rkey, &r.value));
                    let at = RepoAt {
                        rev: got.commit.rev,
                        hash: Some(got.hash.state()),
                    };
                    return Ok(Members::Whole {
                        members: members.collect(),
                        at: Some(at),
                    });
                }
                Err(e) => {
                    tracing::info!(space = %self.named, error = %format!("{e:#}"), "a member list failed to be read vouched for: read as listed");
                }
            }
        }
        let at = listed.map(|rev| RepoAt {
            rev: rev.to_string(),
            hash: None,
        });
        let members = self.members().await?;
        Ok(Members::Whole { members, at })
    }

    /// The labels Grain's moderation account, `repo`, wrote in its own
    /// repo in the space, at its PDS: none where it wrote none.
    async fn labels_of(&self, repo: &str) -> Result<Vec<space::Record>> {
        let (at, _) = self.server_of(repo).await?;
        let listed = all(self.reader.records(&at, repo, Some(LABEL)), LABEL).await;
        listed.context(format!("{LABEL} of {repo} in {}", self.named))
    }

    /// What the `!takedown` labels standing in the space hide, as
    /// `standing_labels` reads them: a record by its URI, an account by
    /// its DID, the space by its URI. Those in the authority's repo there,
    /// and in `moderation`'s, Grain's moderation account's, where its
    /// member list names it writing; labels in any other repo are not
    /// read.
    pub async fn takedowns(&self, moderation: Option<&str>) -> Result<Vec<String>> {
        Ok(self.labels(moderation).await?.0)
    }

    /// What the `!takedown` labels standing in the space hide
    /// ([`Reading::takedowns`]), and whether one of those read lapses: they
    /// are read again each time until none does.
    pub async fn labels(&self, moderation: Option<&str>) -> Result<(Vec<String>, bool)> {
        let mut listed = self.authority_records(LABEL).await?;
        if let Some(moderation) = moderation {
            listed.extend(self.labels_of(moderation).await?);
        }
        let labels: Vec<SpaceLabel> = listed
            .iter()
            .filter_map(|r| SpaceLabel::from_json(&r.value).ok())
            .collect();
        let lapsing = labels.iter().any(|l| l.val == TAKEDOWN && l.exp.is_some());
        let now = grain::keys::now_secs();
        let standing = standing_labels(&self.space, &labels, now).into_iter();
        let mut hidden: Vec<String> = standing
            .filter(|l| l.val == TAKEDOWN)
            .map(|l| l.uri.clone())
            .collect();
        hidden.sort();
        hidden.dedup();
        Ok((hidden, lapsing))
    }

    /// Each repo that wrote in the space, and the revision it is at, none
    /// for one taken out; the space read as at the newest revision listed.
    pub async fn writers(&self) -> Result<HashMap<String, Option<String>>> {
        Ok(self.writers_since(None).await?.0)
    }

    /// Each repo whose writer set entry changed after the space's revision
    /// `since` (every one, with none), and the revision it is at, none for
    /// one taken out; and the newest of the space's revisions listed, the
    /// space read as at it.
    pub async fn writers_since(&self, since: Option<&str>) -> Result<Writers> {
        let listed = all(self.reader.writers(since), "the writers").await;
        let listed = listed.context(format!("the writers of {}", self.named))?;
        let newest = listed.iter().map(WriterUpdate::space_rev).max();
        let newest = newest.map(str::to_string);
        if let Some(newest) = &newest {
            self.spaces.seen(&self.named, newest);
        }
        let at = |update: WriterUpdate| match update {
            WriterUpdate::Write(w) => (w.repo, Some(w.repo_rev)),
            WriterUpdate::Removed(r) => (r.repo, None),
        };
        Ok((listed.into_iter().map(at).collect(), newest))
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

    /// `repo`'s records read again: from `kept`, the revision read before,
    /// where that read vouched for one, else whole, as is one whose writes
    /// since cannot be read; none for a repo its writer set entry says was
    /// taken out (`listed`), as `listWriters` confirms, or its PDS says
    /// has none there.
    pub async fn repo(
        &self,
        repo: &str,
        kept: Option<&RepoAt>,
        listed: Option<&Option<String>>,
    ) -> Result<Read> {
        let since = match kept.filter(|k| k.hash.is_some()) {
            Some(from) if listed != Some(&None) => self.since(repo, from).await.ok(),
            _ => None,
        };
        match since {
            Some(read) => Ok(read),
            None if listed == Some(&None) => Ok(Read::none()),
            None => {
                let rev = listed.cloned().flatten();
                match self.whole(repo, rev.as_deref()).await {
                    Err(e) if refusal(&e) == Some("RepoNotFound") => Ok(Read::none()),
                    other => other,
                }
            }
        }
    }

    /// `repo`'s records, read whole: its repo as its PDS vouches for it
    /// ([`Reading::vouched`]), or, where its document names no KEM key, its
    /// records as listed ([`Reading::listed`]).
    pub async fn whole(&self, repo: &str, listed: Option<&str>) -> Result<Read> {
        let (at, kem) = self.server_of(repo).await?;
        match kem {
            Some(kem) => self.vouched(&at, repo, &kem).await,
            None => self.listed(&at, repo, listed).await,
        }
    }

    /// `repo`'s repo whole at `at`, its PDS, as it vouches for it under a
    /// secret agreed with `kem`, its KEM key (`getRepo`): its records of
    /// the collections read, and its revision and set hash, to read its
    /// writes since from.
    pub async fn vouched(&self, at: &Xrpc, repo: &str, kem: &PublicKey) -> Result<Read> {
        let got = self.reader.repo(at, (repo, kem)).await;
        let got = got.context(format!("{} of {repo}", self.named))?;
        let records = got.records.into_iter();
        Ok(Read::Whole {
            records: records.filter(|r| self.wanted(&r.collection)).collect(),
            at: Some(RepoAt {
                rev: got.commit.rev,
                hash: Some(got.hash.state()),
            }),
        })
    }

    /// `repo`'s records of the collections read at `at`, its PDS, as it
    /// lists them (`listRecords`), vouched for by nothing but the
    /// credential, at `listed`, the revision its writer set entry says:
    /// with no set hash, so read whole the next time too.
    pub async fn listed(&self, at: &Xrpc, repo: &str, listed: Option<&str>) -> Result<Read> {
        let mut records = Vec::new();
        for collection in self.collections {
            let listing = self.reader.records(at, repo, Some(collection));
            let read = all(listing, collection).await;
            records.extend(read.context(format!("{} of {repo}", self.named))?);
        }
        let at = listed.map(|rev| RepoAt {
            rev: rev.to_string(),
            hash: None,
        });
        Ok(Read::Whole { records, at })
    }

    /// `repo`'s records changed since `from`, a read before that kept its
    /// set hash, as [`Reading::oplog`] reads them, for it to be read whole
    /// where that is refused. A write whose value does not come to its CID
    /// reads as a deletion.
    pub async fn since(&self, repo: &str, from: &RepoAt) -> Result<Read> {
        let log = self.oplog(repo, from).await?;
        let (changes, _) = log.changes(|c| self.wanted(c))?;
        let at = RepoAt {
            rev: log.commit.rev,
            hash: Some(log.hash.state()),
        };
        Ok(Read::Changes { changes, at })
    }

    /// `repo`'s writes since `from`, a read before that kept its set hash,
    /// at its PDS: refused where its document names no KEM key, its writes
    /// run past [`MOST_OPS_PAGES`] pages (a log its PDS writes, read under
    /// the space's turn), or they come to another commit than it vouches
    /// for.
    async fn oplog(&self, repo: &str, from: &RepoAt) -> Result<Oplog> {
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
        Ok(log)
    }

    /// The file `cid` that `repo` holds in the space, at its PDS: its type
    /// and bytes, which are what the CID says, read no further than
    /// `at_most` bytes: past them, it stops reading, and fails.
    pub async fn blob(
        &self,
        repo: &str,
        cid: &str,
        at_most: usize,
    ) -> Result<(String, axum::body::Bytes)> {
        let cid = atproto::cid::Cid::parse(cid).map_err(|e| anyhow::anyhow!("{cid}: {e}"))?;
        let (at, _) = self.server_of(repo).await?;
        let blob = self.reader.blob(&at.at_most(at_most), repo, &cid).await?;
        let mime = blob.mime_type.unwrap_or("application/octet-stream".into());
        Ok((mime, blob.bytes))
    }

    /// The file `cid` that `repo` holds in the space, at its PDS, as it
    /// comes (`com.atproto.space.getBlob` with the space's credential): an
    /// answer that succeeded, its body left to read as it streams in, as a
    /// story's clip is copied ([`crate::clip::copies`]), which holds its
    /// bytes to the CID as they come, rather than all at once as
    /// [`Reading::blob`] does.
    pub async fn blob_streamed(&self, repo: &str, cid: &str) -> Result<reqwest::Response> {
        let (at, _) = self.server_of(repo).await?;
        let credential = self.reader.credential().await?;
        let Auth::Headers(signed) = credential.auth(repo) else {
            anyhow::bail!("a space credential signs headers");
        };
        let url = format!("{}/xrpc/com.atproto.space.getBlob", at.base());
        let space = self.space.to_string();
        let mut asking = self.app.ctx.guarded.get(&url)?;
        for (name, value) in signed.iter() {
            asking = asking.header(name.clone(), value.clone());
        }
        let query = [("space", space.as_str()), ("repo", repo), ("cid", cid)];
        let res = asking.query(&query).timeout(crate::clip::TAKES).send();
        let res = res.await?;
        anyhow::ensure!(
            res.status().is_success(),
            "its PDS answered {}",
            res.status()
        );
        Ok(res)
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

/// The accounts in a space started by `authority`, as its `members` list
/// says: its authority, reading and writing, and each account it names
/// but Grain's own (`grain`: its appview, and its moderation account),
/// which are no people in it.
pub fn accounts(authority: &str, grain: &[&str], members: &[Member]) -> Vec<Member> {
    let theirs = Member {
        did: authority.to_string(),
        read: true,
        write: true,
    };
    let others = members
        .iter()
        .filter(|m| !grain.contains(&m.did.as_str()) && m.did != authority);
    std::iter::once(theirs).chain(others.cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atproto::space_auth::{Expect, verify};

    fn member(did: &str, read: bool, write: bool) -> Member {
        Member {
            did: did.into(),
            read,
            write,
        }
    }

    #[test]
    fn a_conversations_accounts_are_its_authority_and_those_it_names() {
        let (a, b, c, g, m) = (
            "did:plc:a",
            "did:plc:b",
            "did:plc:c",
            "did:web:grain.social",
            "did:plc:moderation",
        );
        let listed = [
            member(b, true, true),
            member(g, true, false),
            member(c, true, false),
            member(m, false, true),
        ];
        let found = accounts(a, &[g, m], &listed);
        assert_eq!(
            found,
            [
                member(a, true, true),
                member(b, true, true),
                member(c, true, false)
            ]
        );
        // The authority named too is the authority.
        let named = [member(a, false, false), member(b, true, true)];
        assert_eq!(
            accounts(a, &[g], &named),
            [member(a, true, true), member(b, true, true)]
        );
        assert_eq!(accounts(a, &[g], &[]), [member(a, true, true)]);
    }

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

    #[test]
    fn a_repo_is_read_again_only_where_its_writer_set_entry_moved() {
        let at = |rev: &str| RepoAt {
            rev: rev.into(),
            hash: None,
        };
        let listed = |rev: &str| Some(rev.to_string());
        assert!(unchanged(Some(&listed("a")), Some(&at("a"))));
        assert!(!unchanged(Some(&listed("b")), Some(&at("a"))));
        assert!(unchanged(None, None), "never wrote there");
        assert!(!unchanged(Some(&listed("a")), None));
        assert!(!unchanged(Some(&None), Some(&at("a"))), "taken out");
        assert!(!unchanged(None, Some(&at("a"))));
    }

    #[test]
    fn a_record_comes_to_its_cid() {
        let value = serde_json::json!({"text": "hi", "createdAt": "2026-01-01T00:00:00Z"});
        assert!(cid_of(&value).starts_with("bafyrei"));
        assert_ne!(cid_of(&value), cid_of(&serde_json::json!({"text": "ho"})));
    }
}
