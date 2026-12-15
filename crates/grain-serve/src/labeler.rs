//! What the labelers an operator names take down, as grain honours it:
//! `--labelers`, none unless named ([`Labeler`]).
//!
//! A record or a blob taken down at its host (`com.atproto.admin.
//! updateSubjectStatus`) changes nothing in the repo: the host refuses it
//! to `getRecord`, `listRecords` and `getBlob`, and says so on no stream,
//! so grain never learns of it, and its CDN keeps serving the image it
//! already fetched. A moderation service that labels what it takes down
//! (Ozone puts `!takedown` on each record and account it takes down,
//! `!suspend` on an account suspended a while, and negates them as it
//! reverses) says it where grain can hear it. `docs/takedowns.md` says
//! more, and what grain does not learn.
//!
//! So grain follows each labeler's stream (`com.atproto.label.
//! subscribeLabels`), at the endpoint and with the key its DID document
//! names (`#atproto_labeler`, `#atproto_label`): from its live tip the
//! first time, and where it was read to after (its own cursor, kept in
//! the index under `labels:<did>`). Each label grain takes of it
//! ([`Index::takes`]: a value it is followed for, on a grain record or an
//! account the index tracks) is checked against its key, its document
//! read again once where one does not check out, as after a key is
//! rotated, and kept by its source ([`Index::hear_label`]): what it comes
//! to hide is left out of every read, as an admin's takedown is, and
//! forgotten by the CDN; what its negation shows again is drawn afresh.
//! One labeler's negation undoes only its own label, and none undoes an
//! admin's decision ([`crate::index::schema::honoured`]). An admin sees
//! what each says in `getReviewSubject`, by its source.
//!
//! Labels are checked and kept off the stream's own task, in the order
//! heard, so that reading a document again holds up no ping.

use crate::index::Index;
use crate::index::labeler::{DEFAULT_VALUES, Heard};
use atproto::label::Label;
use atproto::stream::LabelEvent;
use atproto_client::stream::labels::Labels;
use atproto_client::stream::socket::{self, Error, Follower};
use atproto_client::stream::{Ended, Follow, Timing};
use grain::env::Ctx;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// A labeler grain follows, and the values it takes of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Labeler {
    pub did: String,
    pub values: Vec<String>,
}

impl Labeler {
    /// A labeler as `--labelers` names one: its DID, and, after `=`, the
    /// values it is followed for, joined by `+`; [`DEFAULT_VALUES`] where
    /// it names none.
    pub fn parse(named: &str) -> Result<Labeler, String> {
        let (did, values) = match named.split_once('=') {
            Some((did, values)) => (did, values.split('+').filter(|v| !v.is_empty()).collect()),
            None => (named, DEFAULT_VALUES.to_vec()),
        };
        if !atproto::syntax::is_did(did) {
            return Err(format!("--labelers takes DIDs, not {did}"));
        }
        if values.is_empty() {
            return Err(format!("--labelers names no values for {did}"));
        }
        let values = values.into_iter().map(String::from).collect();
        Ok(Labeler {
            did: did.into(),
            values,
        })
    }
}

/// The feed of the labeler `did`, as `/_status` tells of it.
pub fn name(did: &str) -> String {
    format!("labeler:{did}")
}

/// How often where the stream was read to is saved, at most.
pub const SAVE: Duration = Duration::from_secs(5);

/// The service a labeler's DID document names its endpoint by.
const SERVICE: &str = "#atproto_labeler";

/// The cursor's key in the index for the labeler `did`.
pub fn source(did: &str) -> String {
    format!("labels:{did}")
}

/// The labeler `did`'s document, as it is now, and the endpoint it names.
async fn document(ctx: &Ctx, did: &str) -> anyhow::Result<(Arc<Value>, String)> {
    let doc = ctx.resolver.document_now(did).await?;
    let endpoint = atproto::did::service(&doc, SERVICE)
        .ok_or_else(|| anyhow::anyhow!("{did}'s document names no {SERVICE}"))?;
    Ok((doc, endpoint))
}

/// Follows `labeler` into `index` until the task is dropped, saving where
/// it was read to at most every `save`. Its document is read until it
/// names an endpoint, `timing`'s longest wait between tries. A labeler
/// followed for the first time is read from its live tip: what it said
/// before is not heard.
pub async fn follow(index: Arc<Index>, ctx: Ctx, labeler: Labeler, timing: Timing, save: Duration) {
    let Labeler { did, values } = labeler;
    let name = name(&did);
    index.feeds.follows(&name, &did);
    let (doc, endpoint) = loop {
        match document(&ctx, &did).await {
            Ok(found) => break found,
            Err(e) => {
                tracing::warn!(%did, error = %format!("{e:#}"), "labeler: reading its document");
                tokio::time::sleep(timing.retry_max).await;
            }
        }
    };
    index.feeds.follows(&name, &endpoint);
    let source = source(&did);
    let cursor = index.cursor(&source).ok().flatten();
    tracing::info!(?cursor, %did, %endpoint, ?values, "labeler: following");
    let (to, told) = mpsc::unbounded_channel();
    let keeper = Keeper {
        index: index.clone(),
        ctx: ctx.clone(),
        did,
        values,
        doc,
        source,
        cursor,
        saved: None,
        save,
    };
    tokio::spawn(keeper.keep(told));
    let stream = Follow::new(Labels::new(&endpoint), timing, cursor);
    let feed = Feed { index, name, to };
    socket::follow(stream, Some(ctx.env.guard()), feed).await
}

