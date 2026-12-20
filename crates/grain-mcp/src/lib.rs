//! An MCP server for grain's moderation: reporting, and, for an admin of
//! grain's appview, its reports, takedowns and labels
//! ([`grain::moderation`]), as the account `grain login` last logged in,
//! or `GRAIN_IDENTIFIER`.
//!
//! What a report or label about the safety of children is about is never
//! sent to a model. An account is child safety when grain's appview says
//! so (`childSafety`: a child-safety report on it or its records, by label
//! or reason type, in any state, or a `csae` label, negated or not, or its
//! author's own), or does not say. Every report on such an account or its
//! records, and every child-safety report ([`grain::labels::child_safety`]),
//! is answered by its ids and dates alone, never its text; the account is
//! answered without its records; and acting on any of it is refused, for a
//! person to do with the `grain` command line ([`HUMAN`]). Each answer is built from the fields it may carry
//! ([`REPORT_FIELDS`], [`ACCOUNT_FIELDS`]), so a field the appview adds is
//! left out until it is named here.
//!
//! A host of MCP Apps (`io.modelcontextprotocol/ui`) draws `list_reports`
//! with the contact sheet ([`SHEET_URI`]): its reports' pictures in a grid,
//! blurred until tapped, each to resolve or dismiss, the choices sent to
//! the chat as the person's message for the agent to act on, with their
//! approval. A child-safety report carries no picture
//! (`pictures` is not among [`REPORT_FIELDS`]), and the sheet draws it
//! blank, with nothing to choose; nor whether its subject is gone
//! (`subjectGone`), which the sheet draws for the rest as a tile saying
//! so, the open ones dismissed together with one control.

use grain::env::{Ctx, Env};
use grain::labels;
use grain::moderation::{self, Appview};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, ListResourcesResult, MetaObject,
    PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    Resource, ResourceContents, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler, schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// The contact sheet, the page a host of MCP Apps draws `list_reports`'s
/// answer with.
pub const SHEET_URI: &str = "ui://grain-mcp/reports.html";

/// What an MCP App's page is.
pub const APP_MIME: &str = "text/html;profile=mcp-app";

/// The contact sheet's page: one document, all it runs and draws in it.
const SHEET: &str = include_str!("../ui/reports.html");

/// Bluesky's CDN, where an appview with none of its own draws pictures.
const BLUESKY_CDN: &str = "https://cdn.bsky.app";

/// `url`'s origin: its scheme, host and port.
fn origin(url: &str) -> &str {
    let host = url.find("://").map_or(0, |at| at + 3);
    match url[host..].find(['/', '?', '#']) {
        Some(end) => &url[..host + end],
        None => url,
    }
}

/// The origins the contact sheet loads pictures from, as `listReports`
/// names them: the appview's own, where it draws those in permissioned
/// spaces, and its CDN ([`Env::cdn`]), or Bluesky's where it has none.
pub fn picture_origins(env: &Env) -> Vec<String> {
    let cdn = env.cdn.as_deref().unwrap_or(BLUESKY_CDN);
    let mut origins = vec![origin(&env.appview).to_string(), origin(cdn).to_string()];
    origins.dedup();
    origins
}

/// `value`, an object, as `_meta`.
fn meta(value: Value) -> MetaObject {
    MetaObject(value.as_object().cloned().unwrap_or_default())
}

/// `list_reports`'s `_meta`: the page it is drawn with.
fn sheet_tool_meta() -> MetaObject {
    meta(json!({"ui": {"resourceUri": SHEET_URI}}))
}

/// What a tool says in place of what concerns the safety of a child.
pub const HUMAN: &str = "This concerns the safety of a child. What it is about is never shown to a model, and acting on it is for a person: an admin handles it with the grain command line, `grain admin reports --label csae` and `grain admin account <did>`.";

/// What a tool says of a child-safety report, besides its ids and dates.
pub const REPORT_FIELDS: &[&str] = &[
    "id",
    "subject",
    "subjectDid",
    "label",
    "reasonType",
    "reportedBy",
    "status",
    "resolvedBy",
    "resolvedAt",
    "createdAt",
    "hold",
];

