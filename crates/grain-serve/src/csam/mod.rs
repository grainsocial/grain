//! Checking each new image grain-serve indexes against lists of known
//! child sexual abuse material, by its PDQ hash alone, computed here
//! ([`pdq`]); the picture never leaves (docs/csam.md has why, and the
//! terms each service's use keeps to). The list it is checked against is
//! Project Arachnid's, through Arachnid Shield ([`arachnid`]). A second
//! service would be a sibling of that file, which the scan loop asks too.
//!
//! **Hashing.** A photo, a story's picture, its clip's overlay or an
//! avatar a live path puts new or changed in the index, in public (the
//! stream, `refreshRecords`) or in a private account's space, is told here
//! ([`crate::index::csam`]); backfill's are not, as what it puts is not
//! new. Its blob is fetched where grain-serve reads blobs, from its
//! account's PDS (`com.atproto.sync.getBlob`) or, for a private account's,
//! from its space as Grain, a member ([`crate::spaces::picture`]), and
//! hashed, off the stream and the request, [`Timing::at_once`] at a time.
//! A blob hashed already is not fetched again: the record is noted as
//! carrying it, and held at once if it matched. Accounts a child-safety
//! report or label concerns are hashed as any: matching a hash against a
//! list is not a model judging them, which [`Index::may_classify`] keeps
//! from them.
//!
//! **A story's clip** (`video.file`) is hashed as its frames: its first
//! and about one a second, read by ffmpeg from the copy grain-serve serves
//! it from ([`crate::clip::frames`]), each hashed as a part of it, in
//! order. They are sent at once, not gathered, as the clip is neither
//! served, nor given to Bunny, nor named in its story's view until the
//! service has answered for every one with no match ([`CHECK`],
//! [`crate::clip::CHECKS`]); the story is its cover until then. A 15 s
//! 1080x1920 clip at 8 Mbps is read in about a second. The service
//! failing, its hashes wait and go again as any do, the clip unserved. A
//! clip ffmpeg cannot read within its limits is refused, logged, and never
//! served nor read again. One that matches is held as an image is, and
//! stays unserved whatever its report's end: a person who dismisses it
//! shows its story, as its cover.
//!
//! **The sweep.** What the index holds, in public and in private accounts'
//! spaces, is read [`Timing::sweep`] records every [`Timing::tick`]
//! ([`Index::sweep_page`]), each image whose blob has no hash fetched and
//! hashed as a new one is; at the end, it starts again from the first
//! record [`Timing::again`] after, so that what backfill puts, which it
//! does not tell of, is checked within about that. A record whose blob is
//! hashed already is read and passed over. It yields to what arrives: it
//! reads no page while a new hash, or one of its own, waits to be sent,
//! nor hashes while a new image is being hashed; its hashes are sent after
//! new ones and before any checked again. How far it has come, and when
//! its last pass ended, are kept in the index, so a restart goes on from
//! there; the log counts what each page read, hashed and failed to fetch.
//!
//! **Sending.** New hashes gather for [`Timing::gather`] and go to the
//! service [`Timing::batch`] to a request; every [`Timing::tick`], those
//! due go too: one that failed, and one the service last answered for
//! [`Timing::rescan`] ago, checked again so that what is added to its list
//! later is found. A turn sends [`Timing::turns`] requests at most, the
//! longest due first, new ones before the sweep's and those before any
//! rescan, one request at a time. A hash the service leaves out of its
//! answer is sent again after [`Timing::retry`], the rest kept as answered.
//! The service failing, a refusal of Grain's credentials (401) among
//! them, blocks nothing: the hashes wait, said once in the log until it
//! answers again, sent again after [`Timing::retry`], doubled each time it
//! fails up to [`Timing::most`]. A 429, too many hashes for the minute, is
//! waited out for as long as the service says ([`arachnid::Limited`]).
//!
//! **A match**, exact or near, of CSAM or harmful-abusive material (any
//! classification but `no-known-match`), holds each record carrying the
//! image out of view at once: a child-safety (`csae`) report, filed by
//! grain-serve's DID, that holds its subject while it is open
//! ([`Index::hold`], [`crate::index::schema::unheld`]), its image purged
//! from the CDN. What the service said, how it matched and what it is, is
//! kept in that report alone, never in a log, which counts holds and
//! nothing more; the index keeps only which service the blob matched. A
//! person decides, through `grain admin`: resolving the report labels it
//! `csae`, dismissing it shows it again. MCP's tools never see it, as they
//! see no child-safety report. A blob that matched before holds a record
//! that comes to carry it as it arrives; one checked again that still
//! matches holds nothing anew, so that a person's decision stands.

