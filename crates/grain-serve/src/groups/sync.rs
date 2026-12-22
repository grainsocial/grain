//! Keeping each group as its spaces say it is ([`super::space`]): read
//! whole when it connects, as its spaces' notices say ([`super::notify`]),
//! and again every [`BACKSTOP`] for anything missed ([`start`]).
//!
//! Of any group, its profile (`org.atgrp.about`) and how it is joined
//! (`org.atgrp.config`), from its meta space; of one not connected whose
//! host lets only its members read that, nothing but that it is so
//! (`meta_refused`). Of one connected: its rules,
//! roles (`org.atgrp.role`, each with the actions its permissions grant),
//! memberships, its members' confirmations and its labels, from its
//! members space, which only members read; and who asked to join, where
//! the session may list them (`org.atgrp.listJoinRequests`). Of either,
//! its pool and its forum on redth.at, each where its policy lets Grain
//! read it ([`read_space`]), as the group or as anyone, and whether that
//! policy lets anyone read it; and if so the group's labels there and each
//! writer's records, read at their own PDS: in the pool, galleries,
//! photos, items, favorites and comments, with whether each member's PDS
//! serves spaces, which posting there needs ([`crate::spaces::support`]);
//! in the forum, posts with pictures.
//!
//! A group declared since it was read, new or public again, is read as a
//! live path keeps its declaration ([`crate::index::Index::declared`]),
//! and every minute for one that came otherwise, as backfill puts it.
//! Every minute too, the credentials of each connected group's spaces that
//! lapse within [`RENEW_WITHIN`] are bought again, which keeps grain-serve
//! registered to be told of their changes; and the session is asked
//! whether it still holds, so a revoked one ends here within the minute.

use super::session::{self, Ended};
use super::space::Reading;
use crate::App;
use crate::index::groups::{ForumPost, Group, Member, PoolRecord, Request, Rule};
use crate::spaces::sync::no_such_space;
use anyhow::{Result, anyhow};
use atproto::blob::BlobRef;
use atproto::space::{SpaceLabel, SpaceRecordUri, SpaceRef, standing_labels};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How often every group is read whole, for what its notices missed.
pub const BACKSTOP: Duration = Duration::from_secs(60 * 60);

/// How often the connected groups' credentials are looked at.
pub const EVERY: Duration = Duration::from_secs(60);

/// A credential lapsing within this many seconds is bought again: a
/// credential lasts ten minutes, and its registration with it.
pub const RENEW_WITHIN: u64 = 3 * 60;

/// The collections of a members-only pool grain reads: a photo's EXIF
/// among them, as a gallery moved there or posted with its camera's
/// settings writes it beside its photo.
pub const POOLED: [&str; 6] = [
    "social.grain.gallery",
    "social.grain.gallery.item",
    "social.grain.photo",
    "social.grain.photo.exif",
    "social.grain.favorite",
    "social.grain.comment",
];

/// What a group's labels are written as, in its spaces.
const LABEL: &str = "com.atproto.label.record";

/// What a space's policy is published as, in the group's repo there.
const POLICY: &str = "com.atproto.space.policy";

/// What the host's method listing requests to join is granted as.
const REQUESTS: &str = "rpc:org.atgrp.listJoinRequests";

/// Reads every group now and every [`BACKSTOP`], each new one as its
/// declaration arrives ([`unread`]), and every [`EVERY`] does [`minute`]'s
/// work, on the runtime this is called on, for a server with an index that
/// reads groups.
pub fn start(app: Arc<App>) {
    let Some(index) = app.index.clone().filter(|_| app.groups.is_some()) else {
        return;
    };
    let backstop = app.clone();
    tokio::spawn(async move {
        loop {
            all(&backstop).await;
            tokio::time::sleep(BACKSTOP).await;
        }
    });
    let declared = app.clone();
    tokio::spawn(async move {
        loop {
            index.declared().await;
            unread(&declared).await;
        }
    });
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            minute(&app).await;
        }
    });
}

/// What is done every [`EVERY`]: the connected groups' credentials renewed
/// ([`renew`]), and the groups not read since they were declared read
/// ([`unread`]).
pub async fn minute(app: &App) {
    renew(app, RENEW_WITHIN).await;
    unread(app).await;
}

/// Reads each group declared since it was read, new or public again.
async fn unread(app: &App) {
    let Some(index) = &app.index else { return };
    for did in index.unread_group_dids().unwrap_or_default() {
        if let Err(e) = group(app, &did).await {
            tracing::info!(%did, error = %format!("{e:#}"), "a new group failed to be read");
        }
    }
}

/// Reads every group again, whole: each declared, and each the index
/// keeps, whose face may be its members' alone and declare nothing.
pub async fn all(app: &App) {
    let Some(index) = &app.index else { return };
    let dids = match index.group_dids() {
        Ok(dids) => dids,
        Err(e) => return tracing::warn!(error = %e, "reading the groups"),
    };
    for did in dids {
        if let Err(e) = group(app, &did).await {
            tracing::info!(%did, error = %format!("{e:#}"), "a group failed to be read");
        }
    }
}

