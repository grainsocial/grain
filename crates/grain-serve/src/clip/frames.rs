//! A story's clip's frames, as what checks a clip reads it
//! ([`crate::csam`]): its first frame and about one a second after it, in
//! order, each downscaled to at most [`EDGE`] pixels on its longer side,
//! turned as the clip says it is shown.
//!
//! They are decoded by ffmpeg, in a process of its own, from grain-serve's
//! copy of the clip ([`super::copies`]), never from the network: an ffmpeg
//! built with nothing but the MP4 and WebM demuxers, the H.264, HEVC, VP8
//! and VP9 decoders, scaling and a PPM encoder (`deploy/ffmpeg.sh`), found
//! on the `PATH`. It reads no stdin, writes its frames to a pipe and no
//! file (its file size limit is 0), and is held to [`TAKES`] of wall-clock
//! time, [`CPU_SECONDS`] of CPU and, on Linux, [`MEMORY`] of address
//! space, set by the shell that starts it (`ulimit`), decoding frames of no
//! more than [`PIXELS`] each, [`AT_ONCE`] clips at a time. A clip it
//! cannot decode within those is [`Refused`]: no frame of it is checked,
//! so it is never served. So is one that runs past the policy
//! ([`crate::video::MOST_MILLIS`]), whatever its record says of its
//! length: more than [`MOST`] frames come of it. One it decodes with no
//! frame (no video in it) has none, which a check refuses too.

use super::Clip;
use super::copies::{self, Opened};
use crate::App;
use anyhow::Context;
use image::RgbImage;
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OnceCell, Semaphore};

/// The longest side a frame is kept at: enough for a perceptual hash, which
/// reads 64 by 64, and for a classifier's look.
pub const EDGE: u32 = 256;
/// The most frames a clip within the policy has. ffmpeg's `fps=1` takes,
/// for each second from the first frame on, the frame nearest it, so a
/// clip `n` seconds long, rounded, gives `n` frames: 20 for the policy's
/// 20 seconds ([`crate::video::MOST_MILLIS`]), the first frame among them.
/// One more, and the clip is longer than it may be.
pub const MOST: usize = (crate::video::MOST_MILLIS / 1000) as usize;
/// How much of a clip is read, in seconds: past the policy, so that a
/// longer clip, whatever its record says, gives more than [`MOST`] frames.
const SECONDS: i64 = crate::video::MOST_MILLIS / 1000 + 2;
/// The largest frame ffmpeg decodes, in pixels: 4K.
pub const PIXELS: &str = "8294400";
/// How long ffmpeg may take, wall-clock, before it is killed and the clip
/// refused: a 15 s 1080x1920 clip at 8 Mbps took 0.6 to 1 s on 2026-12-14
/// (2.2 s of CPU, on an Apple M-series machine, loaded and not).
pub const TAKES: Duration = Duration::from_secs(20);
/// How much CPU time ffmpeg may use, in seconds, over its threads.
pub const CPU_SECONDS: u64 = 30;
/// How much address space ffmpeg may map, on Linux.
pub const MEMORY: u64 = 2 << 30;
/// The threads ffmpeg decodes with: the CPUs grain-serve's container has.
/// There, on 2026-12-17, a 7.5 s 1080x1920 clip at 8 Mbps took 1.7 s with
/// 2 threads or 4, and two at once 3.4 s with 2 and 3.6 s with 4.
const THREADS: &str = "2";
/// How many clips are decoded at once.
pub const AT_ONCE: usize = 2;
/// How long a clip's frames are kept once read: past the checks that ask
/// for them as it is posted, within seconds of each other (the CSAM check
/// of its arrival, and of the first read meeting it; the classifier), so
/// that it is decoded once for all of them, not once each at once, three
/// decodes sharing grain-serve's two CPUs taking three times as long.
pub const KEEP: Duration = Duration::from_secs(120);
/// The program, as the `PATH` finds it.
const FFMPEG: &str = "ffmpeg";

static TURNS: Semaphore = Semaphore::const_new(AT_ONCE);

/// The frames of the clips read lately, by CID, each read once however
/// many ask for it at once, and kept for [`KEEP`]. A read that fails is
/// not kept: the next to ask reads it again.
#[derive(Default)]
pub struct Read {
    held: Mutex<HashMap<String, (Instant, Reading)>>,
}

/// A clip's frames, being read or read.
type Reading = Arc<OnceCell<Vec<Frame>>>;