pub mod arachnid;
pub mod pdq;

use crate::App;
use crate::clip::frames::{self, Refused};
use crate::index::Index;
use crate::index::csam::{Blob, Due, FIRST, SWEPT};
use bytes::Bytes;
use futures::StreamExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore, mpsc};

/// The check of a story's clip against known CSAM, by name
/// ([`crate::clip::CHECKS`]).
pub const CHECK: &str = "csam";

/// How many records wait to be hashed before more are dropped.
pub const QUEUED: usize = 10_000;

/// What fetches a blob from its account's PDS.
const GET_BLOB: &str = "com.atproto.sync.getBlob";

/// What a report says, after the name of the service it matched, of a
/// record carrying an image that matched before.
const AGAIN: &str = "an image that matched before";

/// How long things take, and how much is sent at once.
///
/// Arachnid Shield's limits, as measured on 2026-12-12 with hashes of
/// synthetic images: requests of 10, 100, 500 and 1,000 hashes each
/// answered whole in under 1.1 s, under a limit of 10,000 hashes a minute,
/// counted by the hash (`RateLimit-Policy: "burst";q=10000;w=60;qu="x-frames"`).
/// The defaults keep well inside it: 100 a request, as proven, and a turn
/// of 2,000.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long new hashes gather before they are sent, so that a
    /// gallery's photos go in one request.
    pub gather: Duration,
    /// How often hashes due are looked for: those that failed, and those
    /// to check again.
    pub tick: Duration,
    /// How long after the service last answered for a hash it is checked
    /// again.
    pub rescan: Duration,
    /// How long sending waits after the service fails, doubled each time
    /// it fails again, up to [`Timing::most`].
    pub retry: Duration,
    pub most: Duration,
    /// How many hashes a request carries.
    pub batch: usize,
    /// How many requests a turn sends at most.
    pub turns: usize,
    /// How many blobs are fetched and hashed at once.
    pub at_once: usize,
    /// How many times a blob is fetched before it is dropped, waiting
    /// [`Timing::fetch`] after the first failure, doubled after each.
    pub attempts: u32,
    pub fetch: Duration,
    /// How many records the sweep of the index's images reads a
    /// [`Timing::tick`].
    pub sweep: usize,
    /// How long after a pass of the sweep ends it starts again.
    pub again: Duration,
}

impl Default for Timing {
    /// A request of 100 hashes, 20 a turn, a turn every ten minutes: 288,000
    /// hashes a day, enough to check each of 1.7 million again every six
    /// days, as Pixeldrain checks its own, with new ones going first
    /// whatever the backlog. The sweep reads 1,000 records a turn, 144,000
    /// a day, and once through the index, starts again a day after.
    fn default() -> Timing {
        Timing {
            gather: Duration::from_secs(2),
            tick: Duration::from_secs(600),
            rescan: Duration::from_secs(6 * 24 * 3600),
            retry: Duration::from_secs(60),
            most: Duration::from_secs(3600),
            batch: 100,
            turns: 20,
            at_once: 2,
            attempts: 3,
            fetch: Duration::from_secs(5),
            sweep: 1000,
            again: Duration::from_secs(24 * 3600),
        }
    }
}

/// The scans, at work on a server's index.
pub struct Scanner {
    /// The server: its index, what blobs are fetched with, and its DID,
    /// which files the reports.
    app: Arc<App>,
    arachnid: arachnid::Config,
    timing: Timing,
    /// Woken as a hash is kept, for it to be sent.
    kept: Notify,
    /// How many records told of are being hashed, and woken as none is:
    /// the sweep hashes nothing until then.
    busy: AtomicUsize,
    idle: Notify,
}