/// What a tool says of an account with a child-safety report or label
/// ([`REPORT_FIELDS`] of each report).
pub const ACCOUNT_FIELDS: &[&str] = &[
    "did",
    "handle",
    "status",
    "counts",
    "privateCounts",
    "labels",
    "childSafety",
];

/// What a tool says of an automatic action that concerns the safety of a
/// child, a known-CSAM match's hold or any on an account with a
/// child-safety report or label: its ids, state and dates.
pub const ACTION_FIELDS: &[&str] = &[
    "id",
    "kind",
    "subject",
    "subjectDid",
    "state",
    "report",
    "private",
    "childSafety",
    "decidedAt",
    "createdAt",
];

/// `value` with only the fields `kept` names.
fn only(value: &Value, kept: &[&str]) -> Value {
    let all = value.as_object().cloned().unwrap_or_default();
    let kept: Map<String, Value> = all
        .into_iter()
        .filter(|(k, _)| kept.contains(&k.as_str()))
        .collect();
    Value::Object(kept)
}

/// Whether `report`, a `social.grain.admin.defs#reportView`, is about the
/// safety of a child.
pub fn child_safety(report: &Value) -> bool {
    let label = report["label"].as_str().unwrap_or_default();
    labels::child_safety(label, report["reasonType"].as_str())
}

/// `report` as a model may see it: whole, or for a child-safety one, or
/// one on an account that is (`on_child_safety`), its ids and dates and
/// why the rest is withheld.
pub fn shown_report(report: &Value, on_child_safety: bool) -> Value {
    if !on_child_safety && !child_safety(report) {
        return report.clone();
    }
    let mut shown = only(report, REPORT_FIELDS);
    shown["withheld"] = HUMAN.into();
    shown
}

/// `listReports`'s answer as a model may see it ([`shown_report`]), the
/// accounts in `clear` alone not child safety: a report naming no account
/// is taken to be on one that is.
pub fn shown_reports(found: &Value, clear: &HashSet<String>) -> Value {
    let mut shown = found.clone();
    if let Some(reports) = shown["reports"].as_array_mut() {
        for report in reports {
            let did = report["subjectDid"].as_str().unwrap_or_default();
            *report = shown_report(report, !clear.contains(did));
        }
    }
    shown
}

/// The accounts `found`, a `listReports` answer, names that grain's
/// appview says are not child safety ([`clear`]).
async fn cleared(appview: &Appview, found: &Value) -> HashSet<String> {
    let reports = found["reports"].as_array().into_iter().flatten();
    let dids: HashSet<&str> = reports.filter_map(|r| r["subjectDid"].as_str()).collect();
    let mut cleared = HashSet::new();
    for did in dids {
        if clear(appview, did).await {
            cleared.insert(did.to_string());
        }
    }
    cleared
}

/// `getReviewSubject`'s answer as a model may see it: whole, or for an
/// account with a child-safety report or label, without its records or
/// any report's text.
pub fn shown_account(found: &Value) -> Value {
    if found["childSafety"].as_bool() == Some(false) {
        return found.clone();
    }
    let mut shown = only(found, ACCOUNT_FIELDS);
    let reports = found["reports"].as_array().into_iter().flatten();
    let reports = reports.map(|r| {
        let mut r = only(r, REPORT_FIELDS);
        r["withheld"] = HUMAN.into();
        r
    });
    shown["reports"] = reports.collect::<Vec<_>>().into();
    shown["childSafety"] = true.into();
    shown["withheld"] = HUMAN.into();
    shown
}

/// `action`, a `social.grain.admin.defs#automaticAction`, as a model may
/// see it: whole, or for a known-CSAM match's hold, or an action on an
/// account grain's appview does not say is clear of child safety, its ids,
/// state and dates ([`ACTION_FIELDS`]) and why the rest is withheld.
pub fn shown_action(action: &Value) -> Value {
    let hold = action["kind"] == "csamHold";
    if !hold && action["childSafety"].as_bool() == Some(false) {
        return action.clone();
    }
    let mut shown = only(action, ACTION_FIELDS);
    shown["withheld"] = HUMAN.into();
    shown
}