impl Read {
    /// The frames of the clip `cid`: those kept or being read, else those
    /// `read` reads.
    async fn of<F, Fut>(&self, cid: &str, read: F) -> anyhow::Result<Vec<Frame>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = anyhow::Result<Vec<Frame>>>,
    {
        let cell = {
            let mut held = self.held.lock().unwrap();
            held.retain(|_, (at, _)| at.elapsed() < KEEP);
            let entry = held.entry(cid.to_string());
            let (_, cell) = entry.or_insert_with(|| (Instant::now(), Arc::default()));
            cell.clone()
        };
        cell.get_or_try_init(read).await.cloned()
    }
}

/// A frame of a clip: about when it is shown, from the clip's start, and
/// the picture.
#[derive(Clone)]
pub struct Frame {
    pub at: Duration,
    pub image: RgbImage,
}

/// Why a clip's frames could not be read: ffmpeg failed on it, or took
/// past its limits. Any other error (no copy, no ffmpeg) is not the clip's,
/// and is tried again.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "refused: {}", self.0)
    }
}

impl std::error::Error for Refused {}

/// The frames of the clip a story's record names, the story at `uri`, from
/// its copy, made if there is none ([`copies::open`]), or as read lately
/// ([`Read`]): its CID and its frames; none where the index holds no such
/// story, it names no clip grain-serve takes ([`crate::video::takes`]), or
/// it is in a space another account holds.
pub async fn of_story(app: &Arc<App>, uri: &str) -> anyhow::Result<Option<(String, Vec<Frame>)>> {
    let found = match app.index.as_ref() {
        Some(index) => index.found_story(uri)?,
        None => None,
    };
    let named = found.as_ref().and_then(|found| {
        let file = crate::video::takes(&found.story.video.as_ref()?.0)?;
        Some((Clip::of(found, uri, &file.cid.to_string())?, file))
    });
    let Some((clip, file)) = named else {
        return Ok(None);
    };
    let read = || async {
        let copy = copies::open(app, &clip, &file).await?;
        of_copy(&copy).await
    };
    let frames = app.clips.frames.of(&clip.cid, read).await?;
    Ok(Some((clip.cid.clone(), frames)))
}

/// The frames of `copy`, a clip's copy, opened.
pub async fn of_copy(copy: &Opened) -> anyhow::Result<Vec<Frame>> {
    let read = frames(&copy.path).await;
    // A copy dropped before ffmpeg opened it is no fault of the clip's.
    match read {
        Err(e) if e.is::<Refused>() && !copy.path.exists() => Err(e.context("its copy went")),
        read => read,
    }
}

