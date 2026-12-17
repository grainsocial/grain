# Video stories

A story can be a clip: `social.grain.story`'s `video` holds the clean clip
(`file`, MP4 or WebM, recorded in the camera, 15 seconds at most in the
composer), its text and stickers alone on a transparent image
(`overlay`), its length (`duration`, in milliseconds) and whether it is
silent (`muted`). `media` stays a picture, the cover: the frame shown
before the clip plays, its text and stickers drawn in, which old clients
and other apps show as a still story. The clip lives on its author's PDS,
as any blob; grain-serve gives Bunny Stream a copy to transcode for HLS,
and `storyView.video` (`#videoView`) names it once its frames are checked
against known CSAM, about a second or two after it is posted (below):
the clip itself, which grain-serve streams, until Bunny says it plays,
and Bunny's HLS and MP4 after. No Bunny URL or ID is ever in a record.

## What grain-serve does

`crates/grain-serve/src/video.rs`, `src/clip.rs` and `src/clip/copies.rs`,
and `src/index/video.rs` for what the index keeps:

- **Checked first.** A story's clip is checked before anything is done
  with it (`src/clip/frames.rs`, `src/csam/mod.rs`): a story a live path
  puts new or changed is told to the CSAM scans, which copy the clip
  (below), have ffmpeg read its first frame and about one a second after
  it from the copy, each at most 256 pixels on its longer side, hash each
  with PDQ and send the hashes to Arachnid Shield at once, in one request
  (`docs/csam.md`). Until Shield has answered for every one with no
  match, the clip is not served (`/story-clip/*` answers 404), not given
  to Bunny, and `storyView.video` is absent: the story shows its cover, as
  before it could play. A match holds the story for review, as a matched
  photo is held, and its clip is never served nor given. Shield failing,
  the hashes wait and go again as an image's do, the clip unserved until
  it answers. A clip ffmpeg cannot read within its limits (20 s, 30 s of
  CPU, 2 GB of address space, 4K a frame) is refused, logged
  `csam: a story's clip refused, never to be served`, and is its story's
  cover for good; so is one longer than the policy's 20 seconds, whatever
  its record's `duration` says, as it is served and given whole: ffmpeg
  reads 22 seconds of it, one frame a second from the first, and more than
  20 frames refuse it. In grain-serve's container, of 2 CPUs, a 7.5 s
  1080x1920 clip at 8 Mbps is read in 1.7 s (2 threads; 2026-12-17), so a
  15 s one in about 3.5 s; Shield answers a request in about a second
  (`docs/csam.md`). A clip is read once for every check that asks for its
  frames within two minutes (`src/clip/frames.rs`, `Read`): the check of
  its arrival, the check a read asks for, and the classifier (below) come
  within seconds of each other, and each reading it at once took three
  times as long, past `refreshRecords`'s 8 seconds (below).
  Each clip checked is logged `csam: a story's clip checked`, with its
  frames, how long reading them took (`read`) and all of it (`ms`).
  A clip with no check passed yet is asked to be checked by the first
  read that meets its story (`getStories`, `getStory`, `getArchive`,
  public or private), at once and never waiting on it, so the next read
  names it; and the sweep's pass over clips, public and private, the
  newest first, reads them before any image (`docs/csam.md`, "The
  sweep"). `clip_check` keeps what each check said of each clip
  (`src/clip.rs`, `CHECKS`).
- **Posted once it plays.** `refreshRecords`, which HUD calls after
  writing a story and waits on before its app says the story is posted,
  answers for a story with a clip within the policy, public or in the
  caller's private account's space, once every check has passed or
  refused its clip, or 8 seconds after it was called
  (`--clip-wait-ms`), whichever is first, never failing for a slow check
  (`src/sync.rs`, `clip::settled`). It waits on the index telling of each
  check's outcome, holding nothing meanwhile; the scans check a story's
  clip before its cover and overlay. A server that checks no clips (no
  Arachnid Shield) waits for none and shows none processing. Until its
  clip is cleared, the author's own reads of the story give `video` as
  `{duration, processing: true}` (its overlay and `muted` too), with no `file` nor
  `playlist`, for the app to draw its cover as processing and read it
  again; anyone else is given no `video`. A clip a check refused or held
  is never processing.
- A story a live path puts new or changed (Jetstream, `refreshRecords`,
  or a read of a private account's space), with a clip within the policy
  (20 seconds and 30 MB at most, as its record says) and still in its day,
  is given to Bunny once it is checked: grain-serve copies the clip
  (below), from the author's PDS (`com.atproto.sync.getBlob`, following
  its redirect to where it stores blobs, as Bluesky's PDSes answer some
  with a presigned R2 URL) or, for a private account's
  story, from its space as grain-serve, a member, reads it
  (`com.atproto.space.getBlob`), makes a video in the stories' library
  titled with the story's URI, and uploads the copy's bytes. Either way it
  reads no more than 30 MB of the clip, whatever its record says: past
  that it stops reading, and gives nothing. Backfill gives nothing. A clip
  past the policy is not given, nor served: the story is its cover.
- Bunny calls `POST /bunny-stream/webhook` as the video's status changes,
  signed with the library's read-only API key (HMAC-SHA256 of the body,
  lowercase hex, `X-BunnyStream-Signature`, v1). What it says is kept by
  its `Timestamp`, so a call again (Bunny tries again for about four hours
  until answered 2xx) or one out of order changes nothing. The first
  status 3 (finished) or 4 (a resolution finished) makes the clip play
  from Bunny; 5 (failed) is kept, and the clip plays as grain-serve
  serves it. On 3, grain-serve asks Bunny which MP4s it made and how
  long the clip is: told on a queue of 1,000, it answers 503 while the
  queue is full, for Bunny to call again, rather than drop it.
