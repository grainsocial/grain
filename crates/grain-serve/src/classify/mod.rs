//! The classifiers: what is new on grain, scored as it arrives, off the
//! path of the request or the stream that brought it, for moderation, and
//! for the photography feeds (`genre`).
//!
//! A record a live path puts new in the index ([`Index::arrived`]) is
//! scored by the classifiers of its collection ([`classifiers::ALL`]), and
//! its author, once they have written nothing for a minute, by the
//! classifiers of accounts: an import writes hundreds of photos in a row,
//! and an account's state counts them, so the account is asked about once
//! it settles rather than once a photo. The galleries it wrote or added
//! photos to are scored then too, by the classifiers of galleries, which
//! judge a gallery by its photos, written after it. A story in a private
//! account's space, new as its space is read, is scored as a public one
//! is. Backfill does not say what it puts; what existed before is scored
//! by no one here, but for the galleries `--classify-galleries` names
//! ([`Classify::sweep`]).
//!
//! Scoring a subject builds the state its classifier shows the model,
//! skips it where there is none, or where the same classifier scored the
//! same state before (its fingerprint, [`Index::fingerprint`]), and
//! otherwise asks Clef ([`clef`]), as the model the classifier names if
//! it names one, and keeps the scores ([`Index::classified`]). A
//! classifier may ask in several requests of the same state and images,
//! as `nsfw` and `story-nsfw` ask `explicit` apart from the questions
//! they were tuned on, alone, so that those scores mean what they were
//! tuned to: the requests go at once, and their scores are kept, and
//! acted on, only once every one has answered. One failing fails the
//! subject, tried again as any failure is, never judged on the rest,
//! which would read the questions unanswered as no. A score at
//! or past its threshold files a report ([`Index::file_report_once`]), by
//! grain's labeler with the classifier named in its reason, into the
//! queue a person's report lands in, for a person to decide. With no
//! labeler, none is filed. A gallery scored at or past a genre's cutoff
//! is in that genre's feed ([`Index::scored_genres`]), and out of it once
//! scored under.
//!
//! Nudity and sex are the exception that acts on a score: a photo
//! (`nsfw`) or a story (`story-nsfw`) past its threshold is labeled as
//! well, by grain's labeler, with the classifier named in the label's
//! reason ([`Index::auto_label`]): `porn` for sexually explicit content
//! (sex, arousal, or genitals as the subject, not nudity alone), else
//! `sexual`, else `nudity`, which Grain's content filters hide from
//! everyone who has not turned adult content on (`porn`, `sexual`) or
//! cover (`nudity`). A story stands a day, so a person who decides by the
//! queue the next morning decides after everyone saw it; and grain's one
//! operator cannot watch it as it fills. A label once given, or negated,
//! is never given again, so that a moderator who took one off is not
//! overruled; negating it shows the photo or story again. Its owner is
//! told, as of a moderator's label. A story in a private account's space
//! is labeled by Grain alone (`private_content_label`), never by its
//! labeler, whose labels anyone may query: only those who see the story
//! see the label, and their content filters hide or cover it as a
//! public one's.
//!
//! A label sure enough ([`crate::automatic::Rules::sure`]: `explicit` at
//! 0.9, `sexual` at 0.8, past which moderators confirmed every one) files
//! no report: it stands, with nothing waiting on a person, and its owner
//! may appeal it as a moderator's. Not in a private account's space,
//! whose stories' labels their owners may not appeal, nor where a
//! moderator negated it before and it is not given again: those wait on
//! a person still.
//!
//! A new story is held from everyone but its author while it is scored
//! ([`Index::hold_stories`]): out of the stories, the tray and the
//! archive others are answered, scored ahead of everything else, for
//! [`Timing::hold`] at most. Its author sees it at once. Where Clef fails
//! or is slow past that, the story shows unscored, availability over
//! blocking (a known-CSAM match, [`crate::csam`], holds it, in its own
//! way), and is scored once Clef answers again ([`Classify::pending`]).
//!
//! Nothing of an account taken down, or gone from its host, is scored,
//! and nothing of one that a report or a label ever said was about the
//! safety of children ([`Index::may_classify`]): that is for a person to
//! judge, and is never handed to a model, nor labeled by one. Matching
//! hashes against known CSAM ([`crate::csam`]) is no model, and checks
//! such an account's images as any.
//!
//! Bridged accounts are labeled too: a gallery, story or comment Bridgy
//! Fed writes for one is labeled `spam`, which hides it, as it arrives,
//! by grain's own labeler, unless a label of `spam` was ever given it. An
//! account is bridged by its handle or profile ([`classifiers::bridged`]),
//! or else by the PDS its DID document names, Bridgy Fed's: an account
//! new to the index has no handle there yet, and its profile may come
//! after its first post. That asks no model, and runs with or without
//! Clef.
//!
//! Images go to Clef inline, at most four a request, each the CDN's
//! thumbnail of its blob, at the preset kept JPEG for grain-serve
//! ([`crate::cdn::THUMBNAIL_OG`]), or for a private account's story, its
//! blob as Grain reads it from the space, made at most 512 pixels on its
//! longer side and JPEG: Clef counts its context on the encoded bytes, and
//! a larger photo can overflow it. A story is shown as its picture (a
//! photo, or a clip's cover, its text and stickers drawn in) and, for a
//! clip, [`CLIP_FRAMES`] frames spread across it
//! ([`crate::clip::frames`]).
//!
//! A subject dropped as a picture of it could not be drawn asks after
//! the account whose picture it was, where its identity says it lives now
//! ([`crate::accounts::recheck`]): an image's host refuses it once the
//! account is gone, deactivated or taken down, which the stream may never
//! have said. Gone, the account is forgotten, and deactivated, suspended
//! or taken down, hidden, so nothing of it is scored, nor shown, until it
//! is back; active, its repo is read whole again ([`Index::resync`]), as
//! the record may have gone since without the stream saying so. The next
//! start's sweep passes over what was hidden or forgotten so.

