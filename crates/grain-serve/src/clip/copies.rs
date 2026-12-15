//! The copies of stories' clips grain-serve keeps on disk to serve them
//! from ([`super`]), so that a player asking a clip a range at a time, as
//! Safari and iOS's player do, about one a second, is answered each from
//! the file in a moment, rather than each read again from the clip's
//! start at its PDS or space.
//!
//! A copy is made once, by one fetch however many ask for it at once: by
//! the first request for a clip with none, or by the keeper as it gives
//! the clip to Bunny ([`crate::video`]), which fetches it the moment the
//! story is posted. Each request waits for it whole: its bytes are held to
//! the clip's CID, and to the size its record says, and read no further
//! than that ([`Copies::most`] at most), and a clip that fails either is
//! refused, kept nowhere.
//!
//! The copies are kept in a directory of this run's own, the others under
//! it, of runs before, removed as it starts ([`Copies::under`]): no more
//! than [`Copies::cap`] bytes of them, the least lately asked for dropped
//! first, none for longer than [`Copies::keep`]. A copy goes, too, once
//! its story no longer shows with that clip (deleted, taken down, its
//! account gone or taken down, a private one no longer private) or Bunny
//! plays the clip in its place, as the sweeper finds ([`start`]): woken as
//! the index lets a story go or Bunny's word comes, and each minute.

use super::{Clip, fetched, named, playable};
use crate::App;
use crate::index::Index;
use anyhow::{Context, bail, ensure};
use atproto::blob::BlobRef;
use atproto::cid::{Cid, RAW};
use axum::body::{Body, Bytes};
use futures::TryStreamExt;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::watch;
use tokio_util::io::ReaderStream;

/// The most bytes of copies kept: some hundred clips of the camera's.
pub const CAP: u64 = 2_000_000_000;
/// The longest a copy is kept: a story's day.
pub const KEEP: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the sweeper looks over the copies, woken or not.
const SWEEP: Duration = Duration::from_secs(60);
/// How much of a copy is read at a time, serving it.
const CHUNK: usize = 64 * 1024;

/// The copies of stories' clips, on disk.
pub struct Copies {
    dir: PathBuf,
    /// The most bytes of copies kept, the least lately asked for dropped
    /// past it.
    pub cap: u64,
    /// The largest clip copied: [`crate::video::MOST_BYTES`].
    pub most: u64,
    /// The longest a copy is kept.
    pub keep: Duration,
    held: Mutex<Held>,
}

/// What the copies are, as they are now.
#[derive(Default)]
struct Held {
    copies: HashMap<Clip, Kept>,
    /// The bytes of those made whole.
    used: u64,
    /// Counts each time one is asked for, to say which was lately.
    asked: u64,
    /// Counts the copies begun, each one's file named by its count.
    begun: u64,
}

/// A clip's copy, whole or being made.
struct Kept {
    file: PathBuf,
    made: Instant,
    /// When it was last asked for, by [`Held::asked`].
    asked: u64,
    /// Its bytes, once whole.
    size: u64,
    filled: watch::Receiver<Filled>,
}

/// How a copy's making stands.
#[derive(Debug, Clone, PartialEq)]
enum Filled {
    Coming,
    /// Whole, of this type.
    Whole(String),
    Failed,
}

impl Kept {
    fn whole(&self) -> bool {
        matches!(*self.filled.borrow(), Filled::Whole(_))
    }
}

impl Copies {
    /// Copies kept in `dir`, made when the first is, and removed with
    /// them: no more than `cap` bytes, of no clip past `most`, for no longer
    /// than `keep`.
    pub fn new(dir: PathBuf, cap: u64, most: u64, keep: Duration) -> Copies {
        Copies {
            dir,
            cap,
            most,
            keep,
            held: Mutex::default(),
        }
    }

    /// [`Copies::new`], in a directory of this run's own under `root`, as
    /// [`CAP`], [`crate::video::MOST_BYTES`] and [`KEEP`] say, everything
    /// else under `root` removed: what runs before left, a run beside it
    /// as a rollout hands over making again what it asks for.
    pub fn under(root: &Path) -> std::io::Result<Copies> {
        match std::fs::remove_dir_all(root) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        Ok(Copies::new(
            root.join(run()),
            CAP,
            crate::video::MOST_BYTES,
            KEEP,
        ))
    }

