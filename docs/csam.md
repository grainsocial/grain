# Checking images against known CSAM

grain-serve checks every new image it indexes, and, by a sweep it repeats
each day, every image it holds, those indexed before these checks began
and those backfill puts among them, against lists of known child sexual
abuse material (CSAM) and harmful-abusive material of children. It sends
a fingerprint of each image, a PDQ hash computed on Grain's servers, and
never the image. The code is `crates/grain-serve/src/csam` and
`crates/grain-serve/src/index/csam.rs`.

The list checked today is Project Arachnid's, through Arachnid Shield
(see "Arachnid Shield" below, which holds everything particular to that
service). The scan loop asks it from `csam/arachnid.rs`. Another service
would be a sibling file in `csam/` that the loop also calls. There is no
trait or registry of services.

## How it works

1. **What is hashed.** A photo (`social.grain.photo`), a story's picture,
   its clip's overlay and its clip (`social.grain.story`'s `media`,
   `video.overlay` and `video.file`) or an avatar
   (`social.grain.actor.profile`) that
   a live path puts new or changed in the index: the Jetstream,
   `refreshRecords`, or the read of a private account's space; and every
   one the index holds, by a sweep that goes through it again each day
   (below, "The sweep"), which finds what backfill puts, as backfill
   tells the scans nothing. grain-serve fetches the blob where it
   already reads blobs: `com.atproto.sync.getBlob` at the account's PDS,
   or, for a private account's picture, the space as Grain, a member. It
   hashes the image off the request path, two at a time. A blob hashed
   before is not fetched again: the record is noted as carrying it.
   `csam::Scanner::scan_bytes` takes an image's bytes, for what fetches
   its own.

   A story's clip is hashed as its frames, each a part of it in order:
   its first and about one a second after, decoded by ffmpeg (a build of
   H.264, HEVC, VP8 and VP9 alone, `deploy/ffmpeg.sh`) in a process held
   to 20 s, 30 s of CPU and 2 GB, from the copy grain-serve serves it
   from, and downscaled to 256 pixels on the longer side. Its hashes are
   sent at once rather than gathered, as the clip is neither served, nor
   given to Bunny Stream, nor named in its story's view until every one is
   answered with no match (`docs/video.md`, "Checked first"). A clip
   ffmpeg cannot read is refused: never served, nor read again. So is one
   longer than the policy's 20 seconds, as its record's `duration` is the
   author's word and the clip is served whole: more than 20 frames come
   of the 22 seconds read, and none of it is checked.
2. **The hash.** PDQ is computed with darwinium's `pdqhash`. The image is
   first decoded, turned as its EXIF says, and downsampled to 512 pixels
   a side at most, as `pdqhash` does. An image under 5 pixels a side is
   not hashed. `csam_scan` keeps each blob's hash by its CID, and
   `csam_subject` the records that carry it.
3. **Sending.** New hashes gather for two seconds, then go to the
   service, 100 to a request. Every ten minutes, hashes that are due go
   too: the sweep's, ones that failed before, and ones the service last
   answered for six days ago. A turn sends 20 requests at most, one at a
   time: new hashes first, then the sweep's, then those checked again. A
   hash the service leaves out of its answer is sent again a minute
   later, and the rest of its request are kept as answered, so it holds
   up no other; the log counts such hashes and names none.
