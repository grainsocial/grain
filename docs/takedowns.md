# Takedowns from hosts and from labelers

What grain-serve learns when an account, a record or a blob it shows is
taken down somewhere other than Grain (by the account's host, a relay,
or a moderation service whose labels an operator chose to follow), what
it does then, and what it cannot learn. Grain's own moderation
(`crates/grain-serve/src/moderation.rs`) is apart from this and always
has the last word.

The CDN matters here: Bunny keeps an image a year
(`crates/grain-serve/src/edge.rs`), so an image its host no longer serves
keeps being served from Grain's CDN unless grain-serve purges it.

## What can be observed

| What happens | What is said, and where | What grain-serve does |
| --- | --- | --- |
| An account is taken down, suspended or deactivated at its host, or taken down at a relay | `#account` on the firehose, `active: false` and `status: takendown \| suspended \| deactivated`, which Jetstream passes on as an `account` event; `com.atproto.sync.getRepoStatus` says the same, and `getRepo`/`getBlob` refuse the account (`RepoTakendown`, `RepoDeactivated`) | Hidden from every read (`repo.host_status`); a takedown or suspension also purges its images from the CDN. Shown again, and read whole, when its host says it is active. Never deleted. |
| An account is deleted at its host | `#account`, `status: deleted` | Its host is asked (`getRepoStatus`) and, if it says so, the account is forgotten (`accounts.rs`). Unchanged here. |
| A record is taken down at its host (`com.atproto.admin.updateSubjectStatus`) | Nothing on the firehose: the record stays in the repo. `getRecord` answers `RecordNotFound`, `listRecords` leaves it out, but `sync.getRecord` and `getRepo` still serve it. | Nothing: there is nothing pushed to hear, and asking `getRecord` of every record Grain holds is not bounded. Covered when a labeler Grain follows labels it (below). |
| A blob is taken down at its host | Nothing on the firehose. `getBlob` answers `Blob not found`; the blob is quarantined. | Nothing, as for a record. Covered when the record that holds it is labeled. |
| A moderation service (Ozone) takes a record down, of any collection | A `!takedown` label on the record's URI (with its CID) on its public label stream, negated when reversed; the takedown is also pushed to the PDSes it moderates, blob CIDs with it | If Grain follows that labeler: hidden from every read, its images purged from the CDN; shown again when negated. |
| A moderation service takes an account down or suspends it | `!takedown` (or `!suspend`, with `exp` when it lapses) on the account's DID, negated when reversed | If followed: hidden from every read and its images purged; shown again when negated or lapsed. |
| A moderation service hides something from everyone | `!hide` on it | If followed: hidden as Grain's own `!hide` hides. |
| Automated CSAM matching (as Bluesky's automod does) | indigo's abyss blob rule runs on every record with an image, grain's photos among them, and calls `TakedownRecord()`, `TakedownBlob(cid)` and files a report; that is an Ozone takedown of the record with the blob's CID, so the `!takedown` label above | If that labeler is followed: as any record takedown, hidden and purged. |
| A moderation service labels a record adult content or nudity | `porn`, `sexual` or `nudity` on it | If followed: the viewer's content filters decide it, as they do Grain's own label of it (left out of feeds and lists where they hide it). |
| Any other label (`spam`, `!warn`, ...) | The labeler's stream | Left unless an operator names the value for that labeler. |

## Evidence

The code these rest on, at the commits read:

- **PDS** (`bluesky-social/atproto` at `fec4a5d4f604`, `packages/pds/src`):
  `api/com/atproto/admin/updateSubjectStatus.ts` sets a record's or a
  blob's `takedownRef` (`actor-store/record/transactor.ts`
  `updateRecordTakedownStatus`, `actor-store/blob/transactor.ts`
  `updateBlobTakedownStatus`, which quarantines the blob) and sequences
  nothing for either; only an account's takedown is sequenced
  (`account-manager/account-manager.ts` `takedownAccount`, then
  `sequenceAccountStatus`). `api/com/atproto/repo/getRecord.ts` answers
  `RecordNotFound` for a record with a `takedownRef`;
  `actor-store/record/reader.ts` leaves them out of `listRecords`;
  `api/com/atproto/sync/getRecord.ts` and `getRepo.ts` do not look at it.
  `actor-store/blob/reader.ts` `getBlobMetadata` refuses a blob with a
  `takedownRef` (`Blob not found`). `api/com/atproto/sync/util.ts`
  `assertRepoAvailability` refuses a taken-down or deactivated account to
  `getBlob`, `getRepo` and `getRepoStatus` asked by others.
- **Relay** (`bluesky-social/indigo` at `ef4180c2d8e1`): `cmd/relay`
  emits `#account` with `status: takendown` for a relay-level takedown
  (`relay/account.go` `UpdateAccountLocalStatus`).
- **Jetstream** (`bluesky-social/jetstream` at `d895b9d47f8a`):
  `event.go` `Account{Active, Status}`, `Status` the inactive reason
  (`deleted`, `suspended`, `takendown`, ...) when `Active` is false.