    /// Where they are kept.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The copy of `clip`, to wait on until it is whole: the one kept or
    /// being made, else one begun, by [`fill`].
    fn claim(&self, app: &Arc<App>, clip: &Clip, file: &BlobRef) -> watch::Receiver<Filled> {
        let mut held = self.held.lock().unwrap();
        held.asked += 1;
        let asked = held.asked;
        self.expire(&mut held);
        if let Some(copy) = held.copies.get_mut(clip) {
            copy.asked = asked;
            return copy.filled.clone();
        }
        held.begun += 1;
        let path = self.dir.join(held.begun.to_string());
        let (to, filled) = watch::channel(Filled::Coming);
        let copy = Kept {
            file: path.clone(),
            made: Instant::now(),
            asked,
            size: 0,
            filled: filled.clone(),
        };
        held.copies.insert(clip.clone(), copy);
        let (app, clip, file) = (app.clone(), clip.clone(), file.clone());
        tokio::spawn(async move {
            let made = fill(&app, &clip, &file, &path).await;
            to.send_replace(app.clips.made(&clip, &path, made));
        });
        filled
    }

    /// Keeps `clip`'s copy at `path` as `made` says, if it is still the
    /// one kept: whole, the least lately asked for others dropped past
    /// [`Copies::cap`]; else gone, its file with it. How it stands.
    fn made(&self, clip: &Clip, path: &Path, made: anyhow::Result<(u64, String)>) -> Filled {
        let mut held = self.held.lock().unwrap();
        let ours = held.copies.get(clip).is_some_and(|c| c.file == path);
        let made = made.and_then(|made| {
            ensure!(ours, "dropped as it was copied");
            Ok(made)
        });
        let (size, mime) = match made {
            Ok(made) => made,
            Err(e) => {
                tracing::info!(did = %clip.did, cid = %clip.cid, error = %format!("{e:#}"), "a story's clip not copied");
                let _ = std::fs::remove_file(path);
                if ours {
                    held.copies.remove(clip);
                }
                return Filled::Failed;
            }
        };
        held.copies.get_mut(clip).expect("ours").size = size;
        held.used += size;
        let others = held
            .copies
            .iter()
            .filter(|(c, copy)| *c != clip && copy.whole());
        let mut others: Vec<(u64, Clip)> =
            others.map(|(c, copy)| (copy.asked, c.clone())).collect();
        others.sort_by_key(|(asked, _)| *asked);
        for (_, other) in others {
            if held.used <= self.cap {
                break;
            }
            drop_copy(&mut held, &other);
        }
        Filled::Whole(mime)
    }

    /// The copy of `clip`, whole, opened: none where it is gone, its file
    /// with it.
    fn opened(&self, clip: &Clip, mime: String) -> Option<Opened> {
        let mut held = self.held.lock().unwrap();
        let copy = held.copies.get(clip)?;
        match std::fs::File::open(&copy.file) {
            Ok(file) => Some(Opened {
                size: copy.size,
                mime,
                path: copy.file.clone(),
                file,
            }),
            Err(_) => {
                drop_copy(&mut held, clip);
                None
            }
        }
    }

    /// Drops the copies kept past [`Copies::keep`].
    fn expire(&self, held: &mut Held) {
        let old = held
            .copies
            .iter()
            .filter(|(_, c)| c.whole() && c.made.elapsed() >= self.keep);
        let old: Vec<Clip> = old.map(|(clip, _)| clip.clone()).collect();
        for clip in &old {
            drop_copy(held, clip);
        }
    }

    /// Drops the copy of `clip`, if one is kept or being made.
    pub fn remove(&self, clip: &Clip) {
        drop_copy(&mut self.held.lock().unwrap(), clip);
    }

    /// The clips copied, or being copied.
    pub fn clips(&self) -> Vec<Clip> {
        let held = self.held.lock().unwrap();
        held.copies.keys().cloned().collect()
    }

    /// The bytes of the copies kept whole.
    pub fn used(&self) -> u64 {
        self.held.lock().unwrap().used
    }
}