4. **A match.** Any classification but "no known match", exact or near,
   holds each record carrying the image out of view at once. grain-serve
   files a child-safety report (`csae`) by its own DID, with
   `report.hold` set. Its reason names the service and what it said, as
   "Arachnid Shield: known CSAM, exact match", so a reviewer knows which
   service matched. While that report is open, every read leaves the
   record out (`unheld` in `index/schema.rs`): lists, a read by its URI,
   cards, and a held profile's name and avatar. Its image is purged from
   the CDN. A hold is not an admin's takedown. A person decides, through
   `grain admin reports`. Resolving the report labels the record `csae`.
   Dismissing it shows the record again. grain's MCP tools never see the
   report, as they never see a child-safety report. A record that comes
   later carrying an image that matched is held as it arrives, its
   report naming the service ("Arachnid Shield: an image that matched
   before"). A hash checked again that still matches holds nothing anew,
   so a person's decision stands.
5. **Failures.** A service may stop answering at any time. A failure or
   a 401 blocks nothing: indexing and posting go on, and the hashes
   wait. The log says so once, with the status and no credentials, until
   the service answers again. Hashes are sent again after a minute, then
   after twice as long each time it fails, up to an hour, each time as
   soon as that wait is over. A 429 is waited out for as long as the
   service says.
6. **Match data.** What a service said of an image (the classification,
   how it matched) is kept in the child-safety report alone. The index
   keeps only which service a blob matched (`csam_scan.matched_by`, its
   name; null for no match), to hold what comes to carry it and name the
   service in that report. The logs count holds and nothing more: no
   hash, no URI, no classification.

## The sweep

Images indexed before these checks began are checked too, and those
backfill puts later, by a sweep that reads the whole index: photos,
stories' pictures and avatars, then the pictures of private accounts'
spaces grain-serve holds. Every ten minutes it reads the next 1,000
records, in the order of their keys, and each image whose blob has no
hash yet is fetched and hashed as a new one is (above), each kept as
carried by its record. A record whose blob is hashed already is read
and passed over, which costs a read of the record and no fetch. Once
through every source, the sweep starts again from the first record a
day after that pass ended, so an account backfill finds is checked
within about a day and a half (the day's wait, then the pass's reading
up to it), and a blob that could not be fetched is tried again then.
It yields to new images: it reads no page while a new hash, or one of
its own, waits to be sent, so it never runs ahead of the service or of
what arrives, and it hashes nothing while a new image is being hashed.
Its hashes are sent after new ones and before those checked again. How
far it has come, each source by the key it read last and when it was
done, is kept in the index (`csam_sweep`), so a restart goes on from
there, and waits out the day as it would have. Each page logs how many
records it read, how many images it hashed and how many it could not
fetch; the last of a pass logs that it is through. Grain holds about
37,000 images (December 2026; see below), which a pass reads in about
six hours.

Stories' clips are swept in a pass of their own, apart from the images':
every story with a clip, public and in private accounts' spaces, the
newest first, so that those of the day, which play, go before those
archived. While that pass has a clip to read, each ten minutes reads a
page of them instead of images, whatever the images' pass is at, so a
pass of images begun before clips were checked reads them first too; it
keeps its own place (`csam_sweep`'s `clips`) and starts again with the
images' pass. A read of a story whose clip no check has passed yet
(`getStories`, `getStory`, `getArchive`, public or private) asks for that
clip to be checked at once, never waiting on it: each clip once in five
minutes, 64 asked for waiting at most, checked ahead of new images and
the sweep, so the next read, a couple of seconds after, names it. A
record told of, asked for or swept is checked within ten minutes or
given up and logged (`csam: not hashed`, `given up after 600 s`), and
the sweep waits ten minutes at most on what arrives, so nothing stuck
holds the rest.

## Why every six days

PDQ hashes are checked again because lists of known material grow
continually, and an image posted before its addition would otherwise
never be found. Pixeldrain, which runs the same check, rescans about
every six days. Grain does the same. A turn of 20 requests of 100 hashes
every ten minutes sends 288,000 hashes a day: enough to check up to 1.7
million images again every six days. That is capacity, not Grain's size:
in December 2026, Grain holds about 34,000 photos, 1,200 stories and
2,100 avatars, about 37,000 images, whose rechecks come to about 6,200
hashes a day, two percent of it, besides new images' own. Past 1.7
million, the cycle stretches, oldest first, and new images still go
first. Rescans that come up empty cost nothing further. A hash whose
blob no record carries any longer is dropped, not sent.

## Arachnid Shield

Arachnid Shield is the Canadian Centre for Child Protection's (C3P) API
over Project Arachnid's list. Its terms and its data protection
addendum, which Grain's owner signed, bind how this is built; a change
to this code keeps to them.

- **Only hashes.** Only PDQ hashes are sent, by `POST /v1/pdq`. Never
  `/v1/media` or `/v1/url`: C3P keeps what is submitted there
  irrevocably, and partner hotlines abroad may view it.
- **Credentials.** The service authenticates by HTTP Basic, as the API
  user C3P issued: `ARACHNID_SHIELD_USERNAME` and
  `ARACHNID_SHIELD_PASSWORD`, both or neither. With neither, nothing is
  hashed or sent. With one alone, grain-serve refuses to start. They
  are secrets: they live in `/etc/grain-serve/serve.env` on the host,
  never in the repository, and are never logged or shown.
  `--arachnid-url` names another Shield, as the tests' stand-in on
  loopback. C3P's Rust SDK is not used: it brings an older `reqwest`
  with OpenSSL, and the call is one POST.
- **Classifications.** Shield answers `csam`,
  `harmful-abusive-material`, C3P's `test`, or `no-known-match`, with
  `match_type` `exact` or `near` for a match. With no match,
  `match_type` and `near_match_details` are left out.
- **Match data.** Whether something matched and what it is may be used
  only to remove or filter content, seen only by those who need it, and
  kept no longer than needed: hence "Match data" above.
- **Suspension.** C3P may suspend access at any time. Nothing waits on
  Shield (see "Failures" above).
- **Limits.** Measured on 2026-12-12, with PDQ hashes of synthetic
  benign images only: requests of 10, 100, 500 and 1,000 hashes each
  answered 200 with every hash classified, in under 1.1 s. Every answer
  carries the IETF RateLimit headers,
  `RateLimit-Policy: "burst";q=10000;w=60;qu="x-frames"` and
  `RateLimit: "burst";r=<remaining>;t=<seconds to reset>`: 10,000 hashes
  a minute, counted by the hash, not the request. A request of 100 was
  proven; a turn sends 2,000 at most, and rescans a fiftieth of the
  limit. A 429 is waited out for the `RateLimit` header's `t`, or
  `Retry-After`, the longer if both are given, and then sending goes on.
- **Naming the service.** Public statements name Shield only in the
  sentence C3P approved, which `web/pages/child-safety.md` and
  `web/pages/privacy.md` carry:
  "Chad Miller (Grain Social) accesses Shield by Project Arachnid
  (https://projectarachnid.ca), a program of the Canadian Centre for
  Child Protection Inc., to facilitate the detection and removal of
  child sexual abuse material and harmful-abusive material of children
  and survivors of child sexual abuse on its services." Code and
  internal docs, this one among them, may name it factually.

## Tests

`crates/grain-serve/tests/csam/mod.rs` runs the scans against the
reference PDS and a stand-in Arachnid Shield on loopback: no match; an
exact match held and reported, and shown again once dismissed; a near
match of an avatar; a 401, a 500 and an answer missing a hash before
success; a hash left out of every answer, which holds up no other; a
failure sent again after its wait rather than the next tick; a 429
waited out for as long as its `RateLimit` header says; a hash listed
later caught when checked again; bytes from
elsewhere; images indexed before the checks began, swept; the sweep
waiting on a new image being hashed and its hashes sent after a new
one's; the sweep going on after a restart from where it stood; what
backfill puts after a pass, swept on the next pass and not before it is
due; nothing asked with the settings unset; and a story's clip, by its
frames (ffmpeg's test pattern in H.264, `tests/fixtures`): with no match
served and given to Bunny, its overlay checked too; one frame in the
middle matching, held and never served nor given; waiting while the
service is down, then served; a clip ffmpeg cannot read, refused at
once; clips posted before the checks began, swept before photos; and
one checked as soon as a read meets it, named by the next read.
`tests/private/csam.rs` covers a private account's picture, new and
swept, and its stories' clips: checked as they arrive, as a read asks,
and swept before photos; `tests/binary.rs` covers refusing to start with one setting
alone. PDQ is checked against a known hash of a fixed synthetic image
(`csam/pdq.rs`).