/// For each connected group: whether its host still takes its session,
/// and a new credential for each of its spaces whose credential lapses
/// within `within` seconds, renewing its registration. A group whose
/// session ended is read again, not connected.
pub async fn renew(app: &App, within: u64) {
    let Some(index) = &app.index else { return };
    for did in index.connected_groups().unwrap_or_default() {
        let renewed = async {
            let r = Reading::new(app, &did).await?;
            r.as_group::<Value>("com.atproto.server.getSession", &[])
                .await?;
            let mut spaces = vec![super::meta(&did), super::members(&did)];
            spaces.extend(index.heard_pool(&did)?);
            spaces.extend(index.heard_forum(&did)?);
            for space in spaces {
                match r.credential(&space, within).await {
                    Err(e) if !Ended::of(&e) && no_such_space(&e) => {
                        tracing::info!(%space, error = %format!("{e:#}"), "a space gone")
                    }
                    other => drop(other?),
                }
            }
            anyhow::Ok(())
        };
        match renewed.await {
            Ok(()) => {}
            Err(e) if Ended::of(&e) => {
                if let Err(e) = group(app, &did).await {
                    tracing::info!(%did, error = %format!("{e:#}"), "a group failed to be read");
                }
            }
            Err(e) => {
                tracing::info!(%did, error = %format!("{e:#}"), "a group's credentials not renewed")
            }
        }
    }
}

/// What of a group a read reads.
enum Part<'a> {
    /// Everything.
    Whole,
    /// All but its members' records in its pool and its forum.
    Group,
    /// One member's records in its pool, writer still or not.
    Repo(&'a str),
    /// One member's posts in its forum, writer still or not.
    Forum(&'a str),
}

/// Reads `did`, a group, whole, and keeps what its spaces say.
pub async fn group(app: &App, did: &str) -> Result<()> {
    run(app, did, Part::Whole).await
}

/// Reads `did`, a group, but for its members' records in its pool.
pub async fn group_part(app: &App, did: &str) -> Result<()> {
    run(app, did, Part::Group).await
}

/// Reads `member`'s records in `group`'s pool again, whether its host's
/// writers name them or not.
pub async fn pool_repo(app: &App, group: &str, member: &str) -> Result<()> {
    run(app, group, Part::Repo(member)).await
}

/// Reads `member`'s posts in `group`'s forum again, whether its host's
/// writers name them or not.
pub async fn forum_repo(app: &App, group: &str, member: &str) -> Result<()> {
    run(app, group, Part::Forum(member)).await
}

/// A group's reads, one at a time ([`run`]), numbered as each takes its
/// turn.
///
/// The invariant that lets a call read nothing: a read that began after
/// the call was made, and succeeded, read the group as it stood when the
/// call was made, or later. So a call that, given its turn, finds such a
/// read done, of as much of the group as it would read, has what it asked
/// for and does not read it again: a host's notice of a join and the
/// joiner's own `refreshStanding` ([`super::standing`]), which come at
/// once, read the group once, not twice, and anyone calling that again
/// and again reads it once per read already under way. A read that failed
/// counts for nothing: the next call reads.
#[derive(Default)]
pub(super) struct Reads {
    /// How many reads have taken their turn: a call made when this was
    /// `n` waits for any numbered past `n`, which began after it.
    begun: AtomicU64,
    /// Held through each read, and through connecting the group.
    turn: tokio::sync::Mutex<Done>,
}

/// The number of the latest read of a group that succeeded: of all but
/// its members' records in its pool ([`Part::Group`]), or more; and of it
/// whole.
#[derive(Default)]
pub(super) struct Done {
    group: u64,
    whole: u64,
}

impl Reads {
    /// The group's turn, for what may not be done while it is read.
    pub(super) async fn turn(&self) -> tokio::sync::MutexGuard<'_, Done> {
        self.turn.lock().await
    }
}

/// Reads `part` of `did`, one read of a group at a time, unless a read of
/// as much that began after this call did succeeds first ([`Reads`]). A
/// read that finds the group's session ended reads it whole again, not
/// connected.
async fn run(app: &App, did: &str, part: Part<'_>) -> Result<()> {
    let groups = app.groups.as_deref();
    let groups = groups.ok_or_else(|| anyhow!("this server reads no groups"))?;
    let reads = groups.reading.of(did);
    let called = reads.begun.load(Ordering::SeqCst);
    let mut done = reads.turn().await;
    let covered = match part {
        Part::Whole => done.whole,
        Part::Group => done.group,
        Part::Repo(_) | Part::Forum(_) => 0,
    };
    if covered > called {
        return Ok(());
    }
    let n = reads.begun.fetch_add(1, Ordering::SeqCst) + 1;
    let mut whole = matches!(part, Part::Whole);
    let read = match read(app, did, &part).await {
        Err(e) if Ended::of(&e) => {
            session::end(app, did)?;
            whole = true;
            read(app, did, &Part::Whole).await
        }
        other => other,
    };
    if read.is_ok() && whole {
        done.whole = n;
    }
    if read.is_ok() && (whole || matches!(part, Part::Group)) {
        done.group = n;
    }
    read
}

/// Whether `e` is a host saying the group is gone, or switched off:
/// deactivated, taken down or suspended at its host, whose spaces nobody
/// may show until it is back ([`all`] reads it again); or a 404 naming no
/// error, from a host with no such methods at all. A 404 naming one, as
/// `SpaceNotFound` may come, is read by its name.
fn gone(e: &anyhow::Error) -> bool {
    grain::telemetry::refusal(e).is_some_and(|x| {
        [
            "HTTP404",
            "SpaceDeleted",
            "RepoDeactivated",
            "RepoTakendown",
            "RepoSuspended",
            "RepoNotFound",
            "GroupNotFound",
        ]
        .contains(&x.error.as_str())
    })
}

