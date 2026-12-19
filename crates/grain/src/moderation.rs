//! Moderation from the command line and MCP: reporting to grain, and, for
//! its admins, what grain-serve's moderation methods do
//! (`grain-serve`'s `moderation`).
//!
//! Each call is made as the account this machine acts as
//! ([`session::me`]), with a service token from its PDS for the method,
//! naming the appview `GRAIN_APPVIEW` by its DID: `GRAIN_APPVIEW_DID`, or
//! the `did:web` of its host ([`identity::service_did`]).
//! The appview lets an admin's calls in only from the accounts it names
//! in `GRAIN_ADMIN_DIDS`.

use crate::env::Ctx;
use crate::identity;
use crate::session::{self, Session};
use crate::telemetry::xrpc;
use anyhow::{Context, Result, bail};
use atproto::AtUri;
use atproto_client::xrpc::{Auth, Xrpc};
use serde_json::{Value, json};

pub const CREATE_REPORT: &str = "com.atproto.moderation.createReport";
pub const QUERY_LABELS: &str = "com.atproto.label.queryLabels";
pub const UPDATE_STATUS: &str = "com.atproto.admin.updateSubjectStatus";
pub const GET_STATUS: &str = "com.atproto.admin.getSubjectStatus";
pub const LIST_REPORTS: &str = "social.grain.admin.listReports";
pub const RESOLVE_REPORT: &str = "social.grain.admin.resolveReport";
pub const GET_REPORT: &str = "social.grain.admin.getReport";
pub const APPLY_LABEL: &str = "social.grain.admin.applyLabel";
pub const NEGATE_LABEL: &str = "social.grain.admin.negateLabel";
pub const LIST_DEFINITIONS: &str = "social.grain.admin.listLabelDefinitions";
pub const GET_SUBJECT: &str = "social.grain.admin.getReviewSubject";
pub const DESCRIBE_LABELS: &str = "social.grain.moderation.describeLabels";
pub const ADD_REPOS: &str = "social.grain.admin.addRepos";
pub const RESYNC_REPOS: &str = "social.grain.admin.resyncRepos";
pub const LIST_ACTIONS: &str = "social.grain.admin.listAutomaticActions";
pub const GET_USAGE: &str = "social.grain.admin.getUsage";
pub const QUERY_INDEX: &str = "social.grain.admin.queryIndex";

/// The methods the command line and MCP call with a service token, which
/// an OAuth login asks to be let call ([`crate::oauth::loopback_scope`]).
pub const CALLED: &[&str] = &[
    CREATE_REPORT,
    UPDATE_STATUS,
    GET_STATUS,
    LIST_REPORTS,
    LIST_ACTIONS,
    RESOLVE_REPORT,
    GET_REPORT,
    APPLY_LABEL,
    NEGATE_LABEL,
    LIST_DEFINITIONS,
    GET_SUBJECT,
    ADD_REPOS,
    RESYNC_REPOS,
    QUERY_INDEX,
    GET_USAGE,
];

/// The reasons a report gives by a short name, and the `reasonType` each
/// is.
pub const REASONS: &[(&str, &str)] = &[
    ("spam", "com.atproto.moderation.defs#reasonSpam"),
    ("misleading", "com.atproto.moderation.defs#reasonMisleading"),
    ("sexual", "com.atproto.moderation.defs#reasonSexual"),
    ("rude", "com.atproto.moderation.defs#reasonRude"),
    ("violation", "com.atproto.moderation.defs#reasonViolation"),
    ("other", "com.atproto.moderation.defs#reasonOther"),
    ("copyright", "social.grain.moderation.defs#reasonCopyright"),
    ("nudity", "social.grain.moderation.defs#reasonNudity"),
    (
        "child-safety",
        "tools.ozone.report.defs#reasonChildSafetyOther",
    ),
];