- **Automod** (indigo `automod`): `visual/abyss_rule.go` calls
  `TakedownRecord()` and `TakedownBlob(cid)` on a match and reports it as
  `ReportReasonChildSafetyCSAM`; `engine/ruleset.go` runs blob rules on
  every record's blobs (`fetchAndProcessBlobs`, no collection filter);
  `engine/persist.go` emits the takedown to Ozone as a
  `ModEventTakedown` of the record with `SubjectBlobCids`.
- **Ozone** (`packages/ozone/src`): `mod-service/index.ts`
  `takedownRecord` creates a `!takedown` label on the record's URI and
  CID and pushes the blob takedowns to the PDS; `takedownRepo` creates
  `!takedown` (or `!suspend`) on the DID; the reversals negate them.
  `api/label/subscribeLabels.ts` and `queryLabels.ts` publish every label
  with no filter of value or collection. `mod.bsky.app` has wildcard
  `queryLabels` turned off ("Support for wildcard label queries is
  temporarily disabled"), so only its stream says what it labels.
- **A labeler's stream in practice**: Bluesky's moderation service
  (`did:plc:ar7c4by46qjdydhdevvrndac`, `wss://mod.bsky.app`), sampled
  2026-12-12. At its tip, about half a label a second (seq
  48,088,008); read from cursor 0 it replays from seq 1, at about 1,600
  labels a second. Its last 1,568,318 labels (seq 46,500,001 to
  48,088,857, 2026-11-23 to 2026-12-12) were: `porn` 745,916,
  `!takedown` 367,217 (190,106 on accounts, 176,912 on
  `app.bsky.feed.*`, 135 on `app.bsky.actor.*`, 64 on `app.bsky.graph.*`)
  and 8,402 negated, `sexual` 218,114, `spam` 182,056, `!suspend` 244
  and 1,073 negated, `!hide` 225 (34 on accounts), and the rest. 12,352
  labeled other apps' records (`site.standard.document`,
  `is.currents.feed.*`, `so.sprk.feed.*`, `place.wisp.subfs` and more),
  all of them `porn`, `sexual` and the like, none `!takedown`; none
  labeled a `social.grain.*` record. So Bluesky's moderation does label
  other apps' records, and its code takes them down by label as it does
  its own, but no takedown of one, Grain's or another app's, was seen in
  those three weeks: what grain will hear of most is accounts.

## Following labelers

`crates/grain-serve/src/labeler.rs` follows each labeler `--labelers`
names (`GRAIN_LABELERS` in deploy; none unless set): DIDs separated by
commas, each optionally followed by `=` and the values Grain takes of it
joined by `+`, as `did:plc:example=!takedown+!hide`. A labeler that names
no values is taken for `!takedown`, `!suspend`, `!hide`, `porn`, `sexual`
and `nudity`. Bluesky's
moderation service, `did:plc:ar7c4by46qjdydhdevvrndac`, is one an operator
may add; none is followed by default.

Each labeler's stream is read at the `#atproto_labeler` endpoint its DID
document names, each label checked against the document's
`#atproto_label` key (the document read again once where one does not
check, as after a rotation). Each keeps its own cursor in the index
(`stream_cursor`, `labels:<did>`). A labeler followed for the first time
is read from its live tip, so what it said before is not heard: no
history is replayed. To read one from its start deliberately, stop
grain-serve and set its cursor to 0 in the index
(`INSERT OR REPLACE INTO stream_cursor VALUES ('labels:<did>', 0)`); it
replays from there (a large labeler holds tens of millions of labels).

Only the values a labeler is followed for, on a `social.grain.*` record or
an account the index tracks, are kept (`network_label`, the latest word
on each subject and value by each source, with its `src`). A value hides
what it is on as Grain's own label of that value does; on an account,
`!takedown`, `!suspend` and `!hide` each leave it out wherever it would
be shown, its profile too. `porn`, `sexual` and `nudity` hide nothing by
themselves: each viewer's content filters decide them, as they decide
Grain's own (`read::moderation::unfiltered`). Reads leave out
what one stands on (`schema::honoured`), as they leave out what a Grain
admin took down; one that comes to hide its subject has the CDN purge its
images. A negation, or an `exp` passed, shows it again. One labeler's
negation undoes only its own label: another's standing label still
hides.

A Grain admin's decision wins. Putting a subject back
(`updateSubjectStatus` with `applied: false`, a `!takedown` negated in
`label`) after a labeler's label shows it despite that label, and no
labeler's negation lifts a takedown of Grain's. `getReviewSubject` lists
each labeler's standing labels after Grain's, each by its `src`.

## What is not handled

- A record or blob taken down at a host by that host alone, with no
  label from a labeler Grain follows: no signal is pushed, and polling
  `getRecord`/`getBlob` for everything Grain holds is not bounded.
- What a labeler said before Grain followed it, and what it said of an
  account before the index tracked it.
- Anything said while grain-serve was not following: Jetstream's cursor
  lost past its retention loses `#account` events (backfill does not ask
  `getRepoStatus`); a labeler's stream keeps its history, so its cursor
  is resumed.