/// Whether `e` says the group's DID is no one's: its account deleted, its
/// document gone. It is no group, and never will be again.
fn no_ones(e: &anyhow::Error) -> bool {
    use atproto_client::identity::Error;
    e.downcast_ref::<Error>()
        .is_some_and(|e| matches!(e, Error::NoSuchDid(_)))
}

/// Whether `e` is a host refusing Grain as the app asking, not the group
/// or its session: a space whose policy names other apps. Nothing about
/// the group follows from it, and its session holds.
fn app_refused(e: &anyhow::Error) -> bool {
    grain::telemetry::refusal(e).is_some_and(|x| x.error == "AppNotAuthorized")
}

async fn read(app: &App, did: &str, part: &Part<'_>) -> Result<()> {
    let index = app.index.as_ref().ok_or_else(|| anyhow!("no index"))?;
    let r = match Reading::new(app, did).await {
        Ok(r) => r,
        // What was kept of it goes, and its session with it.
        Err(e) if no_ones(&e) => {
            session::end(app, did)?;
            return Ok(index.forget_group(did)?);
        }
        Err(e) => return Err(e),
    };
    if let Part::Repo(member) = part {
        let pool = index.heard_pool(did)?;
        let Some(pool) = pool.filter(|_| r.connected()) else {
            return Ok(());
        };
        // A notice is proved by its token alone: what it names is read
        // again, a writer taken out (leaving, put out) as anyone is, a
        // space credential reaching any repo in the space: their records
        // are still theirs, which Grain shows its members no more
        // (`pooled_by`) but their author still. A read that fails changes
        // nothing kept.
        let records = pool_records(&r, &pool, member).await?;
        return Ok(index.keep_pool_repo(did, member, &records)?);
    }
    if let Part::Forum(member) = part {
        let forum = index.heard_forum(did)?;
        let Some(forum) = forum.filter(|_| r.connected()) else {
            return Ok(());
        };
        // As a member's pool is read again on a notice ([`Part::Repo`]).
        let posts = forum_posts(&r, &forum, member).await?;
        return Ok(index.keep_forum_repo(did, member, &posts)?);
    }

    let meta = super::meta(did);
    let records = match r.records(&meta, did, None).await {
        Ok(records) => records,
        // Gone, or switched off at its host: what was kept of it goes, and
        // its session, if any, stays for when it is back.
        Err(e) if gone(&e) => return Ok(index.forget_group(did)?),
        Err(e) if app_refused(&e) => return Err(e),
        // A session that reads the group's meta no more has ended.
        Err(e) if r.connected() && no_such_space(&e) => return Err(e.context(Ended)),
        // Its host lets nobody but its members read its meta space: its
        // face is theirs, and Grain, not one of them, keeps none of it.
        Err(e) if no_such_space(&e) => {
            let private = Group {
                did: did.to_string(),
                handle: grain::identity::handle(&app.ctx, did).await,
                galleries: "none".into(),
                roles: json!({}),
                meta_refused: true,
                host: host_service(app, did, &r.host).await,
                ..Group::default()
            };
            return Ok(index.keep_group(&private)?);
        }
        Err(e) => return Err(e),
    };
    let mut kept = profile(did, &records);
    kept.handle = grain::identity::handle(&app.ctx, did).await;
    kept.host = host_service(app, did, &r.host).await;
    if r.connected() {
        members(app, &r, &mut kept).await?;
        kept.requests = requests(index, &r).await?;
        // Connected, its galleries are public where it has no pool: its
        // members' public galleries submitted to it.
        kept.galleries = "public".into();
    }
    let anyone = r.anyone();
    let pool_reader = match read_space(&r, &anyone, did, super::POOL).await? {
        Ok(pool) => {
            kept.pool = Some(super::pool(did));
            kept.pool_public = pool.public;
            kept.pool_as_group = pool.as_group;
            kept.galleries = if pool.public { "public" } else { "members" }.into();
            kept.labels.extend(pool.labels);
            for m in &mut kept.members {
                m.spaces = posts_in_spaces(app, &m.did).await;
            }
            Some(pool.reader)
        }
        Err(_) => None,
    };
    let listed = std::mem::take(&mut kept.forum_unread);
    let forum_reader = match read_space(&r, &anyone, did, grain::space::FORUM).await? {
        Ok(forum) => {
            kept.forum = Some(super::forum(did));
            kept.forum_public = forum.public;
            kept.forum_as_group = forum.as_group;
            kept.labels.extend(forum.labels);
            Some(forum.reader)
        }
        // One its members space lists that Grain reads neither way, its
        // session not granted it: for its admins to connect Grain again.
        Err(ungranted) => {
            kept.forum_unread = listed && ungranted;
            None
        }
    };
    index.keep_group(&kept)?;
    if let (Part::Whole, Some(reader), Some(pool)) = (part, pool_reader, &kept.pool) {
        let members: Vec<&str> = kept
            .members
            .iter()
            .filter(|m| m.spaces)
            .map(|m| m.did.as_str())
            .collect();
        whole_pool(index, reader, did, pool, &members).await?;
    }
    if let (Part::Whole, Some(reader), Some(forum)) = (part, forum_reader, &kept.forum) {
        whole_forum(index, reader, did, forum).await?;
    }
    // Its handle, once it resolves to it, for a page naming the group by
    // it to find it.
    if let Some(handle) = &kept.handle {
        let known = index.repo(did)?.and_then(|(h, _)| h);
        if known.as_deref() != Some(handle.as_str()) {
            index.track(did)?;
            index.set_handle(did, handle)?;
        }
    }
    Ok(())
}