/// [`Copies::new`] as [`Copies::under`] says, in a directory of its own
/// under the system's temporary one: for a server with no index file to
/// keep them beside.
impl Default for Copies {
    fn default() -> Copies {
        let root = std::env::temp_dir().join("grain-serve-clips");
        Copies::new(root.join(run()), CAP, crate::video::MOST_BYTES, KEEP)
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A name of this run's own, for its directory.
fn run() -> String {
    static RUNS: AtomicU64 = AtomicU64::new(0);
    let n = RUNS.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{n}", std::process::id(), grain::keys::now_micros())
}

/// Takes `clip`'s copy out of `held`, its file with it.
fn drop_copy(held: &mut Held, clip: &Clip) {
    let Some(copy) = held.copies.remove(clip) else {
        return;
    };
    held.used -= copy.size;
    let _ = std::fs::remove_file(&copy.file);
}

/// Copies `clip`, whose record names `file`, to `path`, from its PDS or
/// space: its size and type, once its bytes are held to its CID and its
/// record's size.
async fn fill(
    app: &App,
    clip: &Clip,
    file: &BlobRef,
    path: &Path,
) -> anyhow::Result<(u64, String)> {
    let started = Instant::now();
    let most = app.clips.most;
    let most = file.size.unwrap_or(most).min(most);
    let want = Cid::parse(&clip.cid).context("its CID")?;
    let mut res = fetched(app, clip).await?;
    let served = res.headers().get(reqwest::header::CONTENT_TYPE);
    let served = served.and_then(|v| v.to_str().ok()).map(str::to_string);
    let mime = served.filter(|m| playable(m));
    let mime = mime.unwrap_or_else(|| file.mime_type.clone());
    ensure!(playable(&mime), "it is {mime}, not a video");
    tokio::fs::create_dir_all(&app.clips.dir).await?;
    let mut out = tokio::fs::File::create(path).await?;
    let mut hash = Sha256::new();
    let mut size = 0;
    while let Some(chunk) = res.chunk().await? {
        size += chunk.len() as u64;
        ensure!(size <= most, "past {most} bytes");
        hash.update(&chunk);
        out.write_all(&chunk).await?;
    }
    out.flush().await?;
    let digest: [u8; 32] = hash.finalize().into();
    ensure!(
        want.codec() == RAW && *want.digest() == digest,
        "its bytes are not {}",
        clip.cid
    );
    let said = file.size.unwrap_or(size);
    ensure!(size == said, "{size} bytes, its record says {said}");
    let ms = started.elapsed().as_millis() as u64;
    tracing::info!(did = %clip.did, cid = %clip.cid, bytes = size, ms, "a story's clip copied");
    Ok((size, mime))
}

/// A copy, whole, opened to serve: its size and type, and where it is,
/// for what reads its frames ([`super::frames`]).
pub struct Opened {
    pub size: u64,
    pub mime: String,
    pub path: PathBuf,
    file: std::fs::File,
}

impl Opened {
    /// `len` bytes of it from `start`, as they are read from the file.
    pub fn range(self, start: u64, len: u64) -> Body {
        let mut file = tokio::fs::File::from_std(self.file);
        let read = futures::stream::once(async move {
            file.seek(SeekFrom::Start(start)).await?;
            Ok::<_, std::io::Error>(ReaderStream::with_capacity(file.take(len), CHUNK))
        });
        Body::from_stream(read.try_flatten())
    }

    /// All of it.
    pub async fn bytes(self) -> std::io::Result<Bytes> {
        let mut file = tokio::fs::File::from_std(self.file);
        let mut bytes = Vec::with_capacity(self.size as usize);
        file.read_to_end(&mut bytes).await?;
        Ok(bytes.into())
    }
}

/// The copy of `clip`, whose record names `file`, whole and opened: the
/// one kept, else made, by one fetch however many ask for it at once.
pub async fn open(app: &Arc<App>, clip: &Clip, file: &BlobRef) -> anyhow::Result<Opened> {
    // A copy dropped between its making and its opening is made again,
    // once.
    let mut tries = 0;
    loop {
        let mut filled = app.clips.claim(app, clip, file);
        let done = filled.wait_for(|f| *f != Filled::Coming).await;
        let mime = match done.as_deref() {
            Ok(Filled::Whole(mime)) => mime.clone(),
            _ => bail!("not copied"),
        };
        if let Some(opened) = app.clips.opened(clip, mime) {
            return Ok(opened);
        }
        tries += 1;
        ensure!(tries < 2, "its copy went as it was opened");
    }
}

/// Starts the sweeper of `app`'s copies ([`sweep`]), for a server with an
/// index: woken as the index lets a story go or Bunny's word comes
/// ([`crate::index::Index::clips_told`]), and each minute.
pub fn start(app: Arc<App>) {
    let Some(index) = app.index.clone() else {
        return;
    };
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = index.clips_told() => {}
                () = tokio::time::sleep(SWEEP) => {}
            }
            sweep(&app, &index);
        }
    });
}

/// Drops each copy no longer served from ([`kept`]), and those kept past
/// [`Copies::keep`].
fn sweep(app: &App, index: &Index) {
    for clip in app.clips.clips() {
        if !kept(app, index, &clip) {
            app.clips.remove(&clip);
        }
    }
    app.clips.expire(&mut app.clips.held.lock().unwrap());
}

/// Whether the copy of `clip` is still served from: its story shows with
/// that clip, and its view names it as grain-serve serves it, not as
/// Bunny plays it ([`crate::read::views`]).
fn kept(app: &App, index: &Index, clip: &Clip) -> bool {
    if named(app, clip).is_none() {
        return false;
    }
    let uri = clip.story();
    let playing = index.playing_video(&uri, &clip.cid);
    let playing = playing.inspect_err(
        |e| tracing::warn!(%uri, error = %e, "video: reading whether Bunny plays a clip"),
    );
    let playing = playing.ok().flatten();
    !playing.is_some_and(|guid| app.cdn.video_urls(&guid, None).is_some())
}