/// The `reasonType` of `reason`: a short name of [`REASONS`], or a
/// `reasonType` grain files under a label ([`crate::labels::label_for`]).
pub fn reason_type(reason: &str) -> Result<String> {
    if let Some((_, full)) = REASONS.iter().find(|(short, _)| *short == reason) {
        return Ok(full.to_string());
    }
    if crate::labels::label_for(reason).is_some() {
        return Ok(reason.to_string());
    }
    let names: Vec<&str> = REASONS.iter().map(|(short, _)| *short).collect();
    bail!(
        "{reason}: a reason is {}, or a reasonType",
        names.join(", ")
    )
}

/// What a report or takedown is about, as atproto names it: an account
/// (`com.atproto.admin.defs#repoRef`) by its handle or DID, or a record as
/// its PDS has it now (`com.atproto.repo.strongRef`) by its `at://` URI.
/// A DID is taken as it is, so an account gone from its host can still be
/// named. In a space, by its `at:space/` address, which only its members'
/// PDSes and readers can read: in a conversation, a message
/// (`social.grain.chat.defs#messageRef`), or the conversation itself
/// (`social.grain.chat.defs#convoRef`); in a private account's space, or
/// an account's close friends', a record
/// (`social.grain.actor.defs#privateRecordRef`), or the space itself
/// (`social.grain.actor.defs#privateSpaceRef`); as named.
pub async fn subject(ctx: &Ctx, target: &str) -> Result<Value> {
    let target = target.trim().trim_start_matches('@');
    if target.starts_with("at:space/") {
        return space_subject(target);
    }
    if !target.starts_with("at://") {
        let did = account(ctx, target).await?;
        return Ok(json!({"$type": "com.atproto.admin.defs#repoRef", "did": did}));
    }
    let uri = AtUri::parse(target)?;
    let (Some(collection), Some(rkey)) = (uri.collection(), uri.rkey()) else {
        bail!("{target}: a record's URI is at://<account>/<collection>/<key>");
    };
    let did = account(ctx, uri.authority()).await?;
    let pds = identity::resolve(ctx, &did).await?.pds;
    #[derive(serde::Deserialize)]
    struct Found {
        uri: String,
        cid: String,
    }
    let found: Found = xrpc(ctx.guarded.clone(), &pds)
        .query(
            "com.atproto.repo.getRecord",
            &[("repo", &did), ("collection", collection), ("rkey", rkey)],
            None,
        )
        .await
        .with_context(|| format!("reading {target}"))?;
    Ok(json!({"$type": "com.atproto.repo.strongRef", "uri": found.uri, "cid": found.cid}))
}

/// The types of the spaces of an account's own that Grain reads and
/// moderates as one: a private account's, and its close friends'.
const OWN: [&str; 2] = ["social.grain.actor.private", "social.grain.closeFriends"];

/// A record or a space by its `at:space/` address ([`subject`]): a
/// private account's or a close friends', or else a conversation's.
pub fn space_subject(target: &str) -> Result<Value> {
    use atproto::space::{SpaceRecordUri, SpaceRef};
    if let Ok(at) = SpaceRecordUri::parse(target) {
        let kind = match OWN.contains(&at.space.kind.as_str()) {
            true => "social.grain.actor.defs#privateRecordRef",
            false => "social.grain.chat.defs#messageRef",
        };
        return Ok(json!({"$type": kind, "uri": target}));
    }
    if let Ok(space) = SpaceRef::parse(target) {
        return Ok(match OWN.contains(&space.kind.as_str()) {
            true => json!({"$type": "social.grain.actor.defs#privateSpaceRef", "space": target}),
            false => json!({"$type": "social.grain.chat.defs#convoRef", "convo": target}),
        });
    }
    bail!(
        "{target}: a record is at:space/<authority>/<type>/<key>/<author>/<collection>/<key>, a space at:space/<authority>/<type>/<key>"
    )
}