/// Each writer's records in `group`'s `pool` read again, each of its
/// `members`' whose PDS serves spaces, and those of anyone who writes there
/// no more whose records are kept, as one who left, whose records their
/// author still sees: a PDS need not tell the group's host of a write into
/// it (Bluesky's did not of a gallery moved there), so the host's writers
/// may not name a member who wrote. A repo whose PDS fails to answer, or
/// that is not there, keeps what was kept of it, until the next read.
async fn whole_pool(
    index: &crate::index::Index,
    r: &Reading<'_>,
    group: &str,
    pool: &str,
    members: &[&str],
) -> Result<()> {
    let mut repos = r.writers(pool).await?;
    let kept = index.pool_repos(group)?;
    for repo in members.iter().map(|m| m.to_string()).chain(kept) {
        if !repos.contains(&repo) {
            repos.push(repo);
        }
    }
    for member in &repos {
        match pool_records(r, pool, member).await {
            Ok(records) => index.keep_pool_repo(group, member, &records)?,
            Err(e) if Ended::of(&e) => return Err(e),
            Err(e) => {
                tracing::info!(%group, %member, error = %format!("{e:#}"), "a member's pool failed to be read")
            }
        }
    }
    Ok(())
}

/// One of a group's spaces as Grain reads it ([`read_space`]).
struct SpaceRead<'r, 'a> {
    reader: &'r Reading<'a>,
    /// Whether as the group, hearing of its changes; else as anyone.
    as_group: bool,
    /// Whether its policy lets anyone read it.
    public: bool,
    /// The group's labels standing there.
    labels: Vec<(String, String)>,
}

/// The group `did`'s space of `kind`, keyed `self`, read as its policy
/// lets Grain, as the Atmosphere Groups spec has a space's policy say who
/// reads it: as the group, where the session an admin gave Grain may read
/// it, which registers Grain to hear of its changes; else as anyone,
/// where its policy lets anyone read it (`publicRead`); else not at all,
/// and then whether the session was refused it for want of its scope
/// (`ScopeMissing`), as one given before Grain asked for it is. Its policy
/// is the one its host publishes there; one read as anyone lets anyone
/// read it.
async fn read_space<'r, 'a>(
    r: &'r Reading<'a>,
    anyone: &'r Reading<'a>,
    did: &str,
    kind: &str,
) -> Result<Result<SpaceRead<'r, 'a>, bool>> {
    let space = grain::space::space(did, kind);
    let named = space.to_string();
    let mut ungranted = false;
    let readers = [(r, true), (anyone, false)];
    for (reader, as_group) in readers.into_iter().filter(|(_, g)| !g || r.connected()) {
        match reader.credential(&named, RENEW_WITHIN).await {
            Ok(_) => {}
            // None, none this reader may read (a session not granted it, a
            // members-only space as anyone), or one whose policy names
            // other apps.
            Err(e) if !Ended::of(&e) && (app_refused(&e) || no_such_space(&e)) => {
                let refusal = grain::telemetry::refusal(&e);
                ungranted |= as_group && refusal.is_some_and(|x| x.error == "ScopeMissing");
                continue;
            }
            Err(e) => return Err(e),
        }
        let records = reader.records(&named, did, None).await?;
        let public = records
            .iter()
            .any(|p| p["collection"] == POLICY && p["value"]["policy"]["publicRead"] == true);
        let labels: Vec<Value> = records
            .into_iter()
            .filter(|x| x["collection"] == LABEL)
            .collect();
        return Ok(Ok(SpaceRead {
            reader,
            as_group,
            public: public || !as_group,
            labels: standing(&space, &labels),
        }));
    }
    Ok(Err(ungranted))
}

/// Each writer's posts in `group`'s `forum` read again, and those kept of
/// anyone who writes there no more let go: the host keeps its writers to
/// the group's members, as a public space lets no one else's records in.
/// A repo whose PDS fails to answer, or that is not there, keeps what was
/// kept of it, until the next read.
async fn whole_forum(
    index: &crate::index::Index,
    r: &Reading<'_>,
    group: &str,
    forum: &str,
) -> Result<()> {
    let repos = r.writers(forum).await?;
    for kept in index.forum_repos(group)? {
        if !repos.contains(&kept) {
            index.keep_forum_repo(group, &kept, &[])?;
        }
    }
    for member in &repos {
        match forum_posts(r, forum, member).await {
            Ok(posts) => index.keep_forum_repo(group, member, &posts)?,
            Err(e) if Ended::of(&e) => return Err(e),
            Err(e) => {
                tracing::info!(%group, %member, error = %format!("{e:#}"), "a member's forum failed to be read")
            }
        }
    }
    Ok(())
}

/// The service `did`'s members reach its host at, `host`, its PDS
/// ([`super::host`]): none where the host names none, which leaves the
/// group's members nothing to call there from Grain.
async fn host_service(app: &App, did: &str, host: &str) -> Option<String> {
    let groups = app.groups.as_deref()?;
    match groups.hosts.service(app, host).await {
        Ok(service) => Some(service),
        Err(e) => {
            tracing::info!(%did, %host, error = %format!("{e:#}"), "a group's host names no service for its members");
            None
        }
    }
}