/// The frames of the clip at `path`: [`Refused`] where ffmpeg cannot read
/// it within its limits.
pub async fn frames(path: &Path) -> anyhow::Result<Vec<Frame>> {
    let _turn = TURNS.acquire().await.expect("never closed");
    let started = Instant::now();
    let scale = format!(
        "fps=1,scale=w='min({EDGE},iw)':h='min({EDGE},ih)':force_original_aspect_ratio=decrease:flags=area"
    );
    // ffmpeg started by the shell, which holds it to its limits first.
    let mut command = tokio::process::Command::new("sh");
    command
        .args(["-c", &limited(), FFMPEG])
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args([
            "-threads",
            THREADS,
            "-max_pixels",
            PIXELS,
            "-t",
            &SECONDS.to_string(),
            "-i",
        ])
        .arg(path)
        .args(["-an", "-sn", "-dn", "-vf", &scale])
        .args(["-frames:v", &(MOST + 1).to_string()])
        .args(["-c:v", "ppm", "-f", "image2pipe", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn().context("starting ffmpeg")?;
    let waited = tokio::time::timeout(TAKES, child.wait_with_output()).await;
    let out = waited.map_err(|_| Refused(format!("past {}s", TAKES.as_secs())))?;
    let out = out.context("running ffmpeg")?;
    // The shell found no ffmpeg: no fault of the clip's.
    anyhow::ensure!(out.status.code() != Some(127), "no {FFMPEG} on the PATH");
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let said: String = said
            .lines()
            .last()
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect();
        return Err(Refused(format!("ffmpeg {}: {said}", out.status)).into());
    }
    let frames = parse(&out.stdout).map_err(Refused)?;
    // Served and given to Bunny whole, a clip is read whole: one longer than
    // the policy, whose end would go unchecked, is refused.
    let long = || Refused(format!("longer than {MOST} s, past {MOST} frames"));
    anyhow::ensure!(frames.len() <= MOST, long());
    let ms = started.elapsed().as_millis() as u64;
    tracing::debug!(frames = frames.len(), ms, "a clip's frames read");
    Ok(frames)
}

/// The shell's script that holds what it runs, `$0` with its arguments, to
/// ffmpeg's limits, then runs it in its place: [`CPU_SECONDS`], no file
/// written, and on Linux [`MEMORY`] (in KiB, as `ulimit` takes it).
fn limited() -> String {
    let mut script = format!("ulimit -t {CPU_SECONDS} && ulimit -f 0 && ");
    if cfg!(target_os = "linux") {
        script += &format!("ulimit -v {} && ", MEMORY / 1024);
    }
    script + "exec \"$0\" \"$@\""
}

/// The frames of `out`, ffmpeg's PPM images one after another, a second
/// apart.
fn parse(mut out: &[u8]) -> Result<Vec<Frame>, String> {
    let mut frames = Vec::new();
    while !out.is_empty() {
        let (image, rest) = ppm(out).ok_or("a frame ffmpeg wrote is not a PPM")?;
        let at = Duration::from_secs(frames.len() as u64);
        frames.push(Frame { at, image });
        out = rest;
    }
    Ok(frames)
}

/// The first PPM image (`P6`, 8 bits) of `bytes`, and what follows it.
fn ppm(bytes: &[u8]) -> Option<(RgbImage, &[u8])> {
    let mut rest = bytes.strip_prefix(b"P6")?;
    let mut field = || {
        let start = rest.iter().position(|b| !b.is_ascii_whitespace())?;
        let len = rest[start..].iter().position(|b| b.is_ascii_whitespace())?;
        let value = std::str::from_utf8(&rest[start..start + len])
            .ok()?
            .parse::<u32>()
            .ok();
        rest = &rest[start + len..];
        value
    };
    let (w, h, max) = (field()?, field()?, field()?);
    if max != 255 || w == 0 || h == 0 || w > EDGE || h > EDGE {
        return None;
    }
    // One whitespace byte, then the pixels.
    let rest = rest.get(1..)?;
    let len = (w * h * 3) as usize;
    let pixels = rest.get(..len)?.to_vec();
    Some((RgbImage::from_raw(w, h, pixels)?, &rest[len..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_story_with_no_clip_to_read_has_no_frames() {
        use crate::index::Index;
        use crate::index::private::{Record, Records, uri_of};
        use crate::private::Kind;
        use serde_json::json;
        let ctx = grain::env::Ctx::new(grain::env::Env::from_vars(|_| None));
        let (alice, bob) = ("did:plc:alice", "did:plc:bob");
        let story = format!("at://{alice}/social.grain.story/s");
        // No index.
        let bare = Arc::new(App::bare(ctx.clone()));
        assert!(of_story(&bare, &story).await.unwrap().is_none());
        let index = Arc::new(Index::memory().unwrap());
        let app = Arc::new(App {
            index: Some(index.clone()),
            ..App::bare(ctx)
        });
        // No such story.
        assert!(of_story(&app, &story).await.unwrap().is_none());
        // A story with no clip.
        let blob = |cid: &str, mime: &str| json!({"$type": "blob", "ref": {"$link": cid}, "mimeType": mime, "size": 1000});
        let cover = blob(
            "bafkreicvyzgq7tlptvpxzauasocx4p673juepc5u5g6sjveb544ry6ae5a",
            "image/png",
        );
        let mut record = json!({"$type": "social.grain.story", "media": cover,
            "aspectRatio": {"width": 9, "height": 16}, "createdAt": "2026-12-14T12:00:00.000Z"});
        index.put(&story, "bafystory", &record).unwrap();
        assert!(of_story(&app, &story).await.unwrap().is_none());
        // A clip in a space another account holds, which no URL names.
        let clip = "bafkreigepa3b42djv4szobuculctsz5nxsfen2kct364ms4wguop2uxbh4";
        record["video"] = json!({"file": blob(clip, "video/mp4"), "duration": 4000});
        let kept = Record {
            collection: "social.grain.story".into(),
            rkey: "s".into(),
            cid: "bafys".into(),
            value: record.to_string(),
            subject: None,
            created_at: "2026-12-14T12:00:00.000Z".into(),
        };
        index
            .keep_private_repo(Kind::Private, alice, bob, None, Records::Whole(vec![kept]))
            .unwrap();
        let theirs = uri_of(Kind::Private, alice, bob, "social.grain.story", "s");
        assert!(index.found_story(&theirs).unwrap().is_some());
        assert!(of_story(&app, &theirs).await.unwrap().is_none());
        assert_eq!(Refused("why".into()).to_string(), "refused: why");
    }

    #[tokio::test]
    async fn a_clip_s_frames_are_read_once_however_many_ask_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let read = Read::default();
        let reads = AtomicUsize::new(0);
        let frame = || Frame {
            at: Duration::ZERO,
            image: RgbImage::new(2, 2),
        };
        let reading = || async {
            reads.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(vec![frame(), frame()])
        };
        // The CSAM check of its arrival, of a read asking for it, and the
        // classifier, at once: one read.
        let asked = (0..3).map(|_| read.of("bafyclip", reading));
        for frames in futures::future::join_all(asked).await {
            assert_eq!(frames.unwrap().len(), 2);
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        // Asked again while kept: not read again.
        read.of("bafyclip", reading).await.unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        // Another clip is read; one that failed is read again by the next.
        let failing = || async { anyhow::bail!("no copy") };
        assert!(read.of("bafyother", failing).await.is_err());
        read.of("bafyother", reading).await.unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn ppm_images_one_after_another_are_frames_a_second_apart() {
        let mut out = b"P6\n2 1\n255\n".to_vec();
        out.extend([1, 2, 3, 4, 5, 6]);
        out.extend(b"P6 1 1 255 ");
        out.extend([7, 8, 9]);
        let frames = parse(&out).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].image.dimensions(), (2, 1));
        assert_eq!(frames[0].image.get_pixel(1, 0).0, [4, 5, 6]);
        assert_eq!(frames[1].at, Duration::from_secs(1));
        assert_eq!(frames[1].image.get_pixel(0, 0).0, [7, 8, 9]);
        // Cut short, past the edge, or not a PPM at all.
        assert!(parse(&out[..out.len() - 1]).is_err());
        assert!(parse(b"P6 300 1 255 ").is_err());
        assert!(parse(b"P5 1 1 255 x").is_err());
        assert!(parse(b"P6 1 1 65535 xxxxxx").is_err());
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    #[tokio::test]
    async fn each_codec_a_phone_records_is_read_a_frame_a_second() {
        // 144 by 256, of ffmpeg's test pattern: H.264 for 4 seconds, the
        // rest for 2.
        for (name, seconds) in [
            ("clip-h264.mp4", 4),
            ("clip-hevc.mp4", 2),
            ("clip-vp9.webm", 2),
            ("clip-vp8.webm", 2),
        ] {
            let frames = frames(&fixture(name)).await.unwrap();
            assert_eq!(frames.len(), seconds, "{name}");
            for (i, frame) in frames.iter().enumerate() {
                assert_eq!(frame.at, Duration::from_secs(i as u64));
                assert_eq!(frame.image.dimensions(), (144, 256), "{name}");
            }
            // The pattern moves: no two frames alike.
            assert_ne!(frames[0].image, frames[1].image, "{name}");
        }
    }

    #[tokio::test]
    async fn what_ffmpeg_cannot_read_is_refused_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        // An MP4's first box, then nothing a decoder reads; then a clip cut
        // off before its frames.
        let mut broken = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom".to_vec();
        broken.extend(std::iter::repeat_n(7u8, 4096));
        let whole = std::fs::read(fixture("clip-h264.mp4")).unwrap();
        for (i, bytes) in [broken, whole[..600].to_vec(), Vec::new()]
            .iter()
            .enumerate()
        {
            let path = dir.path().join(format!("{i}.mp4"));
            std::fs::write(&path, bytes).unwrap();
            let Err(refused) = frames(&path).await else {
                panic!("{i} read");
            };
            assert!(refused.is::<Refused>(), "{refused:#}");
        }
        assert!(started.elapsed() < TAKES);
    }

    #[tokio::test]
    async fn a_clip_longer_than_the_policy_is_refused_whatever_its_record_says() {
        // 25 seconds of the test pattern, 48 by 84 at a low bitrate: its
        // first 21 frames read, one past the 20 the policy allows.
        let Err(refused) = frames(&fixture("clip-long.mp4")).await else {
            panic!("a 25 s clip read");
        };
        let refused = refused.downcast::<Refused>().unwrap();
        assert_eq!(refused.0, "longer than 20 s, past 20 frames");
        // The 4 s one, within it, is read.
        assert_eq!(MOST, 20);
        assert_eq!(frames(&fixture("clip-h264.mp4")).await.unwrap().len(), 4);
    }
}