/// `listAutomaticActions`'s answer as a model may see it ([`shown_action`]).
pub fn shown_actions(found: &Value) -> Value {
    let mut shown = found.clone();
    if let Some(actions) = shown["actions"].as_array_mut() {
        for action in actions {
            *action = shown_action(action);
        }
    }
    shown
}

/// The accounts a record or space named by its `at:space/` URI is of: its
/// space's owner, and a record's author.
fn space_accounts(target: &str) -> anyhow::Result<Vec<String>> {
    use atproto::space::{SpaceRecordUri, SpaceRef};
    if let Ok(at) = SpaceRecordUri::parse(target) {
        return Ok(vec![at.space.authority.to_string(), at.author.to_string()]);
    }
    let space = SpaceRef::parse(target).map_err(|e| anyhow::anyhow!("{target}: {e}"))?;
    Ok(vec![space.authority.to_string()])
}

/// A tool's answer: JSON, or an error the model can read and act on.
fn answer(res: anyhow::Result<Value>) -> Result<CallToolResult, McpError> {
    Ok(match res {
        Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
        Err(err) => CallToolResult::error(vec![ContentBlock::text(failed(&err))]),
    })
}

/// [`answer`], with its JSON as `structuredContent` too, for a page that
/// draws it.
fn structured(res: anyhow::Result<Value>) -> Result<CallToolResult, McpError> {
    Ok(match res {
        Ok(value) => CallToolResult::structured(value),
        Err(err) => CallToolResult::error(vec![ContentBlock::text(failed(&err))]),
    })
}

/// What a tool says of `err`: with, for a PDS refusing a call for want of
/// scope, how the user grants it.
fn failed(err: &anyhow::Error) -> String {
    let said = format!("{err:#}");
    match grain::oauth::out_of_scope(err) {
        true => format!("{said}\n\n{LOG_IN_AGAIN}"),
        false => said,
    }
}