/// The group `did` as its meta space's `records` say: its profile and how
/// it is joined, not connected.
fn profile(did: &str, records: &[Value]) -> Group {
    let text = |v: &Value| v.as_str().map(str::to_string);
    let mut kept = Group {
        did: did.to_string(),
        galleries: "none".into(),
        roles: json!({}),
        ..Group::default()
    };
    for r in records {
        let v = &r["value"];
        match r["collection"].as_str() {
            Some("org.atgrp.about") => {
                kept.display_name = text(&v["displayName"]);
                kept.description = text(&v["description"]);
                let avatar = BlobRef::from_json(&v["avatar"]);
                kept.avatar = avatar.map(|blob| blob.cid.to_string());
                kept.url = text(&v["website"]);
            }
            Some("org.atgrp.config") => kept.join_policy = text(&v["joinPolicy"]),
            _ => {}
        }
    }
    kept
}

/// The rules among `records`, the group `did`'s members space's, in their
/// order, each named by its URI there.
fn rules(did: &str, records: &[Value]) -> Vec<Rule> {
    let space = grain::space::space(did, grain::space::MEMBERS);
    let mut rules: Vec<(i64, String, Rule)> = Vec::new();
    for r in records {
        let (v, rkey) = (&r["value"], r["rkey"].as_str().unwrap_or_default());
        if r["collection"].as_str() != Some("org.atgrp.rule") {
            continue;
        }
        let Some(title) = v["title"].as_str() else {
            continue;
        };
        let rule = Rule {
            uri: grain::space::record(&space, did, "org.atgrp.rule", rkey),
            title: title.to_string(),
            text: v["text"].as_str().map(str::to_string),
        };
        let order = v["order"].as_i64().unwrap_or(i64::MAX);
        rules.push((order, rkey.to_string(), rule));
    }
    rules.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    rules.into_iter().map(|(_, _, r)| r).collect()
}

/// Who is in the group, with what roles and whether they confirmed it, its
/// rules, its roles, and its labels on them, from its members space, into
/// `kept`.
async fn members(app: &App, r: &Reading<'_>, kept: &mut Group) -> Result<()> {
    let did = kept.did.clone();
    let space = super::members(&did);
    let records = r.records(&space, &did, None).await?;
    kept.rules = rules(&did, &records);
    let mut roles = Map::new();
    let mut held: Vec<(String, Vec<String>)> = Vec::new();
    let mut labels = Vec::new();
    for rec in &records {
        let (v, rkey) = (&rec["value"], rec["rkey"].as_str().unwrap_or_default());
        match rec["collection"].as_str() {
            Some("org.atgrp.role") => {
                let permissions = v["permissions"].as_array().into_iter().flatten();
                let permissions: Vec<&str> = permissions.filter_map(Value::as_str).collect();
                let role = json!({
                    "name": v["displayName"].as_str().unwrap_or(rkey),
                    "default": v["default"] == true,
                    "actions": actions(&permissions),
                });
                roles.insert(rkey.to_string(), role);
            }
            Some("org.atgrp.membership") => {
                let theirs = v["roles"].as_array().into_iter().flatten();
                let theirs = theirs.filter_map(|r| r.as_str().map(str::to_string));
                held.push((rkey.to_string(), theirs.collect()));
            }
            Some(LABEL) => labels.push(rec.clone()),
            // A forum on redth.at among the spaces it indexes: one Grain may
            // not read until [`read_forum`] reads it.
            Some("org.atgrp.space") if v["space"] == super::forum(&did).as_str() => {
                kept.forum_unread = true
            }
            _ => {}
        }
    }
    // A confirmation is a member's own record in the space, in their repo.
    let mut confirmed = HashSet::new();
    let members: HashSet<&str> = held.iter().map(|(d, _)| d.as_str()).collect();
    for writer in r.writers(&space).await? {
        if !members.contains(writer.as_str()) {
            continue;
        }
        let theirs = r.records(&space, &writer, Some("org.atgrp.confirmation"));
        match theirs.await {
            Ok(found) if !found.is_empty() => drop(confirmed.insert(writer)),
            Ok(_) => {}
            Err(e) if Ended::of(&e) => return Err(e),
            Err(e) => tracing::info!(%writer, error = %format!("{e:#}"), "a confirmation unread"),
        }
    }
    let handles = grain::identity::handles(&app.ctx, members.iter().copied()).await;
    kept.member_count = Some(held.len() as i64);
    kept.members = held
        .into_iter()
        .map(|(did, roles)| Member {
            handle: handles.get(&did).cloned(),
            confirmed: confirmed.contains(&did),
            did,
            roles,
            spaces: false,
        })
        .collect();
    kept.roles = Value::Object(roles);
    kept.labels = standing(&grain::space::space(&did, grain::space::MEMBERS), &labels);
    Ok(())
}