pub mod classifiers;
pub mod clef;

use crate::App;
use crate::accounts::Rechecked;
use crate::cdn::THUMBNAIL_OG;
use crate::index::moderation::NewReport;
use crate::index::stories::{STORY, space_story};
use crate::index::{Index, record_uri, records};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use classifiers::{ALL, BRIDGED_HIDDEN, Classifier, Kind, Subject};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Semaphore, mpsc};

/// How many arrivals wait to be scored before more are dropped.
pub const QUEUED: usize = 10_000;
/// How many subjects are scored at once, and apart from them, how many
/// stories.
const AT_ONCE: usize = 4;
/// The longest side of an image shown to Clef.
pub const IMAGE_EDGE: u32 = 512;
/// How many images a request may carry.
const MOST_IMAGES: usize = 4;
/// How many frames of a story's clip the model is shown, beside its
/// cover: the most a request has room for.
pub const CLIP_FRAMES: usize = 3;
/// How many held stories a pass of [`Timing::pending`] tries again.
const PENDING_AT_ONCE: usize = 100;

/// The accounts waiting to settle: each by its DID, how many writes it
/// has made while waiting, and the galleries those wrote or added to.
type Settling = Arc<Mutex<HashMap<String, (u64, HashSet<String>)>>>;

/// The gallery the item at `uri` is in, as the index holds it.
fn item_gallery(db: &rusqlite::Connection, uri: &str) -> Option<String> {
    let sql = "SELECT gallery FROM gallery_item WHERE uri = ?1";
    db.query_row(sql, [uri], |r| r.get(0)).ok()
}

/// How long things take.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long an account waits after its last write to be scored.
    pub settle: Duration,
    /// How long a subject that failed waits to be tried again, doubled
    /// each time it fails.
    pub retry: Duration,
    /// How many times a subject is tried before it is dropped.
    pub attempts: u32,
    pub clef: clef::Tries,
    /// How long a new story is held from everyone but its author while it
    /// is scored, at most ([`Index::hold_stories`]).
    pub hold: Duration,
    /// How often the stories whose hold lapsed unscored are tried again.
    pub pending: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            settle: Duration::from_secs(60),
            retry: Duration::from_secs(5),
            attempts: 5,
            clef: clef::Tries::default(),
            hold: Duration::from_secs(10),
            pending: Duration::from_secs(60),
        }
    }
}