impl Scanner {
    /// The scans of `app`'s index, checked with the Arachnid Shield
    /// `arachnid` names; none for a server with no index, or no DID to
    /// file its reports by.
    pub fn new(app: Arc<App>, arachnid: arachnid::Config, timing: Timing) -> Option<Arc<Scanner>> {
        app.index.as_ref()?;
        app.did.as_ref()?;
        Some(Arc::new(Scanner {
            app,
            arachnid,
            timing,
            kept: Notify::new(),
            busy: AtomicUsize::new(0),
            idle: Notify::new(),
        }))
    }

    /// Starts hashing what its index says, sweeping what it holds,
    /// and sending the hashes, on the runtime this is called on; whether it
    /// was not already.
    pub fn start(self: &Arc<Self>) -> bool {
        let (to, from) = mpsc::channel(QUEUED);
        if !self.index().scan_to(to) {
            return false;
        }
        tokio::spawn(self.clone().arrivals(from));
        tokio::spawn(self.clone().sweeping());
        tokio::spawn(self.clone().sending());
        true
    }

    fn index(&self) -> &Index {
        self.app.index.as_deref().expect("made with an index")
    }

    /// Hashes the image of each record told of, [`Timing::at_once`] at a
    /// time, until its sender is gone.
    async fn arrivals(self: Arc<Self>, mut from: mpsc::Receiver<String>) {
        let turns = Arc::new(Semaphore::new(self.timing.at_once));
        while let Some(uri) = from.recv().await {
            self.busy.fetch_add(1, Ordering::SeqCst);
            let (this, turns) = (self.clone(), turns.clone());
            tokio::spawn(async move {
                let _turn = turns.acquire().await.expect("never closed");
                if let Err(e) = this.arrived(&uri).await {
                    tracing::warn!(%uri, error = %format!("{e:#}"), "csam: not hashed");
                }
                if this.busy.fetch_sub(1, Ordering::SeqCst) == 1 {
                    this.idle.notify_waiters();
                }
            });
        }
    }

    /// Waits until no record told of is being hashed.
    async fn quiet(&self) {
        loop {
            let idle = self.idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            if self.busy.load(Ordering::SeqCst) == 0 {
                return;
            }
            idle.await;
        }
    }

    /// Hashes the image the record at `uri` carries now, unless its
    /// blob's hashes are kept already.
    pub async fn arrived(&self, uri: &str) -> anyhow::Result<()> {
        self.scan_record(uri, FIRST).await.map(drop)
    }