/// Who asked to join the group, where its session may list them; none
/// where it may not, as its host's word on a member who may not admit.
async fn requests(index: &crate::index::Index, r: &Reading<'_>) -> Result<Vec<Request>> {
    let granted = index.group_session(&r.group)?.map(|s| s.scope);
    let asks = granted.is_some_and(|s| s.split(' ').any(|s| s.starts_with(REQUESTS)));
    if !asks {
        return Ok(Vec::new());
    }
    let group = r.group.clone();
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..50 {
        // The session is the group's own: the host knows the group by it.
        let mut params = vec![("limit", "100")];
        if let Some(c) = &cursor {
            params.push(("cursor", c));
        }
        let page = r.as_group::<Value>("org.atgrp.listJoinRequests", &params);
        let page = match page.await {
            Ok(page) => page,
            Err(e) if Ended::of(&e) => return Err(e),
            Err(e) => {
                tracing::info!(%group, error = %format!("{e:#}"), "its requests to join unread");
                return Ok(Vec::new());
            }
        };
        let asked = page["requests"].as_array().cloned().unwrap_or_default();
        for q in &asked {
            let (Some(did), Some(at)) = (q["member"].as_str(), q["createdAt"].as_str()) else {
                continue;
            };
            out.push(Request {
                did: did.to_string(),
                handle: q["actor"]["handle"].as_str().map(str::to_string),
                message: q["message"].as_str().map(str::to_string),
                created_at: at.to_string(),
            });
        }
        match page["cursor"].as_str() {
            Some(next) if !asked.is_empty() && cursor.as_deref() != Some(next) => {
                cursor = Some(next.to_string())
            }
            _ => break,
        }
    }
    Ok(out)
}

/// `member`'s records in `pool`, of the collections grain reads.
async fn pool_records(r: &Reading<'_>, pool: &str, member: &str) -> Result<Vec<PoolRecord>> {
    let now = grain::keys::now_iso();
    let records = r.records(pool, member, None).await?;
    Ok(records
        .into_iter()
        .filter_map(|rec| {
            let collection = rec["collection"].as_str()?;
            if !POOLED.contains(&collection) {
                return None;
            }
            let created = rec["value"]["createdAt"].as_str();
            Some(PoolRecord {
                collection: collection.to_string(),
                did: member.to_string(),
                rkey: rec["rkey"].as_str()?.to_string(),
                cid: rec["cid"].as_str().unwrap_or_default().to_string(),
                created_at: created.unwrap_or(&now).to_string(),
                value: rec["value"].clone(),
            })
        })
        .collect())
}

/// `member`'s posts in `forum` that hold pictures (an embed of
/// `at.redth.forum.post#images`, each image a blob), the rest of their
/// posts, comments and votes there left alone.
async fn forum_posts(r: &Reading<'_>, forum: &str, member: &str) -> Result<Vec<ForumPost>> {
    let now = grain::keys::now_iso();
    let records = r
        .records(forum, member, Some(grain::space::FORUM_POST))
        .await?;
    Ok(records
        .into_iter()
        .filter(|rec| pictured(&rec["value"]))
        .filter_map(|rec| {
            // Its time as it says, where that is a datetime: what the
            // posts are listed by, and answered as.
            let created = rec["value"]["createdAt"].as_str();
            let created = created.filter(|c| atproto::lexicon::is_datetime(c));
            Some(ForumPost {
                did: member.to_string(),
                rkey: rec["rkey"].as_str()?.to_string(),
                cid: rec["cid"].as_str().unwrap_or_default().to_string(),
                created_at: created.unwrap_or(&now).to_string(),
                value: rec["value"].clone(),
            })
        })
        .collect())
}

/// Whether `post`, an `at.redth.forum.post`, shares pictures: its embed is
/// its images, at least one a blob.
fn pictured(post: &Value) -> bool {
    let embed = &post["embed"];
    let images = embed["images"].as_array();
    embed["$type"] == "at.redth.forum.post#images"
        && images.is_some_and(|i| i.iter().any(|i| BlobRef::from_json(&i["image"]).is_some()))
}

/// What a label in a space names: a record in a space as its record URI
/// (`at://<author>/<collection>/<rkey>`), as grain names it; anything else
/// as it is.
fn subject(uri: &str) -> String {
    match SpaceRecordUri::parse(uri) {
        Ok(r) => format!("at://{}/{}/{}", r.author, r.collection, r.rkey),
        Err(_) => uri.to_string(),
    }
}

/// The labels `records`, label records of the group's in `space`, leave
/// standing, `(subject, value)`, as `atproto::space::standing_labels`
/// reads them: of each subject, version and value, the one made latest,
/// until it expires; none on a record of another space.
fn standing(space: &SpaceRef, records: &[Value]) -> Vec<(String, String)> {
    let labels: Vec<SpaceLabel> = records
        .iter()
        .filter_map(|r| SpaceLabel::from_json(&r["value"]).ok())
        .collect();
    let now = grain::keys::now_secs();
    let standing = standing_labels(space, &labels, now).into_iter();
    let mut out: Vec<(String, String)> =
        standing.map(|l| (subject(&l.uri), l.val.clone())).collect();
    // Two versions of one subject labelled alike are one label of it here.
    out.sort();
    out.dedup();
    out
}

/// Whether `member` may configure the group, as the `records` of its
/// members space say: a role their membership names grants
/// `group.configure` ([`actions`]).
pub fn configures(records: &[Value], member: &str) -> bool {
    let of = |collection: &str, rkey: &str| {
        records.iter().find(|r| {
            r["collection"].as_str() == Some(collection) && r["rkey"].as_str() == Some(rkey)
        })
    };
    let Some(membership) = of("org.atgrp.membership", member) else {
        return false;
    };
    let held = membership["value"]["roles"]
        .as_array()
        .into_iter()
        .flatten();
    held.filter_map(Value::as_str)
        .filter_map(|role| of("org.atgrp.role", role))
        .any(|role| {
            let permissions = role["value"]["permissions"]
                .as_array()
                .into_iter()
                .flatten();
            let permissions: Vec<&str> = permissions.filter_map(Value::as_str).collect();
            actions(&permissions).contains(&"group.configure")
        })
}