/// What the stream's task hands the keeper, in the order heard.
enum Told {
    Event(LabelEvent, Option<i64>),
    Ended,
    Lost(i64),
}

struct Feed {
    index: Arc<Index>,
    /// Its feed's name ([`name`]).
    name: String,
    to: mpsc::UnboundedSender<Told>,
}

impl Follower<LabelEvent> for Feed {
    fn connected(&mut self, result: Result<(), &Error>) {
        let up = result.is_ok();
        let error = result.err().map(ToString::to_string);
        tracing::info!(up, ?error, "labeler: connecting");
        self.index.feeds.connected(&self.name, up);
    }

    fn event(&mut self, event: LabelEvent, cursor: Option<i64>) {
        let seq = match &event {
            LabelEvent::Labels(labels) => Some(labels.seq),
            _ => None,
        };
        self.index.feeds.heard(&self.name, seq);
        let _ = self.to.send(Told::Event(event, cursor));
    }

    fn ended(&mut self, _: &Ended) {
        let _ = self.to.send(Told::Ended);
    }

    fn cursor_lost(&mut self, cursor: i64) {
        let _ = self.to.send(Told::Lost(cursor));
    }
}

/// What checks and keeps the labels heard.
struct Keeper {
    index: Arc<Index>,
    ctx: Ctx,
    did: String,
    /// The values it is followed for.
    values: Vec<String>,
    /// The labeler's document, whose `#atproto_label` key signs its labels.
    doc: Arc<Value>,
    source: String,
    /// Where the stream was read to, as the last event heard says.
    cursor: Option<i64>,
    saved: Option<Instant>,
    save: Duration,
}

/// `done`, its error logged: the stream goes on.
fn logged<T>(done: rusqlite::Result<T>) -> Option<T> {
    done.inspect_err(|e| tracing::error!(error = %e, "labeler: the index failed"))
        .ok()
}

impl Keeper {
    /// Takes what the stream's task tells, until the task is dropped,
    /// saving where it was read to as it goes, and once more at the end.
    async fn keep(mut self, mut told: mpsc::UnboundedReceiver<Told>) {
        while let Some(t) = told.recv().await {
            match t {
                Told::Event(event, cursor) => {
                    self.event(event).await;
                    self.cursor = cursor.or(self.cursor);
                    if self.saved.is_none_or(|at| at.elapsed() >= self.save) {
                        self.save();
                    }
                }
                Told::Ended => self.save(),
                Told::Lost(cursor) => {
                    self.cursor = None;
                    logged(self.index.forget_cursor(&self.source));
                    tracing::warn!(cursor, source = %self.source,
                        "labeler: the cursor is past what it keeps; following from the live tip, \
                         and what came between is not heard");
                }
            }
        }
        self.save();
    }

    fn save(&mut self) {
        if let Some(cursor) = self.cursor {
            logged(self.index.set_cursor(&self.source, cursor));
            self.saved = Some(Instant::now());
        }
    }

    async fn event(&mut self, event: LabelEvent) {
        match event {
            LabelEvent::Labels(labels) => {
                let (index, values) = (self.index.clone(), self.values.clone());
                for label in labels.labels.iter().filter(|l| index.takes(l, &values)) {
                    self.take(label).await;
                }
            }
            LabelEvent::Info(info) => {
                tracing::warn!(name = %info.name, message = ?info.message, "labeler says");
            }
            LabelEvent::Other { .. } => {}
        }
    }

    /// Keeps `label` once it checks out against the labeler's key, its
    /// document read again once if it does not.
    async fn take(&mut self, label: &Label) {
        if let Err(first) = self.checked(label).await {
            tracing::warn!(uri = %label.uri, val = %label.val, error = %first,
                "labeler: a label that does not check out, left");
            return;
        }
        let heard = self.index.hear_label(label, &self.values);
        if let Some(Heard::Kept { hidden }) = logged(heard) {
            tracing::info!(uri = %label.uri, val = %label.val, neg = ?label.neg, hidden,
                "labeler: kept");
        }
    }

    /// Whether `label` is the labeler's, signed by the key its document
    /// names, read again once where the one held does not check it.
    async fn checked(&mut self, label: &Label) -> Result<(), String> {
        if label.src != self.did {
            return Err(format!("its src is {}, not {}", label.src, self.did));
        }
        if label.verify_document(&self.doc).is_ok() {
            return Ok(());
        }
        let doc = document(&self.ctx, &self.did).await;
        let doc = doc.map_err(|e| format!("reading its document again: {e:#}"))?;
        self.doc = doc.0;
        label.verify_document(&self.doc).map_err(|e| e.to_string())
    }
}