- `storyView.video`, until Bunny plays it (and where no library is set,
  or Bunny failed): `file` alone, the clip as its author recorded it, at
  a URL grain-serve signs under the key it signs the pictures of spaces
  with, at the address it draws them at (`--group-pictures`, else its
  public URL), good to the end of the next hour:
  `/story-clip/<public|private>/<did>/<rkey>/<cid>/<until>/<signature>`.
  grain-serve answers it while the story shows (not deleted, not taken
  down, its account neither taken down nor gone, and a private account
  still private), its record's `video.file` is that clip within the
  policy, and it was checked (above), else 404: it serves the clip from its copy (below), with
  `Content-Type` as the PDS or space served it, or as its record says
  where that is no video (neither a video: 404), `Accept-Ranges: bytes`,
  and one range of it as asked (206 and `Content-Range`, `bytes=a-b`,
  `bytes=a-` or the last `n`, `bytes=-n`; 416 past its end), as Safari
  and iOS's player ask for nothing else; cached `public`, or `private`
  for a private account's, five minutes at most.
- The copies of clips (`src/clip/copies.rs`): iOS's player asks a clip a
  range at a time, about one a second, and grain-serve once fetched the
  clip anew from its start for each, from a private account's space at
  half a second to over a second each, so a story buffered for seconds
  before it played and stuttered as it did. So it keeps each clip it
  serves whole on disk, and answers every range from the file. A copy is
  made by one fetch, however many ask for it at once: by the keeper as it
  gives the clip to Bunny, the moment the story is posted, or by the first
  request for a clip with none (a request waits for the clip whole, then
  is answered from the copy). Once whole, its bytes are held to the
  clip's CID and to the size its record says: a clip that fails either,
  or is past 30 MB, is refused (404) and kept nowhere. The copies are
  kept under `clips/` beside the index's file (`/data/clips` in the
  container, `/mnt/data/grain-serve/clips` on the host), in a directory
  of each run's own; a run starting removes what runs before left there.
  They keep to 2 GB, the least lately asked for dropped first, and none
  past 24 hours.
  A copy goes once its story no longer shows with that clip (deleted,
  taken down, its account taken down or gone, a private account no longer
  private): a sweeper looks over them as the index lets a story go or
  Bunny's word comes, and each minute; and a request finding the story
  gone drops its copy then. Bunny playing the clip drops no copy: a
  player given the clip's URL before goes on asking it for ranges, each
  of which once fetched the clip whole again. Each copy made is logged,
  `a story's clip copied`, with its bytes and how long it took (`ms`);
  one refused, `a story's clip not copied`, with why.
- `storyView.video`, once Bunny plays it: `playlist` (HLS) and `file`
  (the MP4 up to 720p, once Bunny made it) on the library's CDN, each
  signed with Bunny's token authentication, a directory token for the
  video's own path written in the path
  (`/bcdn_token=…&token_path=…&expires=…/<guid>/playlist.m3u8`), so the
  playlist's segments pass with it, good to the end of the next hour.