/// The actions each of the group's permission sets grants, as its
/// permissions do (group-host's `rbac::actions_of` over the set's
/// lexicon): `authManageAdmin` everything the others do and
/// `group.configure`, `authManageMembers` letting people in and out and
/// assigning roles, `authModerate` ejecting and the moderation queue, and
/// `authManageBasic`, the about record and rules, none the host asks about.
const SETS: [(&str, &[&str]); 4] = [
    (
        "authManageAdmin",
        &[
            "admit",
            "role.assign",
            "eject",
            "invite",
            "mod.read",
            "mod.resolve",
            "group.configure",
        ],
    ),
    (
        "authManageMembers",
        &["admit", "role.assign", "eject", "invite"],
    ),
    ("authModerate", &["eject", "mod.read", "mod.resolve"]),
    ("authManageBasic", &[]),
];

/// What a role's group-wide `permissions` let its holders do, by the
/// names a group host's methods ask about them by (`admit`, `eject`,
/// `role.assign`, `group.configure`, ...), as group-host reads them
/// (its `rbac::actions_of`).
fn actions(permissions: &[&str]) -> Vec<&'static str> {
    const NS: &str = "org.atgrp";
    let query = |scope: &str, name: &str| -> Vec<String> {
        let q = scope.split_once('?').map_or("", |(_, q)| q);
        q.split('&')
            .filter_map(|kv| kv.split_once('='))
            .filter(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
            .collect()
    };
    let mut out: Vec<&'static str> = Vec::new();
    let mut add = |a: &'static str| {
        if !out.contains(&a) {
            out.push(a);
        }
    };
    for scope in permissions {
        if let Some(set) = scope.strip_prefix(&format!("include:{NS}.")) {
            let granted = SETS.iter().find(|(name, _)| *name == set);
            granted
                .into_iter()
                .flat_map(|(_, a)| a.iter())
                .for_each(|a| add(a));
        } else if let Some(rest) = scope.strip_prefix("space:") {
            let kind = rest.split('?').next().unwrap_or_default();
            let collections = query(scope, "collection");
            let any = collections.is_empty() || collections.iter().any(|c| c == "*");
            let manage = query(scope, "manage");
            let members = kind == "*" || kind == format!("{NS}.members");
            if members
                && manage.is_empty()
                && (any || collections.contains(&format!("{NS}.membership")))
            {
                let named = query(scope, "action");
                for (write, action) in [
                    ("create", "admit"),
                    ("update", "role.assign"),
                    ("delete", "eject"),
                ] {
                    if named.is_empty() || named.iter().any(|n| n == write) {
                        add(action);
                    }
                }
            }
            if kind == format!("{NS}.inbox") && collections.contains(&format!("{NS}.invite")) {
                add("invite");
            } else if kind == "*" {
                for (m, action) in [
                    ("create", "space.create"),
                    ("update", "space.configure"),
                    ("delete", "space.delete"),
                ] {
                    if manage.iter().any(|x| x == m) {
                        add(action);
                    }
                }
                if manage.is_empty() && (any || collections.iter().any(|c| c == LABEL)) {
                    add("label");
                }
            }
        } else if let Some(rpc) = scope.strip_prefix("rpc:") {
            match rpc.split('?').next() {
                Some(m) if m == format!("{NS}.mod.querySubjects") => add("mod.read"),
                Some(m) if m == format!("{NS}.mod.querySubjectHistory") => add("mod.read"),
                Some(m) if m == format!("{NS}.mod.updateSubject") => add("mod.resolve"),
                _ => {}
            }
        }
    }
    out
}