/// How the user grants what their login lacks, said to the model.
const LOG_IN_AGAIN: &str = "The PDS refused this because the login grain acts with is older than what grain asks for now. Ask the user to run `grain login <handle>` in a terminal to allow it.";

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Report {
    /// An account (its handle or DID) or a record (its at:// URI).
    pub subject: String,
    /// spam, misleading, sexual, rude, violation, other, copyright, nudity
    /// or child-safety, or a com.atproto.moderation.defs#reasonType.
    pub reason: String,
    /// What the moderators should know.
    pub text: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Reports {
    /// open (the default), resolved or dismissed.
    pub status: Option<String>,
    /// Only reports asking for this label.
    pub label: Option<String>,
    /// Only reports of this kind: report (a person's), appeal, or hold (a
    /// known-CSAM match holding its subject out of view).
    pub kind: Option<String>,
    /// Only reports made at or after this time (an RFC 3339 datetime).
    pub since: Option<String>,
    /// Only reports made at or before this time (an RFC 3339 datetime).
    pub until: Option<String>,
    /// How many, newest first: 50 by default, 100 at most.
    pub limit: Option<usize>,
    /// The cursor the last page gave, for the next.
    pub cursor: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Actions {
    /// Only actions of this kind: classifier, reportThreshold,
    /// repeatOffender, bridged or csamHold.
    pub kind: Option<String>,
    /// Only actions taken at or after this time (an RFC 3339 datetime).
    pub since: Option<String>,
    /// Only actions taken at or before this time (an RFC 3339 datetime).
    pub until: Option<String>,
    /// How many, newest first: 50 by default, 100 at most.
    pub limit: Option<usize>,
    /// The cursor the last page gave, for the next.
    pub cursor: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Resolve {
    /// The report's id.
    pub id: i64,
    /// resolve (giving out the label it asks for) or dismiss.
    pub action: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Takedown {
    /// An account (its handle or DID) or a record (its at:// URI).
    pub subject: String,
    /// false puts it back; true, the default, takes it down.
    pub applied: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Subject {
    /// An account (its handle or DID) or a record (its at:// URI).
    pub subject: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Label {
    /// An account (its handle or DID), a record (its at:// URI), or a story
    /// in a private account's space (its at:space/ URI, as
    /// list_automatic_actions names it).
    pub subject: String,
    /// The label, one of list_label_definitions'.
    pub val: String,
    /// true negates it.
    pub negate: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Account {
    /// A handle or DID.
    pub actor: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct QueryLabels {
    /// Subjects (bare DIDs or at:// URIs), or prefixes ending in `*`.
    pub patterns: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Stats {
    /// How many days back, today (UTC) the last: 1 to 90, 14 unless given.
    pub days: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct Query {
    /// One SQLite statement that reads, as a SELECT.
    pub sql: String,
}

/// Whether grain's appview says the account `did` is not child safety;
/// not, when it cannot say.
async fn clear(appview: &Appview, did: &str) -> bool {
    let found = appview.account(did).await;
    found.is_ok_and(|a| a["childSafety"].as_bool() == Some(false))
}

#[derive(Clone)]
pub struct Server {
    ctx: Ctx,
}

impl Server {
    pub fn new(ctx: Ctx) -> Server {
        Server { ctx }
    }

    async fn appview(&self) -> anyhow::Result<Appview> {
        Appview::new(&self.ctx).await
    }

    /// Refuses, for a person, acting on `target`'s account when grain's
    /// appview has had a child-safety report about it or a `csae` label on
    /// it ([`HUMAN`]): for a record in a space, its author's or the
    /// space's.
    async fn not_child_safety(&self, appview: &Appview, target: &str) -> anyhow::Result<()> {
        let target = target.trim().trim_start_matches('@');
        let accounts = match target {
            t if t.starts_with("at:space/") => space_accounts(t)?,
            t if t.starts_with("at://") => vec![atproto::AtUri::parse(t)?.authority().to_string()],
            t => vec![t.to_string()],
        };
        for account in accounts {
            let did = moderation::account(&self.ctx, &account).await?;
            if !clear(appview, &did).await {
                anyhow::bail!("{HUMAN}");
            }
        }
        Ok(())
    }

    /// Refuses, for a person, closing a child-safety report
    /// ([`child_safety`], by its label or its reason type), or any report
    /// on an account that is child safety; and, failing closed, any report
    /// it cannot read by its id or judge.
    async fn not_a_child_safety_report(&self, appview: &Appview, id: i64) -> anyhow::Result<()> {
        let report = appview.report_by_id(id).await.map_err(|e| {
            anyhow::anyhow!("report {id} could not be read, so it is not closed here: {e:#}")
        })?;
        let did = report["subjectDid"].as_str();
        if report["id"].as_i64() != Some(id) || did.is_none() || child_safety(&report) {
            anyhow::bail!("{HUMAN}");
        }
        if !clear(appview, did.unwrap_or_default()).await {
            anyhow::bail!("{HUMAN}");
        }
        Ok(())
    }
}

#[tool_router]
impl Server {
    #[tool(
        description = "Report an account or a record to grain's moderators, as the account grain is logged in as. Answers the report's id."
    )]
    async fn report(&self, Parameters(p): Parameters<Report>) -> Result<CallToolResult, McpError> {
        answer(
            async {
                let appview = self.appview().await?;
                let made = appview.report(&p.subject, &p.reason, p.text.as_deref());
                Ok(json!({"id": made.await?["id"]}))
            }
            .await,
        )
    }

    #[tool(
        description = "As an admin of grain's appview (an account its GRAIN_ADMIN_DIDS names), the reports, newest first, open ones unless status says otherwise: what waits on a person, appeals among them (kind appeal). Filter by kind (report, appeal, hold) and by when each was made (since, until). Each report shows what it is about as pictures where it has any (pictures: thumbnail URLs of a photo, a story, a gallery's first photos or an account's avatar), and a host that draws MCP Apps shows the answer as a contact sheet the person picks resolve or dismiss on. A child-safety report (label csae, or a child-safety reason type), a known-CSAM match's hold, and every report on an account with any child-safety report or label, is answered by its ids, label and dates alone: its text and pictures are never shown to a model, and it is for a person to handle with the grain command line.",
        meta = sheet_tool_meta()
    )]
    async fn list_reports(
        &self,
        Parameters(p): Parameters<Reports>,
    ) -> Result<CallToolResult, McpError> {
        structured(
            async {
                let appview = self.appview().await?;
                let filter = moderation::ReportFilter {
                    status: p.status.as_deref(),
                    label: p.label.as_deref(),
                    kind: p.kind.as_deref(),
                    since: p.since.as_deref(),
                    until: p.until.as_deref(),
                };
                let limit = p.limit.unwrap_or(50);
                let found = appview.reports(&filter, limit, p.cursor.as_deref());
                let found = found.await?;
                let clear = cleared(&appview, &found).await;
                Ok(shown_reports(&found, &clear))
            }
            .await,
        )
    }

    #[tool(
        description = "As an admin, what grain did of its own, newest first, for a person to check and undo: labels its labeler gave automatically, by a classifier (porn, sexual, nudity; on a story in a private account's space too, private true), by a threshold of reports from established accounts (!hide, kind reportThreshold), on an account whose records were labelled often (sexual, kind repeatOffender), or on a bridged account's post (spam), and the holds of known-CSAM matches (kind csamHold). Each says its state: standing (no person decided it; waiting on one where it names its open report, and with none, as a classifier's porn or sexual label scored sure enough, waiting on no one), negated or confirmed. Undo one with label, its subject and val, negate true: it never comes back. Confirm one by resolving its report (resolve_report with its report). Filter by kind and by when it was taken (since, until). A child-safety action (a csamHold, or any on an account with a child-safety report or label) is answered by its ids, state and dates alone, and acting on it is for a person with the grain command line."
    )]
    async fn list_automatic_actions(
        &self,
        Parameters(p): Parameters<Actions>,
    ) -> Result<CallToolResult, McpError> {
        answer(
            async {
                let appview = self.appview().await?;
                let filter = moderation::ReportFilter {
                    kind: p.kind.as_deref(),
                    since: p.since.as_deref(),
                    until: p.until.as_deref(),
                    ..Default::default()
                };
                let limit = p.limit.unwrap_or(50);
                let found = appview.automatic_actions(&filter, limit, p.cursor.as_deref());
                Ok(shown_actions(&found.await?))
            }
            .await,
        )
    }

    #[tool(
        description = "As an admin, close an open report: resolve gives out the label it asks for on its subject, dismiss gives out nothing, but for a report grain filed of its own asking for a label a classifier gave: dismissing that takes the label back. An appeal (reasonType reasonAppeal, by the subject's owner, label the takedown or label it appeals): resolve grants it, undoing that and putting an account back; dismiss denies it. Either way its maker is told. A child-safety report, or any report on an account with a child-safety report or label, is refused: a person closes it with the grain command line."
    )]
    async fn resolve_report(
        &self,
        Parameters(p): Parameters<Resolve>,
    ) -> Result<CallToolResult, McpError> {
        answer(
            async {
                let resolve = match p.action.as_str() {
                    "resolve" => true,
                    "dismiss" => false,
                    _ => anyhow::bail!("action is resolve or dismiss"),
                };
                let appview = self.appview().await?;
                self.not_a_child_safety_report(&appview, p.id).await?;
                appview.close(p.id, resolve).await?;
                Ok(json!({"id": p.id, "status": if resolve { "resolved" } else { "dismissed" }}))
            }
            .await,
        )
    }

    #[tool(
        description = "As an admin, take an account or a record down, or put it back (applied false). Refused for an account with a child-safety report or label, or a record of one: a person acts on it with the grain command line."
    )]
    async fn takedown(
        &self,
        Parameters(p): Parameters<Takedown>,
    ) -> Result<CallToolResult, McpError> {
        answer(
            async {
                let appview = self.appview().await?;
                self.not_child_safety(&appview, &p.subject).await?;
                let applied = p.applied.unwrap_or(true);
                appview.takedown(&p.subject, applied).await
            }
            .await,
        )
    }

    #[tool(description = "As an admin, whether an account or a record is taken down.")]
    async fn moderation_status(
        &self,
        Parameters(p): Parameters<Subject>,
    ) -> Result<CallToolResult, McpError> {
        answer(async { self.appview().await?.status(&p.subject).await }.await)
    }

    #[tool(
        description = "As an admin, give out a label on an account or a record as grain's labeler, or negate it: negating one grain gave automatically (see list_automatic_actions), on a story in a private account's space by its at:space/ URI too, undoes it for good. The csae label, and any label on an account with a child-safety report or label, are refused: a person gives those with the grain command line. A takedown is the takedown tool's."
    )]
    async fn label(&self, Parameters(p): Parameters<Label>) -> Result<CallToolResult, McpError> {
        answer(
            async {
                if p.val == labels::CSAE {
                    anyhow::bail!("{HUMAN}");
                }
                let appview = self.appview().await?;
                self.not_child_safety(&appview, &p.subject).await?;
                let negate = p.negate.unwrap_or(false);
                appview.label(&p.subject, &p.val, negate).await?;
                Ok(json!({"subject": p.subject, "val": p.val, "neg": negate}))
            }
            .await,
        )
    }

    #[tool(
        description = "As an admin, an account's moderation whole: whether it is taken down, the labels on it and its records, every report about them, its newest records of each kind with their counts, and likewise its records in private accounts' spaces (privateRecords, privateCounts), each by its at:space/ URI with the labels Grain's classifiers give standing on it. For an account with a child-safety report or label (childSafety true), only its ids, status, counts and labels, and its reports' ids and dates: its records, public or private, and any report's text are never shown to a model, and it is for a person to review with the grain command line."
    )]
    async fn account(
        &self,
        Parameters(p): Parameters<Account>,
    ) -> Result<CallToolResult, McpError> {
        answer(
            async {
                Ok(shown_account(
                    &self.appview().await?.account(&p.actor).await?,
                ))
            }
            .await,
        )
    }

    #[tool(description = "As an admin, the labels grain's labeler gives out, and what each means.")]
    async fn list_label_definitions(&self) -> Result<CallToolResult, McpError> {
        answer(async { self.appview().await?.definitions().await }.await)
    }

    #[tool(
        description = "As an admin, how grain is used, day by day: the network (accounts, writers and active accounts this week and month), records and requests per day, calls per route and how many accounts made them, who each feature flag is on for, when that changed and how many used what it gates, and how many new accounts went on to post. Internal accounts (the admins and those any flag names) are left out of every count of accounts. Over the last days, 14 unless given."
    )]
    async fn stats(&self, Parameters(p): Parameters<Stats>) -> Result<CallToolResult, McpError> {
        answer(async { self.appview().await?.usage(p.days).await }.await)
    }

    #[tool(
        description = "As an admin, read grain's index by SQL: one SQLite statement that reads, stopped after 5 seconds, answered with at most 1000 rows (truncated says there were more). A table a collection (gallery, photo, gallery_item, favorite, comment, follow, story, profile), who and what is read (repo, preference, mute, story_view, usage_account, usage_call), and more: list them with SELECT name, sql FROM sqlite_master. Times are ISO text in UTC. Keys, tokens, messages, what private accounts, close friends and members-only pools share, reports and labels are never read: a query naming their tables is refused, so do not look for another way to them. Some tables answer without some rows: what accounts a child-safety report or label is about wrote, secret groups, and views of stories in spaces; counts of them are short by those."
    )]
    async fn query(&self, Parameters(p): Parameters<Query>) -> Result<CallToolResult, McpError> {
        answer(async { self.appview().await?.query_index(&p.sql).await }.await)
    }

    #[tool(
        description = "The labels standing on subjects (bare DIDs or at:// URIs) or on prefixes ending in *. Anyone may ask."
    )]
    async fn query_labels(
        &self,
        Parameters(p): Parameters<QueryLabels>,
    ) -> Result<CallToolResult, McpError> {
        answer(
            async {
                let patterns: Vec<&str> = p.patterns.iter().map(String::as_str).collect();
                self.appview().await?.query_labels(&patterns).await
            }
            .await,
        )
    }
}