/// The classifiers, at work on an app's index.
pub struct Classify {
    /// What is scored and read with: its index, Clef's, the CDN's and DID
    /// documents' HTTP, private accounts' spaces and stories' clips. Its
    /// DID is grain's labeler, which reports are filed and labels given
    /// by; none gives none.
    pub app: Arc<App>,
    /// Clef, if it is set up; without it, only bridged accounts are seen to.
    pub clef: Option<clef::Config>,
    pub timing: Timing,
    /// How many galleries from before it started, the newest first, the
    /// gallery classifiers score as it starts, one at a time: what was
    /// there already arrives no more. 0 scores none.
    pub sweep: usize,
}

/// What scoring a subject did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scored {
    /// Nothing: out of scope, nothing to judge, or judged as it is.
    Skipped,
    /// Asked, kept, whether a report was filed, and whether a label was
    /// given.
    Asked { filed: bool, labeled: bool },
}

impl Classify {
    /// Starts scoring what arrives in the index, on the runtime this is
    /// called on; whether it was not already. With Clef and a labeler, new
    /// stories are held while they are scored ([`Index::hold_stories`]),
    /// and those whose hold lapsed unscored tried again.
    pub fn start(self) -> bool {
        let (to, from) = mpsc::channel(QUEUED);
        if !self.index().classify_to(to) {
            return false;
        }
        let this = Arc::new(self);
        if this.sweep > 0 && this.clef.is_some() {
            let sweeping = this.clone();
            tokio::spawn(async move {
                if let Err(e) = sweeping.swept().await {
                    tracing::warn!(error = %e, "classify: sweep");
                }
            });
        }
        let stories = Arc::new(Semaphore::new(AT_ONCE));
        if this.clef.is_some() && this.labeler().is_some() {
            this.index().hold_stories(this.timing.hold);
            tokio::spawn(this.clone().pending(stories.clone()));
        }
        tokio::spawn(this.run(from, stories));
        true
    }

    fn index(&self) -> &Arc<Index> {
        self.app.index.as_ref().expect("classifies an index")
    }

    /// grain's labeler, by its DID, if the app has one.
    fn labeler(&self) -> Option<&str> {
        self.app.did.as_deref()
    }

    /// Scores the newest [`Classify::sweep`] galleries each gallery
    /// classifier has not, one at a time.
    async fn swept(self: Arc<Self>) -> rusqlite::Result<()> {
        for c in ALL.iter().filter(|c| c.kind == Kind::Gallery) {
            let found = self.index().unscored_galleries(c.name, self.sweep)?;
            let mut scored = 0;
            for (uri, did) in &found {
                let done = tried(self.timing, || async {
                    self.score(c, uri, did).await.map(drop)
                });
                match done.await {
                    Ok(()) => scored += 1,
                    Err(e) => {
                        tracing::warn!(%uri, error = %e, "classify: dropped");
                        self.unreadable(&e).await;
                    }
                }
            }
            let of = found.len();
            tracing::info!(classifier = c.name, scored, of, "classify: swept");
        }
        Ok(())
    }

    /// Scores what arrives: each record by its collection's classifiers,
    /// a story ahead of the rest, `stories` at a time, and a public
    /// record's author once they settle.
    async fn run(self: Arc<Self>, mut from: mpsc::Receiver<String>, stories: Arc<Semaphore>) {
        let settling: Settling = Arc::default();
        let turns = Arc::new(Semaphore::new(AT_ONCE));
        while let Some(uri) = from.recv().await {
            if let Some((_, account, _)) = space_story(&uri) {
                if self.clef.is_some() {
                    for c in ALL.iter().filter(|c| c.covers(STORY)) {
                        self.clone()
                            .story(c, uri.clone(), account.clone(), stories.clone());
                    }
                }
                continue;
            }
            let Some((did, collection, _)) = record_uri(&uri) else {
                continue;
            };
            if BRIDGED_HIDDEN.contains(&collection) {
                self.clone().bridged(uri.clone(), did.to_string());
            }
            if self.clef.is_none() {
                continue;
            }
            for c in ALL.iter().filter(|c| c.covers(collection)) {
                match collection == STORY {
                    true => self
                        .clone()
                        .story(c, uri.clone(), did.to_string(), stories.clone()),
                    false => self
                        .clone()
                        .queue(c, uri.clone(), did.to_string(), turns.clone()),
                }
            }
            let gallery = match collection {
                "social.grain.gallery" => Some(uri.clone()),
                "social.grain.gallery.item" => self.index().read(|db| item_gallery(db, &uri)),
                _ => None,
            };
            self.clone()
                .settle(did.to_string(), gallery, settling.clone(), turns.clone());
        }
    }