/// Whether `did`'s PDS serves spaces, as last found ([`crate::spaces`]);
/// one that cannot be found, no.
async fn posts_in_spaces(app: &App, did: &str) -> bool {
    let Ok(pds) = grain::identity::resolve_pds(&app.ctx, did).await else {
        return false;
    };
    crate::spaces::support(app, &pds, false)
        .await
        .is_ok_and(|s| s.supported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_server_without_groups_or_an_index_reads_none() {
        use crate::groups::session::tests::app;
        let refused = group(&app(false, true), "did:plc:g").await.unwrap_err();
        assert_eq!(refused.to_string(), "this server reads no groups");
        let refused = group(&app(true, false), "did:plc:g").await.unwrap_err();
        assert_eq!(refused.to_string(), "no index");
    }

    #[test]
    fn a_roles_permissions_say_what_it_does() {
        let admin = actions(&["include:org.atgrp.authManageAdmin"]);
        assert!(admin.contains(&"group.configure") && admin.contains(&"admit"));
        let doorman = actions(&["include:org.atgrp.authManageMembers"]);
        assert!(doorman.contains(&"admit") && !doorman.contains(&"group.configure"));
        let moderator = actions(&["include:org.atgrp.authModerate"]);
        assert_eq!(moderator, ["eject", "mod.read", "mod.resolve"]);
        assert!(actions(&["include:org.atgrp.authManageBasic"]).is_empty());
        let admits = actions(&[
            "space:org.atgrp.members?skey=self&collection=org.atgrp.membership&action=create",
        ]);
        assert_eq!(admits, ["admit"]);
        let labeller = actions(&["space:*?collection=com.atproto.label.record"]);
        assert_eq!(labeller, ["label"]);
        assert_eq!(
            actions(&["rpc:org.atgrp.mod.querySubjects?aud=*"]),
            ["mod.read"]
        );
        assert!(actions(&["repo:social.grain.gallery"]).is_empty());
    }

    #[test]
    fn only_a_role_that_configures_the_group_configures_it() {
        let role = |rkey: &str, permission: &str| json!({"collection": "org.atgrp.role", "rkey": rkey, "value": {"permissions": [permission]}});
        let membership = |did: &str, roles: &[&str]| json!({"collection": "org.atgrp.membership", "rkey": did, "value": {"roles": roles}});
        let records = [
            role("admin", "include:org.atgrp.authManageAdmin"),
            role("doorman", "include:org.atgrp.authManageMembers"),
            role("moderator", "include:org.atgrp.authModerate"),
            role("member", "space:social.grain.group.pool?action=read"),
            membership("did:plc:alice", &["member", "admin"]),
            membership("did:plc:bob", &["member", "moderator"]),
            membership("did:plc:carol", &["member"]),
            membership("did:plc:erin", &["member", "doorman"]),
        ];
        assert!(configures(&records, "did:plc:alice"));
        assert!(!configures(&records, "did:plc:bob"));
        assert!(!configures(&records, "did:plc:carol"));
        assert!(
            !configures(&records, "did:plc:erin"),
            "admits, but configures nothing"
        );
        assert!(!configures(&records, "did:plc:dave"), "not a member");
    }

    #[test]
    fn labels_name_records_in_spaces_as_grain_does() {
        let space =
            "at:space/did:plc:g/social.grain.group.pool/self/did:plc:a/social.grain.gallery/3k";
        assert_eq!(subject(space), "at://did:plc:a/social.grain.gallery/3k");
        assert_eq!(subject("did:plc:a"), "did:plc:a");
        let old =
            "at://did:plc:g/space/social.grain.group.pool/self/did:plc:a/social.grain.gallery/3k";
        assert_eq!(subject(old), old, "the old form names no record in a space");
        let pool = grain::space::space("did:plc:g", grain::space::POOL);
        let label = |uri: &str, cid: Option<&str>, cts: &str, exp: Option<&str>| {
            let mut v = json!({"$type": LABEL, "uri": uri, "val": "!takedown", "cts": cts});
            if let Some(cid) = cid {
                v["cid"] = cid.into();
            }
            if let Some(exp) = exp {
                v["exp"] = exp.into();
            }
            json!({"collection": LABEL, "value": v})
        };
        let elsewhere =
            "at:space/did:plc:h/social.grain.group.pool/self/did:plc:a/social.grain.gallery/3k";
        let cid = "bafyreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku";
        let standing_now = standing(
            &pool,
            &[
                // Its later word, lapsed, takes it off.
                label(space, None, "2026-01-01T00:00:00Z", None),
                label(
                    space,
                    None,
                    "2026-02-01T00:00:00Z",
                    Some("2026-03-01T00:00:00Z"),
                ),
                // Of another space's record: none of this pool's.
                label(elsewhere, None, "2026-01-01T00:00:00Z", None),
                // An account's, and a version's, which stand.
                label("did:plc:a", None, "2026-01-01T00:00:00Z", None),
                label("did:plc:b", Some(cid), "2026-01-01T00:00:00Z", None),
                label("did:plc:b", None, "2026-01-01T00:00:00Z", None),
                json!({"collection": LABEL, "value": {"uri": "did:plc:c", "val": "x"}}),
            ],
        );
        let on = |s: &str| (s.to_string(), "!takedown".to_string());
        assert_eq!(standing_now, [on("did:plc:a"), on("did:plc:b")]);
    }

    #[test]
    fn the_profile_is_its_about_and_config() {
        let cid = "bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku";
        let avatar =
            json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": "image/jpeg", "size": 1});
        let about = json!({"collection": "org.atgrp.about", "rkey": "self",
            "value": {"displayName": "Riders", "website": "https://riders.example", "avatar": avatar}});
        let config = json!({"collection": "org.atgrp.config", "rkey": "self",
            "value": {"joinPolicy": "approval"}});
        let g = profile("did:plc:g", &[about, config]);
        assert_eq!(g.display_name.as_deref(), Some("Riders"));
        assert_eq!(g.url.as_deref(), Some("https://riders.example"));
        assert_eq!(g.avatar.as_deref(), Some(cid));
        assert_eq!(g.join_policy.as_deref(), Some("approval"));
        assert_eq!(g.galleries, "none");
        assert!(g.rules.is_empty(), "rules are the members space's");
    }

    #[test]
    fn rules_come_in_their_order_named_in_the_members_space() {
        let rule = |rkey: &str, title: &str, order: i64| json!({"collection": "org.atgrp.rule", "rkey": rkey, "value": {"title": title, "text": "", "order": order}});
        let found = rules(
            "did:plc:g",
            &[rule("b", "Second", 2), rule("a", "First", 1)],
        );
        let titles: Vec<&str> = found.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["First", "Second"]);
        assert_eq!(
            found[0].uri,
            "at:space/did:plc:g/org.atgrp.members/self/did:plc:g/org.atgrp.rule/a"
        );
    }
}