    /// Hashes the blobs the record at `uri` carries now
    /// ([`Index::scan_blobs`]), its hashes `due` then, each unless its
    /// hashes are kept already: an image fetched and hashed, a story's
    /// clip as its frames ([`Scanner::scan_clip`]). Whether it hashed one;
    /// the first that failed, after trying the rest.
    async fn scan_record(&self, uri: &str, due: &str) -> anyhow::Result<bool> {
        let (mut hashed, mut failed) = (false, None);
        for blob in self.index().scan_blobs(uri)? {
            if self.linked(uri, &blob.did, &blob.cid)? {
                continue;
            }
            let scanned = match blob.clip {
                true => self.scan_clip(uri, &blob, due).await,
                false => self.scan_image(uri, &blob, due).await.map(|()| true),
            };
            match scanned {
                Ok(done) => hashed |= done,
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        failed.map_or(Ok(hashed), Err)
    }

    /// Fetches the image `blob` the record `uri` carries, and hashes it.
    async fn scan_image(&self, uri: &str, blob: &Blob, due: &str) -> anyhow::Result<()> {
        let bytes = self.fetched(uri, blob).await?;
        self.hash(&blob.cid, bytes, due).await
    }

    /// Reads the frames of `blob`, the clip of the story at `uri`, from its
    /// copy ([`frames::of_story`]), hashes each, and sends the hashes at
    /// once, rather than after [`Timing::gather`], as the clip is not
    /// served until they are answered ([`crate::clip::CHECKS`]); one that
    /// fails to go waits, sent again as any hash is. A clip ffmpeg cannot
    /// read within its limits, or with no frame to hash, is refused: never
    /// served, nor read again. Whether it hashed it.
    async fn scan_clip(&self, uri: &str, blob: &Blob, due: &str) -> anyhow::Result<bool> {
        let index = self.index();
        let cid = blob.cid.as_str();
        if index.clip_refusal(cid, CHECK)? {
            return Ok(false);
        }
        index.clip_waits(cid, CHECK)?;
        let started = Instant::now();
        let frames = match frames::of_story(&self.app, uri).await {
            // The story names another clip now, or none grain-serve takes.
            Ok(found) if found.as_ref().is_none_or(|(c, _)| c != cid) => return Ok(false),
            Ok(found) => found.expect("found").1,
            Err(e) => match e.downcast_ref::<Refused>() {
                Some(refused) => return self.refuse(blob, refused).map(|()| false),
                None => return Err(e),
            },
        };
        let count = frames.len();
        let read = started.elapsed().as_millis() as u64;
        let hashed = tokio::task::spawn_blocking(move || {
            let hashes = frames.into_iter().map(|f| pdq::hash_frame(f.image));
            hashes.flatten().collect::<Vec<_>>()
        });
        let hashes = hashed.await?;
        if hashes.is_empty() {
            return self
                .refuse(blob, &Refused("no frame to hash".into()))
                .map(|()| false);
        }
        self.keep(cid, &hashes, due)?;
        let sent = self.send(index.unanswered(cid)?).await;
        let ms = started.elapsed().as_millis() as u64;
        match sent {
            Ok(()) => tracing::info!(frames = count, read, ms, "csam: a story's clip checked"),
            Err(e) => {
                let error = format!("{e:#}");
                tracing::warn!(frames = count, read, %error, "csam: a story's clip waits, to be sent again");
            }
        }
        Ok(true)
    }

    /// Refuses the clip `blob`, as `why` says.
    fn refuse(&self, blob: &Blob, why: &Refused) -> anyhow::Result<()> {
        let now = grain::keys::now_iso();
        self.index().clip_refused(&blob.cid, CHECK, &now)?;
        let Blob { did, cid, .. } = blob;
        tracing::warn!(%did, %cid, %why, "csam: a story's clip refused, never to be served");
        Ok(())
    }

    /// Sweeps a page of the index's images ([`Index::sweep_page`]) every
    /// [`Timing::tick`].
    async fn sweeping(self: Arc<Self>) {
        loop {
            tokio::time::sleep(self.timing.tick).await;
            if let Err(e) = self.sweep().await {
                tracing::warn!(error = %format!("{e:#}"), "csam: the sweep waits a turn");
            }
        }
    }

    /// Hashes the images of the sweep's next page, [`Timing::sweep`]
    /// records, unless a hash new or of its own waits to be sent; whether
    /// its pass has more to read. Each record waits for new ones being
    /// hashed, its image's hashes sent after theirs ([`SWEPT`]). A pass
    /// done, the next starts [`Timing::again`] after it ended.
    pub async fn sweep(&self) -> anyhow::Result<bool> {
        let index = self.index();
        if index.sweep_waits()? {
            return Ok(true);
        }
        let micros = grain::keys::now_micros().saturating_sub(self.timing.again.as_micros() as u64);
        let Some(mut page) = index.sweep_page(self.timing.sweep, &grain::keys::iso(micros))? else {
            return Ok(false);
        };
        let uris = std::mem::take(&mut page.uris);
        let scans = futures::stream::iter(uris).map(|uri| async move {
            self.quiet().await;
            self.scan_record(&uri, SWEPT).await
        });
        let done: Vec<_> = scans.buffer_unordered(self.timing.at_once).collect().await;
        let hashed = done.iter().filter(|d| matches!(d, Ok(true))).count();
        let failed = done.iter().filter(|d| d.is_err()).count();
        index.swept(&page, &grain::keys::now_iso())?;
        let read = page.read;
        tracing::info!(
            read,
            hashed,
            failed,
            anew = page.anew,
            "csam: swept the index's images"
        );
        if !page.more {
            tracing::info!("csam: the sweep is through the index, to start again later");
        }
        self.kept.notify_one();
        Ok(page.more)
    }

    /// Has `bytes`, the image blob `cid` that the record `uri` of `did`
    /// carries, hashed and checked, unless its hashes are kept already:
    /// for what carries an image fetched elsewhere.
    pub async fn scan_bytes(
        &self,
        uri: &str,
        did: &str,
        cid: &str,
        bytes: Bytes,
    ) -> anyhow::Result<()> {
        if self.linked(uri, did, cid)? {
            return Ok(());
        }
        self.hash(cid, bytes, FIRST).await
    }

    /// Notes that the record `uri` of `did` carries the blob `cid`, held
    /// at once if the blob matched; whether its hashes are kept already.
    fn linked(&self, uri: &str, did: &str, cid: &str) -> anyhow::Result<bool> {
        let Some(matched_by) = self.index().link_scan(cid, uri, did)? else {
            return Ok(false);
        };
        let again = matched_by.map(|by| format!("{by}: {AGAIN}"));
        if let Some(again) = again
            && self.hold(uri, did, &again)?
        {
            tracing::warn!(held = 1, "csam: a known image matched; held for review");
        }
        Ok(true)
    }

    /// Hashes `bytes`, the blob `cid`, off the runtime's threads, and
    /// keeps the hash, `due` then: none for an image too small to hash.
    async fn hash(&self, cid: &str, bytes: Bytes, due: &str) -> anyhow::Result<()> {
        let hash = tokio::task::spawn_blocking(move || pdq::hash(&bytes)).await??;
        self.keep(cid, hash.as_slice(), due)
    }

    /// Keeps `hashes`, the blob `cid`'s, to be sent at `due`: a new one's
    /// ([`FIRST`]) as soon as it has gathered, the sweep's once its page
    /// is done.
    fn keep(&self, cid: &str, hashes: &[pdq::Hash], due: &str) -> anyhow::Result<()> {
        if hashes.is_empty() {
            return Ok(());
        }
        let hashes: Vec<String> = hashes.iter().map(pdq::encode).collect();
        self.index()
            .hashed(cid, &hashes, &grain::keys::now_iso(), due)?;
        if due == FIRST {
            self.kept.notify_one();
        }
        Ok(())
    }

    /// The blob the record `uri` carries, fetched, trying again while it
    /// fails, until [`Timing::attempts`].
    async fn fetched(&self, uri: &str, blob: &Blob) -> anyhow::Result<Bytes> {
        let mut tried = 1;
        loop {
            match self.fetch(uri, blob).await {
                Ok(bytes) => return Ok(bytes),
                Err(e) if tried >= self.timing.attempts => return Err(e),
                Err(_) => {
                    tokio::time::sleep(self.timing.fetch * 2u32.pow(tried - 1)).await;
                    tried += 1;
                }
            }
        }
    }

    /// The blob the record `uri` carries: from its space, as Grain, for a
    /// record in a private account's space; else from its account's PDS.
    async fn fetch(&self, uri: &str, blob: &Blob) -> anyhow::Result<Bytes> {
        if let Some(at) = crate::private::moderation::named(uri) {
            let space = &at.space.authority;
            let read =
                crate::spaces::picture::blob(&self.app, space, "private", &blob.did, &blob.cid);
            let (_, bytes) = read.await.expect("a private account's space is read")?;
            return Ok(bytes);
        }
        let ctx = &self.app.ctx;
        let pds = grain::identity::resolve_pds(ctx, &blob.did).await?;
        let xrpc = grain::telemetry::xrpc(ctx.guarded.clone(), &pds);
        let at = [("did", blob.did.as_str()), ("cid", blob.cid.as_str())];
        let reply = xrpc.query_raw(GET_BLOB, &at, None).await?;
        Ok(reply.body)
    }

    /// Sends what is due as each hash is kept, after [`Timing::gather`],
    /// and every [`Timing::tick`]; after a failure, again once it has
    /// waited, longer each time the service fails, or after a 429, as long
    /// as it said ([`arachnid::Limited`]).
    async fn sending(self: Arc<Self>) {
        let mut wait = self.timing.retry;
        let mut failing = false;
        let mut again = None;
        loop {
            match again.take() {
                Some(after) => tokio::time::sleep(after).await,
                None => tokio::select! {
                    () = self.kept.notified() => tokio::time::sleep(self.timing.gather).await,
                    () = tokio::time::sleep(self.timing.tick) => {}
                },
            }
            match self.send_due().await {
                Ok(()) if failing => {
                    tracing::info!("csam: the service answers again");
                    (failing, wait) = (false, self.timing.retry);
                }
                Ok(()) => {}
                Err(e) => {
                    if !failing {
                        let error = format!("{e:#}");
                        tracing::warn!(%error, "csam: hashes wait, to be sent again");
                    }
                    failing = true;
                    again = Some(match e.downcast_ref::<arachnid::Limited>() {
                        Some(arachnid::Limited(limit)) => *limit,
                        None => {
                            let waited = wait;
                            wait = (wait * 2).min(self.timing.most);
                            waited
                        }
                    });
                }
            }
        }
    }

    /// Sends the hashes due now, [`Timing::batch`] to a request,
    /// [`Timing::turns`] requests at most, keeping what the service says
    /// of each, and holding what carries one that matched for the first
    /// time. A blob no record carries now is forgotten, not sent. A hash
    /// the service leaves out of its answer is put off for
    /// [`Timing::retry`], nothing else kept of it, so that it heads no
    /// request after.
    pub async fn send_due(&self) -> anyhow::Result<()> {
        let index = self.index();
        for _ in 0..self.timing.turns {
            let due = index.due_scans(&grain::keys::now_iso(), self.timing.batch)?;
            if due.is_empty() {
                break;
            }
            self.send(due).await?;
        }
        Ok(())
    }

    /// Sends `due` in one request, keeping what the service says of each
    /// as [`Scanner::send_due`] says, and passing or holding each clip
    /// whose hashes are all answered then ([`Index::clip_answered`]).
    async fn send(&self, due: Vec<Due>) -> anyhow::Result<()> {
        let index = self.index();
        let now = grain::keys::now_iso();
        let mut sent = Vec::new();
        for d in due {
            if !index.scan_subjects(&d.cid)?.is_empty() {
                sent.push(d);
            }
        }
        if sent.is_empty() {
            return Ok(());
        }
        let hashes: Vec<&str> = sent.iter().map(|d| d.pdq.as_str()).collect();
        let answers = arachnid::scan(&self.app.ctx.http, &self.arachnid, &hashes).await?;
        let later =
            |by: Duration| grain::keys::iso(grain::keys::now_micros() + by.as_micros() as u64);
        let (next, retry) = (later(self.timing.rescan), later(self.timing.retry));
        let (mut held, mut unanswered) = (0, 0);
        for d in &sent {
            let Some(found) = answers.get(&d.pdq) else {
                index.postpone(d, &retry)?;
                unanswered += 1;
                continue;
            };
            let matched_by = found.matched().then_some(arachnid::NAME);
            if !index.scanned(d, matched_by, &now, &next)? {
                continue;
            }
            let said = found.said();
            for (uri, did) in index.scan_subjects(&d.cid)? {
                held += usize::from(self.hold(&uri, &did, &said)?);
            }
        }
        let mut cids: Vec<&str> = sent.iter().map(|d| d.cid.as_str()).collect();
        cids.sort_unstable();
        cids.dedup();
        for cid in cids {
            index.clip_answered(cid, &now)?;
        }
        if unanswered > 0 {
            tracing::warn!(
                unanswered,
                "csam: the service left hashes out of its answer"
            );
        }
        if held > 0 {
            tracing::warn!(held, "csam: known images matched; held for review");
        }
        Ok(())
    }

    /// Holds the record `uri` of `did` out of view, with a report saying
    /// what the service `said`, naming it; whether that filed one.
    fn hold(&self, uri: &str, did: &str, said: &str) -> anyhow::Result<bool> {
        let by = self.app.did.as_deref().expect("made with a DID");
        let reason = format!(
            "{said}. Held out of view until this report is closed: resolving it labels it csae, dismissing it shows it again."
        );
        let now = grain::keys::now_iso();
        Ok(self.index().hold(uri, did, &reason, by, &now)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grain::env::{Ctx, Env};

    #[tokio::test]
    async fn arrivals_end_when_their_sender_is_gone() {
        let mut app = App::bare(Ctx::new(Env::from_vars(|_| None)));
        app.index = Some(Arc::new(Index::memory().unwrap()));
        app.did = Some("did:web:grain.test".into());
        let arachnid = arachnid::Config {
            url: "http://127.0.0.1:9".into(),
            username: "u".into(),
            password: "p".into(),
        };
        let scanner = Scanner::new(Arc::new(app), arachnid, Timing::default()).unwrap();
        let (to, from) = mpsc::channel(1);
        let gallery = "at://did:plc:alice/social.grain.gallery/g".to_string();
        to.send(gallery).await.unwrap();
        drop(to);
        scanner.arrivals(from).await;
    }
}