/// What the server says it is for, as it starts.
const INSTRUCTIONS: &str = "Moderation of grain, a photo sharing app on atproto. Report an account or record with report. An admin of grain's appview (an account its GRAIN_ADMIN_DIDS names) reads reports with list_reports, how grain is used with stats, its index by SQL with query, and an account's moderation with account, closes reports with resolve_report, takes accounts and records down or puts them back with takedown (see moderation_status), and gives out or negates labels with label (see list_label_definitions and query_labels). grain also acts of its own, at once and reversibly: its classifiers label porn, sexual and nudity; a gallery, story, photo or comment reported by enough established accounts within a day is hidden (!hide) pending review; an account whose records it labelled porn or sexual often in a week is labelled sexual. list_automatic_actions reads every such action, and the holds of known-CSAM matches, newest first, by kind and time, each standing, negated or confirmed; label with negate true undoes one for good, and resolve_report with its report confirms it. What waits on a person is the open reports (list_reports, appeals among them with kind appeal) and the standing actions. Anything about the safety of a child (a child-safety report, a known-CSAM hold, or the csae label) is never shown here: such a report, action or account is answered by its ids and dates alone, and acting on it is refused, for a person to handle with the grain command line (`grain admin reports --label csae`, `grain admin account <did>`). Do not try to work around this: tell the user it needs them.";