    /// Scores the story `uri`, of the account `did`, with `c`, once, apart
    /// from the rest, as it is held from others until it is
    /// ([`Index::hold_stories`]): one that fails shows once its hold
    /// lapses, and is tried again by [`Classify::pending`].
    fn story(
        self: Arc<Self>,
        c: &'static Classifier,
        uri: String,
        did: String,
        turns: Arc<Semaphore>,
    ) {
        tokio::spawn(async move {
            let _turn = turns.acquire().await.expect("never closed");
            if let Err(e) = self.score(c, &uri, &did).await {
                tracing::warn!(classifier = c.name, %uri, error = %format!("{e:#}"), "classify: a story waits to be scored");
            }
        });
    }

    /// Every [`Timing::pending`], scores the stories whose hold lapsed
    /// before they were scored ([`Index::unscored_stories`]), as Clef
    /// failed or was slow, `turns` at a time: once Clef answers again,
    /// within about that.
    async fn pending(self: Arc<Self>, turns: Arc<Semaphore>) {
        loop {
            tokio::time::sleep(self.timing.pending).await;
            let found = match self.index().unscored_stories(PENDING_AT_ONCE) {
                Ok(found) => found,
                Err(e) => {
                    tracing::warn!(error = %e, "classify: reading the stories held");
                    continue;
                }
            };
            let mut scored = 0;
            for (uri, did) in &found {
                for c in ALL.iter().filter(|c| c.covers(STORY)) {
                    let _turn = turns.acquire().await.expect("never closed");
                    match self.score(c, uri, did).await {
                        Ok(_) => scored += 1,
                        Err(e) => {
                            let error = format!("{e:#}");
                            tracing::warn!(classifier = c.name, %uri, %error, "classify: a story waits to be scored");
                        }
                    }
                }
            }
            if !found.is_empty() {
                let of = found.len();
                tracing::info!(scored, of, "classify: scored stories held");
            }
        }
    }

    /// Scores `did` with the account classifiers, and the galleries it
    /// wrote or added to since it last settled, `gallery` among them, with
    /// the gallery classifiers, once it has written nothing for
    /// [`Timing::settle`].
    fn settle(
        self: Arc<Self>,
        did: String,
        gallery: Option<String>,
        settling: Settling,
        turns: Arc<Semaphore>,
    ) {
        let mine = {
            let mut settling = settling.lock().unwrap();
            let (n, galleries) = settling.entry(did.clone()).or_default();
            *n += 1;
            galleries.extend(gallery);
            *n
        };
        tokio::spawn(async move {
            tokio::time::sleep(self.timing.settle).await;
            let galleries = {
                let mut settling = settling.lock().unwrap();
                if settling.get(&did).map(|(n, _)| *n) != Some(mine) {
                    return;
                }
                settling.remove(&did).map(|(_, g)| g).unwrap_or_default()
            };
            for c in ALL.iter().filter(|c| c.kind == Kind::Account) {
                self.clone()
                    .queue(c, did.clone(), did.clone(), turns.clone());
            }
            for c in ALL.iter().filter(|c| c.kind == Kind::Gallery) {
                for gallery in &galleries {
                    self.clone()
                        .queue(c, gallery.clone(), did.clone(), turns.clone());
                }
            }
        });
    }

    /// Scores `subject`, of the account `did`, with `c`, in turn, trying
    /// again after a failure until [`Timing::attempts`].
    fn queue(
        self: Arc<Self>,
        c: &'static Classifier,
        subject: String,
        did: String,
        turns: Arc<Semaphore>,
    ) {
        tokio::spawn(async move {
            let scored = tried(self.timing, || async {
                let _turn = turns.acquire().await.expect("never closed");
                self.score(c, &subject, &did).await.map(drop)
            });
            if let Err(e) = scored.await {
                tracing::warn!(classifier = c.name, %subject, error = %e, "classify: dropped");
                self.unreadable(&e).await;
            }
        });
    }