/// The DID of `account`, a DID or a handle.
pub async fn account(ctx: &Ctx, account: &str) -> Result<String> {
    let account = account.trim_start_matches('@');
    if atproto::syntax::is_did(account) {
        return Ok(account.to_string());
    }
    Ok(identity::resolve(ctx, account).await?.did)
}

/// The account or record a subject names: an account's bare DID, or a
/// record's AT-URI, as grain's reports and labels name them; a private
/// account's space, its `at:space/` URI.
pub fn subject_key(subject: &Value) -> &str {
    subject["did"]
        .as_str()
        .or(subject["uri"].as_str())
        .or(subject["space"].as_str())
        .unwrap_or_default()
}

/// Which reports, or automatic actions, a list holds: each as named, or
/// any for none.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ReportFilter<'a> {
    /// open, resolved or dismissed: a report's alone.
    pub status: Option<&'a str>,
    /// The label a report asks for: a report's alone.
    pub label: Option<&'a str>,
    /// A report's kind (report, appeal, hold), or an action's (classifier,
    /// reportThreshold, repeatOffender, bridged, csamHold).
    pub kind: Option<&'a str>,
    /// Made at or after this time.
    pub since: Option<&'a str>,
    /// Made at or before this time.
    pub until: Option<&'a str>,
}

/// grain's appview, called as the account this machine acts as.
pub struct Appview {
    ctx: Ctx,
    xrpc: Xrpc,
    me: Session,
    /// The appview's DID, which its service tokens are for.
    pub did: String,
}

impl Appview {
    pub async fn new(ctx: &Ctx) -> Result<Appview> {
        let did = match &ctx.env.appview_did {
            Some(did) => did.clone(),
            None => identity::service_did(&ctx.env.appview)
                .with_context(|| format!("GRAIN_APPVIEW {}", ctx.env.appview))?,
        };
        let me = session::me(ctx).await?;
        Ok(Appview {
            ctx: ctx.clone(),
            xrpc: xrpc(ctx.http.clone(), &ctx.env.appview),
            me,
            did,
        })
    }

    async fn auth(&self, lxm: &str) -> Result<Auth> {
        let token = (self.me)
            .service_token(&self.ctx, &self.did, lxm, None)
            .await?;
        Ok(Auth::Bearer(token))
    }

    async fn query(&self, lxm: &str, params: &[(&str, &str)]) -> Result<Value> {
        let auth = self.auth(lxm).await?;
        Ok(self.xrpc.query(lxm, params, Some(&auth)).await?)
    }

    async fn procedure(&self, lxm: &str, body: Value) -> Result<Value> {
        let auth = self.auth(lxm).await?;
        Ok(self.xrpc.procedure(lxm, Some(&body), Some(&auth)).await?)
    }

    /// Reports `target` ([`subject`]) for `reason` ([`reason_type`]).
    pub async fn report(&self, target: &str, reason: &str, text: Option<&str>) -> Result<Value> {
        let reason_type = reason_type(reason)?;
        let subject = subject(&self.ctx, target).await?;
        let mut body = json!({"reasonType": reason_type, "subject": subject});
        if let Some(text) = text {
            body["reason"] = text.into();
        }
        self.procedure(CREATE_REPORT, body).await
    }