impl Server {
    /// The contact sheet as `resources/list` names it.
    fn sheet() -> Resource {
        Resource::new(SHEET_URI, "reports")
            .with_title("Reports")
            .with_description("grain's open reports as a contact sheet: each report's pictures, blurred until tapped, to resolve or dismiss, the choices sent to the chat.")
            .with_mime_type(APP_MIME)
    }

    /// The contact sheet's `_meta`: the origins it loads pictures from
    /// ([`picture_origins`]), and nothing it connects to.
    fn sheet_meta(&self) -> MetaObject {
        let origins = picture_origins(&self.ctx.env);
        meta(json!({"ui": {"csp": {"resourceDomains": origins}, "prefersBorder": false}}))
    }
}

#[tool_handler]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let can = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .build();
        ServerConfig::new(can)
            .with_server_info(Implementation::new("grain", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult::with_all_items(vec![Server::sheet()]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        if request.uri != SHEET_URI {
            let why = format!("no resource {}", request.uri);
            return Err(McpError::resource_not_found(why, None));
        }
        let page = ResourceContents::text(SHEET, SHEET_URI)
            .with_mime_type(APP_MIME)
            .with_meta(self.sheet_meta());
        Ok(ReadResourceResult::new(vec![page]).into())
    }
}

/// Serves MCP over stdin and stdout until the client hangs up.
pub async fn serve_stdio(ctx: Ctx) -> anyhow::Result<()> {
    use rmcp::ServiceExt;
    let running = Server::new(ctx).serve(rmcp::transport::stdio()).await?;
    running.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "what the child-safety report said";

    fn csae_report() -> Value {
        json!({"id": 3, "subject": "at://did:plc:b/social.grain.gallery/x", "subjectDid": "did:plc:b",
            "label": "csae", "reason": SECRET, "reportedBy": "did:plc:a",
            "reportedByHandle": "a.test", "status": "open", "createdAt": "2026-10-31T00:00:00Z",
            "somethingNew": SECRET,
            "pictures": [{"uri": "at://did:plc:b/social.grain.gallery/x", "thumb": format!("https://cdn.test/{SECRET}")}]})
    }

    #[test]
    fn the_sheet_loads_pictures_from_the_appview_and_its_cdn() {
        let env = |vars: &[(&str, &str)]| {
            let vars: Vec<(String, String)> = vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            Env::from_vars(|k| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
        };
        let grain = env(&[]);
        assert_eq!(
            picture_origins(&grain),
            ["https://grain.social", "https://cdn.grain.social"]
        );
        let own = env(&[
            ("GRAIN_APPVIEW", "http://127.0.0.1:2600/"),
            ("GRAIN_CDN", "https://img.test/a/b?c#d"),
        ]);
        assert_eq!(
            picture_origins(&own),
            ["http://127.0.0.1:2600", "https://img.test"]
        );
        let bare = env(&[("GRAIN_APPVIEW", "https://appview.test")]);
        assert_eq!(
            picture_origins(&bare),
            ["https://appview.test", "https://cdn.bsky.app"]
        );
        assert_eq!(origin("img.test/x"), "img.test");
    }

    #[test]
    fn a_child_safety_report_is_shown_by_its_ids_alone() {
        let shown = shown_report(&csae_report(), false);
        assert!(!shown.to_string().contains(SECRET), "{shown}");
        assert_eq!(shown["id"], 3);
        assert_eq!(shown["subjectDid"], "did:plc:b");
        assert_eq!(shown["withheld"], HUMAN);
        // By its reason type, whatever its label.
        let mut by_reason = csae_report();
        by_reason["label"] = "other".into();
        by_reason["reasonType"] = "tools.ozone.report.defs#reasonChildSafetyGroom".into();
        assert!(!shown_report(&by_reason, false).to_string().contains(SECRET));
        let spam = json!({"id": 4, "subjectDid": "did:plc:c", "label": "spam", "reason": "ads"});
        assert_eq!(shown_report(&spam, false), spam);
        // Any report on an account that is child safety, whatever it asks.
        let on_b = json!({"id": 5, "subjectDid": "did:plc:b", "label": "spam", "reason": SECRET,
            "pictures": [{"uri": "at://did:plc:b/social.grain.photo/p", "thumb": format!("https://cdn.test/{SECRET}")}]});
        let shown = shown_report(&on_b, true);
        assert_eq!(
            (shown["id"].clone(), shown["withheld"].clone()),
            (json!(5), json!(HUMAN))
        );
        assert!(!shown.to_string().contains(SECRET), "{shown}");
        let all = json!({"reports": [csae_report(), spam, on_b, {"id": 6, "reason": SECRET}], "total": 4});
        let clear = HashSet::from(["did:plc:c".to_string()]);
        let listed = shown_reports(&all, &clear);
        assert!(!listed.to_string().contains(SECRET), "{listed}");
        assert_eq!(listed["reports"][1]["reason"], "ads");
        assert_eq!(listed["total"], 4);
    }

    #[test]
    fn an_account_with_child_safety_is_shown_without_its_records() {
        let found = json!({"did": "did:plc:b", "handle": "b.test", "status": "active",
            "counts": [{"collection": "social.grain.gallery", "count": 1}],
            "privateCounts": [{"collection": "social.grain.story", "count": 1}],
            "labels": [{"val": "csae"}], "childSafety": true,
            "records": [{"value": {"title": SECRET}}],
            "privateRecords": [{"uri": "at:space/did:plc:a/social.grain.actor.private/self/did:plc:b/social.grain.story/s1",
                "value": {"text": SECRET}}],
            "reports": [csae_report()]});
        let shown = shown_account(&found);
        assert!(!shown.to_string().contains(SECRET), "{shown}");
        assert_eq!(shown["reports"][0]["id"], 3);
        assert_eq!(shown["counts"], found["counts"]);
        assert_eq!(shown["privateCounts"], found["privateCounts"]);
        assert_eq!(shown["withheld"], HUMAN);
        assert!(shown.get("records").is_none());
        assert!(shown.get("privateRecords").is_none());
        // An answer that does not say is taken to have it.
        let unsaid = json!({"did": "did:plc:b", "records": [{"value": {"title": SECRET}}]});
        assert!(!shown_account(&unsaid).to_string().contains(SECRET));
        let clean = json!({"did": "did:plc:c", "childSafety": false, "records": []});
        assert_eq!(shown_account(&clean), clean);
    }

    #[test]
    fn refusals_for_want_of_scope_say_how_to_log_in_again() {
        let body = br#"{"error":"InvalidToken","message":"Scope does not permit it"}"#;
        let refused =
            atproto_client::xrpc::XrpcError::from_answer(403, &Default::default(), body, 0);
        let said = failed(&anyhow::Error::new(refused));
        assert!(said.ends_with(LOG_IN_AGAIN), "{said}");
        assert_eq!(failed(&anyhow::anyhow!("no")), "no");
    }

    #[test]
    fn an_answer_listing_nothing_keeps_the_rest() {
        let found = json!({"cursor": "c"});
        let (actions, reports) = (
            shown_actions(&found),
            shown_reports(&found, &HashSet::new()),
        );
        assert_eq!(
            (&actions["cursor"], &actions["actions"]),
            (&found["cursor"], &Value::Null)
        );
        assert_eq!(
            (&reports["cursor"], &reports["reports"]),
            (&found["cursor"], &Value::Null)
        );
    }
}