    /// Asks after the account whose picture failed a subject, if that is
    /// what failed it ([`Unreadable`]), and reads its repo whole again if
    /// its host has it ([`crate::accounts::recheck`]).
    async fn unreadable(&self, e: &anyhow::Error) {
        let Some(Unreadable { did, .. }) = e.downcast_ref::<Unreadable>() else {
            return;
        };
        let index = self.index();
        let rechecked = crate::accounts::recheck(index, &self.app.ctx, did).await;
        let rechecked = rechecked.and_then(|r| match r {
            Rechecked::Active => index.resync(did).map(|()| r),
            r => Ok(r),
        });
        tracing::info!(%did, ?rechecked, "classify: asked after a picture's account");
    }

    /// Labels the post at `uri` `spam` if `did` was bridged in, apart from
    /// the loop that takes arrivals, as a DID document may be slow to
    /// read, trying again after a failure until [`Timing::attempts`].
    fn bridged(self: Arc<Self>, uri: String, did: String) {
        if self.labeler().is_none() {
            return;
        }
        tokio::spawn(async move {
            let labeled = tried(self.timing, || self.label_bridged(&uri, &did));
            if let Err(e) = labeled.await {
                tracing::warn!(%uri, error = %e, "classify: labeling a bridged post");
            }
        });
    }

    async fn label_bridged(&self, uri: &str, did: &str) -> anyhow::Result<()> {
        let labeler = self.labeler().expect("a labeler");
        let index = self.index();
        let bridged = match index.read(|db| classifiers::bridged(db, did))? {
            true => true,
            false => {
                let doc = self.app.ctx.resolver.document(did).await?;
                classifiers::bridged_host(&doc)
            }
        };
        if bridged {
            let now = grain::keys::now_iso();
            index.label_once(labeler, uri, "spam", BRIDGED, &now)?;
        }
        Ok(())
    }

    /// Scores `subject`, of the account `did`, with `c`, as it stands now.
    /// A story scored, or passed over, is held no longer
    /// ([`Index::unhold`]).
    pub async fn score(&self, c: &Classifier, subject: &str, did: &str) -> anyhow::Result<Scored> {
        let scored = self.scored(c, subject, did).await?;
        if c.covers(STORY) {
            self.index().unhold(subject)?;
        }
        Ok(scored)
    }