    /// Reports, newest first: open ones unless `filter` names another
    /// status, of what else it names, past `cursor`.
    pub async fn reports(
        &self,
        filter: &ReportFilter<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Value> {
        let limit = limit.to_string();
        let mut params = vec![("limit", limit.as_str())];
        let named = [
            ("status", filter.status),
            ("label", filter.label),
            ("kind", filter.kind),
            ("since", filter.since),
            ("until", filter.until),
            ("cursor", cursor),
        ];
        params.extend(named.into_iter().filter_map(|(k, v)| Some((k, v?))));
        self.query(LIST_REPORTS, &params).await
    }

    /// What grain did of its own, newest first: of `filter`'s kind, taken
    /// from its `since` to its `until`, as each is given, past `cursor`.
    pub async fn automatic_actions(
        &self,
        filter: &ReportFilter<'_>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Value> {
        let limit = limit.to_string();
        let mut params = vec![("limit", limit.as_str())];
        let named = [
            ("kind", filter.kind),
            ("since", filter.since),
            ("until", filter.until),
            ("cursor", cursor),
        ];
        params.extend(named.into_iter().filter_map(|(k, v)| Some((k, v?))));
        self.query(LIST_ACTIONS, &params).await
    }

    /// The report `id`, in any state.
    pub async fn report_by_id(&self, id: i64) -> Result<Value> {
        let id = id.to_string();
        let found = self.query(GET_REPORT, &[("id", &id)]).await?;
        Ok(found["report"].clone())
    }

    /// Closes the open report `id`: resolving it gives out the label it
    /// asked for, dismissing it does not.
    pub async fn close(&self, id: i64, resolve: bool) -> Result<()> {
        let action = if resolve { "resolve" } else { "dismiss" };
        let body = json!({"id": id, "action": action});
        self.procedure(RESOLVE_REPORT, body).await?;
        Ok(())
    }

    /// Takes `target` ([`subject`]) down, or puts it back.
    pub async fn takedown(&self, target: &str, applied: bool) -> Result<Value> {
        let subject = subject(&self.ctx, target).await?;
        let body = json!({"subject": subject, "takedown": {"applied": applied}});
        self.procedure(UPDATE_STATUS, body).await
    }

    /// Whether `target` ([`subject`]) is taken down.
    pub async fn status(&self, target: &str) -> Result<Value> {
        let subject = subject(&self.ctx, target).await?;
        let key = subject_key(&subject);
        let param = if subject["did"].is_string() {
            "did"
        } else {
            "uri"
        };
        self.query(GET_STATUS, &[(param, key)]).await
    }

    /// Gives out the label `val` on `target` ([`subject`]), or negates it.
    pub async fn label(&self, target: &str, val: &str, negate: bool) -> Result<()> {
        let subject = subject(&self.ctx, target).await?;
        let body = json!({"uri": subject_key(&subject), "val": val});
        let lxm = if negate { NEGATE_LABEL } else { APPLY_LABEL };
        self.procedure(lxm, body).await?;
        Ok(())
    }

    /// The labels grain gives out.
    pub async fn definitions(&self) -> Result<Value> {
        self.query(LIST_DEFINITIONS, &[]).await
    }

    /// How grain is used, day by day, over the last `days` (the appview's
    /// default when none), today the last.
    pub async fn usage(&self, days: Option<u32>) -> Result<Value> {
        let days = days.map(|d| d.to_string());
        let params: Vec<(&str, &str)> = days.iter().map(|d| ("days", d.as_str())).collect();
        self.query(GET_USAGE, &params).await
    }

    /// The appview's index read by `sql`, one statement that reads.
    pub async fn query_index(&self, sql: &str) -> Result<Value> {
        self.query(QUERY_INDEX, &[("sql", sql)]).await
    }

    /// What the moderation of `account`, a handle or DID, stands at.
    pub async fn account(&self, who: &str) -> Result<Value> {
        let did = account(&self.ctx, who).await?;
        self.query(GET_SUBJECT, &[("did", &did)]).await
    }

    /// The DIDs of `accounts`, each a handle or DID.
    async fn dids(&self, accounts: &[&str]) -> Result<Vec<String>> {
        let mut dids = Vec::with_capacity(accounts.len());
        for who in accounts {
            dids.push(account(&self.ctx, who).await?);
        }
        Ok(dids)
    }

    /// Has the appview track `accounts`, each a handle or DID, and read
    /// their repos: their DIDs, and how many it did not track before.
    pub async fn add_repos(&self, accounts: &[&str]) -> Result<(Vec<String>, i64)> {
        let dids = self.dids(accounts).await?;
        let out = self.procedure(ADD_REPOS, json!({"dids": dids})).await?;
        Ok((dids, out["added"].as_i64().unwrap_or_default()))
    }

    /// Has the appview read `accounts`' repos again, each a handle or
    /// DID: their DIDs, and how many it queued.
    pub async fn resync(&self, accounts: &[&str]) -> Result<(Vec<String>, i64)> {
        let dids = self.dids(accounts).await?;
        let out = self.procedure(RESYNC_REPOS, json!({"dids": dids})).await?;
        Ok((dids, out["resyncing"].as_i64().unwrap_or_default()))
    }

    /// The labels standing on `patterns`, each a subject or a prefix
    /// ending in `*`. Anyone may ask.
    pub async fn query_labels(&self, patterns: &[&str]) -> Result<Value> {
        let params: Vec<(&str, &str)> = patterns.iter().map(|p| ("uriPatterns", *p)).collect();
        Ok(self.xrpc.query(QUERY_LABELS, &params, None).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_by_name_or_in_full() {
        assert_eq!(
            reason_type("spam").unwrap(),
            "com.atproto.moderation.defs#reasonSpam"
        );
        for (short, full) in REASONS {
            assert_eq!(reason_type(short).unwrap(), *full);
            assert!(crate::labels::label_for(full).is_some(), "{full}");
        }
        let ozone = "tools.ozone.report.defs#reasonChildSafetyCSAM";
        assert_eq!(reason_type(ozone).unwrap(), ozone);
        let why = reason_type("boring").unwrap_err().to_string();
        assert!(
            why.starts_with("boring: a reason is spam, misleading"),
            "{why}"
        );
    }

    #[test]
    fn a_record_or_a_space_by_its_space_address() {
        let space = "at:space/did:plc:a/social.grain.chat.convo/3l2fhtq5xwk2a";
        let message = format!("{space}/did:plc:b/social.grain.chat.message/3l2fhtq5xwk2b");
        let found = space_subject(&message).unwrap();
        assert_eq!(found["$type"], "social.grain.chat.defs#messageRef");
        assert_eq!(found["uri"], message.as_str());
        let found = space_subject(space).unwrap();
        assert_eq!(found["$type"], "social.grain.chat.defs#convoRef");
        assert_eq!(found["convo"], space);
        let private = "at:space/did:plc:a/social.grain.actor.private/self";
        let gallery = format!("{private}/did:plc:a/social.grain.gallery/3l2fhtq5xwk2b");
        let found = space_subject(&gallery).unwrap();
        assert_eq!(found["$type"], "social.grain.actor.defs#privateRecordRef");
        assert_eq!(found["uri"], gallery.as_str());
        let found = space_subject(private).unwrap();
        assert_eq!(found["$type"], "social.grain.actor.defs#privateSpaceRef");
        assert_eq!(subject_key(&found), private);
        let friends = "at:space/did:plc:a/social.grain.closeFriends/self";
        let story = format!("{friends}/did:plc:a/social.grain.story/3l2fhtq5xwk2b");
        let found = space_subject(&story).unwrap();
        assert_eq!(found["$type"], "social.grain.actor.defs#privateRecordRef");
        let found = space_subject(friends).unwrap();
        assert_eq!(found["$type"], "social.grain.actor.defs#privateSpaceRef");
        let why = space_subject("at:space/nope").unwrap_err().to_string();
        assert!(why.starts_with("at:space/nope: a record is"), "{why}");
    }

    #[test]
    fn a_subjects_key_is_its_did_or_its_uri() {
        let did = json!({"$type": "com.atproto.admin.defs#repoRef", "did": "did:plc:a"});
        assert_eq!(subject_key(&did), "did:plc:a");
        let uri = json!({"uri": "at://did:plc:a/x.y/z", "cid": "c"});
        assert_eq!(subject_key(&uri), "at://did:plc:a/x.y/z");
        assert_eq!(subject_key(&json!({})), "");
    }
}