- Either way, `overlay` through grain's own CDN at the `story_overlay`
  preset (WebP, alpha kept), or, for a private account's story, at a URL
  grain-serve signs and draws from the space; `duration` and `muted` as
  its record says. A private account's story is named so only to those
  its space shows to.
- A story deleted (live or found gone by backfill), an account deleted
  or taken down, a story taken down, or a private account's story, records
  or space taken down or forgotten, has its videos deleted at Bunny,
  beside the CDN's purge; so has a video given in place of another, or
  one whose upload failed. Putting a takedown back gives nothing to Bunny
  again: the clip plays as grain-serve streams it.
- Each video to delete is kept in the index (`video_delete`), in the
  transaction that lets its story go, and the keeper deletes it at Bunny
  from there. One that fails (Bunny failing or out of reach, after the
  call's own tries) stays kept and is tried again, waiting twice as long
  each time, up to an hour, until Bunny deletes it or says it has none of
  it (404); after a restart too. So none is left at Bunny, paid for, with
  nothing pointing at it.
- A story whose `media` is itself a video, which the lexicon has always
  allowed and Grain's clients never write, shows Grain's icon as its
  picture (`VIDEO_STILL`), as imgproxy draws no video.
- **Classified.** The `story-nsfw` classifier (`src/classify/`) sends
  Clef a clip story's cover, its text and stickers drawn in, and three
  of the clip's frames spread across it (`CLIP_FRAMES`, the frames the
  CSAM check read, `clip::frames::of_story`), and labels the story from
  what it says, as it does a photo story.

`story_video` is the index's table of what Bunny holds, and
`video_delete` of what is to be deleted there: neither rebuilt by
backfill (AGENTS.md, "What the appview cannot rebuild").

## Settings

All five in `/etc/grain-serve/serve.env`, or none. With none, nothing is
given to Bunny and every story with a clip plays as grain-serve streams
it, so a deploy before Bunny is provisioned is safe. A server that signs
no pictures of spaces (with no DID or no index) streams none either: a
story with a clip is then its cover until Bunny plays it. A server that
checks no clips (no `ARACHNID_SHIELD_*`, or no `ffmpeg` on its `PATH`)
serves and gives none: every story with a clip is its cover.

| Variable | What |
| --- | --- |
| `BUNNY_STREAM_LIBRARY` | The stories' library's ID |
| `BUNNY_STREAM_KEY` | Its API key (Stream > library > API), which makes, uploads and deletes videos |
| `BUNNY_STREAM_CDN` | Its CDN, `https://vz-….b-cdn.net` |
| `BUNNY_STREAM_TOKEN_KEY` | Its pull zone's token authentication key |
| `BUNNY_STREAM_WEBHOOK_SECRET` | Its read-only API key, which signs its webhook |

`--bunny-stream-api` names another API than `https://video.bunnycdn.com`,
for tests.

## Provisioning

At Bunny, a Stream library for stories alone:

- Encoding: 360p and 720p; MP4 fallback on; keeping the original off
  (the PDS keeps it); MediaCage DRM off (it turns MP4 fallback off).
- Webhook URL `https://grain.social/bunny-stream/webhook`.
- Its pull zone: token authentication on, IP validation off; CORS headers
  for `m3u8`, `ts`, `m4s` and `mp4`, as hls.js fetches them from the
  page; "Block direct URL file access" off.

Elsewhere:

- Caddy (hetzner-infra, `stacks/grain`) sends `/bunny-stream/webhook` and
  `/story-clip/*` to grain-serve beside its other paths.
- imgproxy's `IMGPROXY_PRESETS` gains
  `story_overlay=rs:fit:1080:1920/q:90/ext:webp`.
- HUD's `HUD_MEDIA_ORIGINS` names the library's CDN and grain-serve's own
  origin (`https://grain.social`), for its CSP: HUD drops a clip's URL on
  any other.

## Not done

- No sweeper deletes a story's video once its day is over: the archive
  plays it while its record stands. Each costs Bunny storage until the
  story is deleted.
- A request for a clip with no copy yet waits for the clip whole before
  its first byte (the keeper has usually copied it as it was posted). A
  run's copies are its own: a rollout's new run makes again those it is
  asked for, a fetch each.