    async fn scored(&self, c: &Classifier, subject: &str, did: &str) -> anyhow::Result<Scored> {
        let Some(clef) = &self.clef else {
            return Ok(Scored::Skipped);
        };
        let index = self.index();
        if !index.may_classify(did)? {
            return Ok(Scored::Skipped);
        }
        let space = space_story(subject).map(|(kind, account, _)| (kind, account));
        let held = match (record_uri(subject), &space) {
            (Some((_, collection, _)), _) => {
                let table = records::table_of(collection).expect("a collection classified");
                index.holds(table, subject)?
            }
            (None, Some(_)) => index.holds_private_story(subject)?,
            (None, None) => true,
        };
        if !held {
            return Ok(Scored::Skipped);
        }
        let handle = index.handle(did)?.flatten();
        let s = Subject {
            uri: subject.to_string(),
            did: did.to_string(),
            handle,
        };
        let Some(state) = index.read(|db| (c.state)(db, &s))? else {
            return Ok(Scored::Skipped);
        };
        let fingerprint = Sha256::new()
            .chain_update(c.version())
            .chain_update(state.to_string())
            .finalize();
        let fingerprint: String = fingerprint[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if index.fingerprint(c.name, subject)?.as_deref() == Some(&fingerprint) {
            return Ok(Scored::Skipped);
        }
        let mut images = vec![];
        for (did, cid) in (c.images)(&state).into_iter().take(MOST_IMAGES) {
            let bytes = match &space {
                Some((kind, account)) => self.space_blob(*kind, account, &did, &cid).await?,
                None => {
                    let url = self.app.cdn.at(&did, &cid, THUMBNAIL_OG);
                    self.fetch(&url)
                        .await
                        .map_err(|why| Unreadable { did, why })?
                }
            };
            images.push(data_url(
                tokio::task::spawn_blocking(move || shrink(&bytes)).await??,
            ));
        }
        if c.frames && state["video"].is_string() {
            let room = MOST_IMAGES.saturating_sub(images.len()).min(CLIP_FRAMES);
            images.extend(self.frames(subject, room).await?);
        }
        let named = c.model.map(|m| clef.with_model(m));
        let clef = named.as_ref().unwrap_or(clef);
        let http = &self.app.ctx.http;
        // Each request at once, and every one answered or nothing kept,
        // to be tried again: the signals of one alone would read the
        // others' questions as no.
        let questions: Vec<serde_json::Value> = c.questions.iter().map(|q| q()).collect();
        let asked = questions
            .iter()
            .map(|q| clef::ask(http, clef, &state, q, &images, self.timing.clef));
        let answered = futures::future::try_join_all(asked).await?;
        let model = answered[0].model.clone();
        let signals: Vec<_> = answered.into_iter().flat_map(|a| a.signals).collect();
        let now = grain::keys::now_iso();
        index.classified(&crate::index::classify::Classification {
            subject: subject.to_string(),
            subject_did: did.to_string(),
            classifier: c.name.to_string(),
            signals: signals.clone(),
            state,
            fingerprint,
            model,
            scanned_at: now.clone(),
        })?;
        if !c.genres.is_empty() {
            let genres: Vec<&str> = c
                .genres
                .iter()
                .filter(|(genre, cutoff)| {
                    let signal = signals.iter().find(|(s, _)| s == *genre);
                    signal.is_some_and(|(_, s)| s.score >= *cutoff)
                })
                .map(|(genre, _)| *genre)
                .collect();
            index.scored_genres(subject, &genres)?;
        }
        let unacted = Scored::Asked {
            filed: false,
            labeled: false,
        };
        let Some((signal, score)) = c.crossing(&signals) else {
            return Ok(unacted);
        };
        // A report names its reporter by DID: the server's, as its labels.
        let Some(by) = self.labeler() else {
            return Ok(unacted);
        };
        let reason = format!("{}: {signal} {score:.2}", c.name);
        let label = (c.label)(signal);
        let labeled = c.labels && index.auto_label(by, subject, label, &reason, &now)?;
        if labeled {
            tracing::info!(classifier = c.name, %subject, label, "classify: labeled");
        }
        // Sure enough, the label stands with no report for a person, its
        // owner's appeal the way back: where it stands, as given now or
        // before, and its owner may appeal it, as of a story in a private
        // account's space they may not.
        let sure = c.labels
            && space.is_none()
            && self.app.automatic.sure(signal, score)
            && index.labeled(by, subject, label)?;
        if sure {
            tracing::info!(classifier = c.name, %subject, label, "classify: sure, not reported");
            return Ok(Scored::Asked {
                filed: false,
                labeled,
            });
        }
        let filed = index.file_report_once(&NewReport {
            subject,
            subject_did: did,
            label,
            reason_type: None,
            reason: Some(&reason),
            reported_by: by,
            created_at: &now,
        })?;
        let filed = filed.is_some();
        if filed {
            tracing::info!(classifier = c.name, %subject, label, "classify: filed a report");
        }
        Ok(Scored::Asked { filed, labeled })
    }

    /// The bytes at `url`.
    async fn fetch(&self, url: &str) -> anyhow::Result<bytes::Bytes> {
        let res = self
            .app
            .ctx
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?;
        Ok(res.bytes().await?)
    }

    /// The blob `cid` of `did` in `account`'s space of `kind`, a private
    /// account's or a close friends', as Grain, a member, reads it
    /// ([`crate::spaces::picture::blob`]).
    async fn space_blob(
        &self,
        kind: crate::private::Kind,
        account: &str,
        did: &str,
        cid: &str,
    ) -> anyhow::Result<bytes::Bytes> {
        let read = crate::spaces::picture::blob(&self.app, account, kind.name(), did, cid);
        let (_, bytes) = read.await.expect("an account's own space is read")?;
        Ok(bytes)
    }

    /// `room` frames of the clip of the story `uri`, spread across it, as
    /// JPEG `data:` URLs: none where it has no clip
    /// ([`crate::clip::frames::of_story`]).
    async fn frames(&self, uri: &str, room: usize) -> anyhow::Result<Vec<String>> {
        if room == 0 {
            return Ok(Vec::new());
        }
        let Some((_, frames)) = crate::clip::frames::of_story(&self.app, uri).await? else {
            return Ok(Vec::new());
        };
        let picked = spread(frames.len(), room);
        let chosen: Vec<image::RgbImage> = frames
            .into_iter()
            .enumerate()
            .filter(|(i, _)| picked.contains(i))
            .map(|(_, f)| f.image)
            .collect();
        let encoded = tokio::task::spawn_blocking(move || {
            let each = chosen
                .into_iter()
                .map(|f| jpeg(image::DynamicImage::ImageRgb8(f)));
            each.collect::<anyhow::Result<Vec<_>>>()
        });
        Ok(encoded.await??.into_iter().map(data_url).collect())
    }
}

/// The reason a bridged account's post is labeled `spam` for.
pub const BRIDGED: &str = "bridged";

/// A picture of `did`'s the CDN could not draw, and why: what fails a
/// subject whose account is then asked after ([`Classify::unreadable`]).
#[derive(Debug)]
struct Unreadable {
    did: String,
    why: anyhow::Error,
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "a picture of {}'s could not be drawn: {:#}",
            self.did, self.why
        )
    }
}

