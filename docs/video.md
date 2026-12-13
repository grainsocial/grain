# Video stories

A story can be a clip: `social.grain.story`'s `video` holds the clean clip
(`file`, MP4 or WebM, recorded in the camera, 15 seconds at most in the
composer), its text and stickers alone on a transparent image
(`overlay`), its length (`duration`, in milliseconds) and whether it is
silent (`muted`). `media` stays a picture, the cover: the frame shown
before the clip plays, its text and stickers drawn in, which old clients
and other apps show as a still story. The clip lives on its author's PDS,
as any blob; grain-serve gives Bunny Stream a copy to transcode for HLS,
and `storyView.video` (`#videoView`) names it once Bunny says it plays.
No Bunny URL or ID is ever in a record.

## What grain-serve does

`crates/grain-serve/src/video.rs`, and `src/index/video.rs` for what the
index keeps:

- A story a live path puts new or changed (Jetstream, `refreshRecords`,
  or a read of a private account's space), with a clip within the policy
  (20 seconds and 30 MB at most, as its record says) and still in its day,
  is given to Bunny: grain-serve fetches the clip itself, from the
  author's PDS (`com.atproto.sync.getBlob`) or, for a private account's
  story, from its space as grain-serve, a member, reads it
  (`com.atproto.space.getBlob`), makes a video in the stories' library
  titled with the story's URI, and uploads the bytes. Either way it reads
  no more than 30 MB of the clip, whatever its record says: past that it
  stops reading, and gives nothing. Backfill gives nothing. A clip past
  the policy is not given: the story is its cover.
- Bunny calls `POST /bunny-stream/webhook` as the video's status changes,
  signed with the library's read-only API key (HMAC-SHA256 of the body,
  lowercase hex, `X-BunnyStream-Signature`, v1). What it says is kept by
  its `Timestamp`, so a call again (Bunny tries again for about four hours
  until answered 2xx) or one out of order changes nothing. The first
  status 3 (finished) or 4 (a resolution finished) makes the clip play;
  5 (failed) is kept and the story stays its cover. On 3, grain-serve
  asks Bunny which MP4s it made and how long the clip is: told on a
  queue of 1,000, it answers 503 while the queue is full, for Bunny to
  call again, rather than drop it.
- `storyView.video`, once it plays: `playlist` (HLS) and `file` (the MP4
  up to 720p) on the library's CDN, each signed with Bunny's token
  authentication, a directory token for the video's own path written in
  the path (`/bcdn_token=…&token_path=…&expires=…/<guid>/playlist.m3u8`),
  so the playlist's segments pass with it, good to the end of the next
  hour; `overlay` through grain's own CDN at the `story_overlay` preset
  (WebP, alpha kept), or, for a private account's story, at a URL
  grain-serve signs and draws from the space; `duration` and `muted`. A
  private account's story is named so only to those its space shows to.
- A story deleted (live or found gone by backfill), an account deleted
  or taken down, a story taken down, or a private account's story, records
  or space taken down or forgotten, has its videos deleted at Bunny,
  beside the CDN's purge; so has a video given in place of another, or
  one whose upload failed. Putting a takedown back gives nothing to Bunny
  again: the story is its cover.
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

`story_video` is the index's table of what Bunny holds, and
`video_delete` of what is to be deleted there: neither rebuilt by
backfill (AGENTS.md, "What the appview cannot rebuild").

## Settings

All five in `/etc/grain-serve/serve.env`, or none. With none, nothing is
given to Bunny and every story with a clip is its cover, so a deploy
before Bunny is provisioned is safe.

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

- Caddy (hetzner-infra, `stacks/grain`) sends `/bunny-stream/webhook` to
  grain-serve beside its other paths.
- imgproxy's `IMGPROXY_PRESETS` gains
  `story_overlay=rs:fit:1080:1920/q:90/ext:webp`.
- HUD's `HUD_MEDIA_ORIGINS` names the library's CDN, for its CSP.

## Not done

- No sweeper deletes a story's video once its day is over: the archive
  plays it while its record stands. Each costs Bunny storage until the
  story is deleted.
- Frames are not classified: moderation sees the cover, as for a photo
  story.
- A clip given to Bunny is never checked against its CID; it is read from
  the author's PDS or space as any blob grain-serve reads.