impl std::error::Error for Unreadable {}

/// `k` of `n` frames, in order, spread across them: each the middle of
/// its part of `k` equal parts; all of them where there are no more.
pub fn spread(n: usize, k: usize) -> Vec<usize> {
    match n <= k {
        true => (0..n).collect(),
        false => (0..k).map(|i| (2 * i + 1) * n / (2 * k)).collect(),
    }
}

/// `jpeg` as a `data:` URL.
fn data_url(jpeg: Vec<u8>) -> String {
    format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg))
}

/// Runs `f` until it succeeds, [`Timing::attempts`] times at most,
/// waiting [`Timing::retry`] after the first failure, doubled after each
/// one after; the last failure, if none did.
async fn tried<F, Fut>(timing: Timing, mut f: F) -> anyhow::Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = anyhow::Result<()>>,
{
    let mut attempt = 1;
    loop {
        let Err(e) = f().await else {
            return Ok(());
        };
        if attempt >= timing.attempts {
            return Err(e);
        }
        tokio::time::sleep(timing.retry * 2u32.pow(attempt - 1)).await;
        attempt += 1;
    }
}

/// `bytes`, a PNG, JPEG or WebP, as a JPEG no more than [`IMAGE_EDGE`] on
/// its longer side.
pub fn shrink(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    jpeg(image::load_from_memory(bytes)?)
}

/// `image` as a JPEG no more than [`IMAGE_EDGE`] on its longer side.
fn jpeg(image: image::DynamicImage) -> anyhow::Result<Vec<u8>> {
    let image = match image.width().max(image.height()) > IMAGE_EDGE {
        true => image.resize(
            IMAGE_EDGE,
            IMAGE_EDGE,
            image::imageops::FilterType::Triangle,
        ),
        false => image,
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
    image.to_rgb8().write_with_encoder(encoder)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_shrunk_to_512_as_jpeg() {
        let png = |w, h| {
            let mut out = std::io::Cursor::new(Vec::new());
            let image = image::RgbImage::from_pixel(w, h, image::Rgb([200, 10, 10]));
            image.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let big = image::load_from_memory(&shrink(&png(2000, 1000)).unwrap()).unwrap();
        assert_eq!((big.width(), big.height()), (512, 256));
        let small = shrink(&png(100, 300)).unwrap();
        assert!(small.starts_with(&[0xFF, 0xD8, 0xFF]));
        let small = image::load_from_memory(&small).unwrap();
        assert_eq!((small.width(), small.height()), (100, 300));
        assert!(shrink(b"<html>").is_err());
    }

    #[test]
    fn frames_are_spread_across_a_clip() {
        assert_eq!(spread(15, 3), [2, 7, 12]);
        assert_eq!(spread(21, 3), [3, 10, 17]);
        assert_eq!(spread(4, 3), [0, 2, 3]);
        assert_eq!(spread(2, 3), [0, 1]);
        assert_eq!(spread(9, 0), Vec::<usize>::new());
    }
}
