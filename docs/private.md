# Private accounts

An account whose galleries, photos and stories only the followers it
approves see, built on permissioned spaces as proposal 0016 has them and
as the AT Protocol Spaces field guide (atproto.how, "the field guide"
below) sets out their practice. This is the design a `feature/private`
branch builds to: neither grain-serve nor the views serve it yet. It
reuses what conversations do (`docs/chat.md`) for one account and its
followers rather than two accounts.

## The space

A private account is a space of type `social.grain.actor.private`, keyed
`self`, whose authority is the account itself: it lives on the account's
own PDS, which is its space host, as a memberspace
(`com.atproto.memberspace.policy`) publishing its policy and its member
list (`publishPolicy`, `publishMembers`). Its members are:

- each follower the account approved, reading and writing;
- Grain's appview, `did:web:grain.social`, reading only, so that Grain can
  show it to those followers;
- Grain's moderation account (`GRAIN_MODERATION_DID`), writing only, for
  its `!takedown` labels ("Moderation" in `docs/chat.md`).

The account reads and writes as any authority does, with no entry of its
own. Its galleries, items, photos, their EXIF and its stories go in its
own repo in the space; a follower's favorites and comments on them go in
the follower's own repo in the same space.

It is not end-to-end encrypted. The members' PDSes and every reader the
member list names can read it (field guide 1.4). Grain says so where it
offers the setting.

Why so, of what the field guide offers:

- **A memberspace.** It is the guide's default for anything more than one
  person reads (8, "If you're building an app"). A managedspace, Grain its
  managing app, has the account's PDS ask Grain before every credential
  and every write it tracks, and refuse while Grain does not answer
  (`UpstreamFailure`, 8.4): the account would stop for every app while
  grain-serve is down. A memberspace's member list is the account's, at
  its PDS, and Grain is a reader it names, which it can take out.
- **The account its own authority.** Its PDS answers for the space and
  keeps its policy and members (1.2), so the account keeps them, and they
  move with it when it moves (10.2). A host of Grain's own, as group-host
  is for groups, would make every private account Grain's.
- **One space, keyed `self`.** Access is set for a space as a whole: a
  record can't be shown to only some of its members (1.6). A private
  account has one audience, its followers, so it has one space.
- **Members published.** Only the authority may call `listMembers` (8.3).
  Grain decides whom it shows the space to from the member records in the
  account's own repo in the space (`com.atproto.memberspace.member/<did>`),
  never from look-alikes in another's (8.5), as it does a conversation's.
  Followers see who else follows, as on Instagram.

## What stays public

Only what a private account posts while private goes in the space.
Everything else stays in its public repository: its profile, its follows
and blocks, its favorites and comments on public galleries, and the
galleries it posted while public.

Public atproto is for broad, verifiable distribution: records anyone can
read from the firehose, under signed commits that prove who wrote them.
Spaces are for records behind a boundary, read with a credential and
committed under digests only the reader who asked can check (1.1, 1.5).
Putting every account in a space, public ones in a `publicRead` space,
would make every reader a syncer holding a credential for each account,
renewed at least hourly, take the posts off Jetstream and away from
Bluesky's cross-posts and every other app, change every URI, and leave an
account whose PDS serves no spaces unable to post at all. A `publicRead`
space still needs a credential; it only needs no delegation token
(field guide 6, the table at its start): it is open to any app that reads
spaces, not public.

So:

- **Going private** affects only what is posted after. The galleries
  posted while public are on the firehose and copied elsewhere; moving
  them into the space would change their URIs, break others' favorites and
  comments on them, and take back nothing already copied. The setting says
  so.
- **Going public again** leaves what was posted while private in the
  space, for those still following. Grain never calls `updateSpace`: no
  view of Grain's opens the space to everyone or changes its policy, which
  the guide warns `manage=update` can do by accident (9.3).

## Saying an account is private

The policy record is readable only by members, so the account says it is
private in public too: `social.grain.actor.profile` takes an optional
`visibility`, knownValues `public` and `followers` (`public` where none is
set). It is what a signed-out page, another app, and a follower before
approval read to show "This account is private" and Request. grain-serve
treats an account as private only where its profile says `followers` and
it reads the account's space, with Grain a reader there; a profile that
says `followers` with no such space shows its public galleries as before,
and the setting offers to finish.

## Turning it on

Settings, Account, Private account, offered only where the account's PDS
serves spaces as `social.grain.server.getSpaceSupport` finds them. As the
account, through HUD, at its own PDS:

1. An `Action` whose `members` starts the space (`start: true`): HUD
   makes it if there is none (`com.atproto.space.createSpace`, the
   memberspace policy publishing policy and members, keyed `self`), then
   puts Grain's appview (`read`) and its moderation account (`write`) in
   it (`com.atproto.memberspace.putMembers`), and calls Grain's `refresh`
   with the space's URI, so grain-serve reads it at once. A space made
   before, as by an account private once already, is kept as it is, its
   followers with it.
2. The profile's `visibility` set to `followers`, as any profile edit is
   written.

Turning it off is the profile's `visibility` set to `public`; the space
and its members stay.

HUD's `members` (HUD 0.46.0, its pull
at://did:plc:bcgltzqazw5tb6k2g3ttenbj/dev.knotless.pull/3n426kzkoakjs) is
an `Action` managing the members of the account's own space of a type a
trusted view names: `put` (`[{ did, read, write }]`, with `start`) or
`remove` (`[did]`), drawn as a call the clients already press, so no kit
needs anything new. It calls `createSpace` (for `start`), `putMembers`
and `removeMembers`, and `deleteSpace` only of a space it made in that
same call whose members the PDS then refused; never `updateSpace`.
Sign-in asks `space:social.grain.actor.private` with `manage` `create`,
`update` and `delete` (the last for that rollback alone), under the
account's own authority.

## Following

A follow is the public `social.grain.graph.follow` record it always was.
Of a private account, it is a request until the account approves it: a
follow whose author the space's member list does not name, and the
account has not denied.

- **Approve**, in the account's Follow requests: `members` `put`, the
  follower reading and writing. Their follow then counts.
- **Deny**: a row of `follow_denied` (the account, the follower, when),
  kept by grain-serve, not as a record, as `chat_left` is: the follow
  record is the follower's, and nothing at the PDS changes. It leaves
  Follow requests and is not asked again until the follower follows anew.
  It joins what the appview cannot rebuild (AGENTS.md).
- **Remove follower**, from the account's followers: `members` `remove`,
  and a `follow_denied` row.
- **Unfollow**: the follower deletes their follow. Only the authority can
  take a member out (8.3), so the member list still names them; Grain
  shows the space only to members whose follow stands, so they see nothing
  in Grain at once, and the account's followers list them under "No longer
  follows you", with Remove. Until removed, another app that reads spaces
  could still show them the space.
- **Block**: as for an unfollow. A block hides everything both ways in
  Grain at once, and the account's blocks offer Remove follower where the
  blocked account is still a member.

The follow button of a private account reads Request, Requested once
followed, and Following once approved.

## Writing

Compose writes a gallery, its items, photos and EXIF, and a story, into
the account's repo in the space when the account is private: its writes'
`space` is `{ type: "social.grain.actor.private", at: <the account's DID
where private, else nothing> }`, and HUD writes to the public repository
where `at` holds nothing (HUD's "Writes into a space"), so one composer
serves both.

A follower's favorite of a private gallery, or comment on it, is written
into the follower's repo in the gallery's space, `at` the gallery's
author, as a member of a group's pool writes there: in the public repo it
would name a private gallery to the network, as `social.grain.group.pool`
says of its own. A follower whose PDS serves no spaces sees the account's
galleries but can't favorite or comment, as with group pools.

`social.grain.authFull` grows by:

- `space:social.grain.actor.private`, the account's own, writing
  `social.grain.gallery`, `social.grain.gallery.item`,
  `social.grain.photo`, `social.grain.photo.exif` and
  `social.grain.story`, with `manage` `create`, `update` and `delete`;
- the same type with `authority` `*`, writing `social.grain.favorite` and
  `social.grain.comment`. Followers need no `read`: Grain reads for them
  (9.2).

## Grain as a reader

As for a conversation (`docs/chat.md`, "Grain as a reader"): grain-serve is
a member under its own DID, signs its own delegation token for the space
(`aud` the account's `#atproto_pds`), buys a credential with
`com.atproto.space.authorizeSpaceSync`, registering its notify endpoint,
then lists the writers and reads each at their own PDS. The credential is
bought again before it lapses. It is the space reader `spaces/sync.rs`
holds for groups and conversations; notices go to a reader of this type
beside `chat::sync` and `groups::notify`.

Since followers read through Grain and never hold a credential of their
own, taking one out is seen in Grain at once: Grain reads the member list
again on every `refresh` the views call after `members`, and on every
notice. Another app a follower reads the space with keeps reading until
its credential lapses (an hour at most, field guide 6).

## What Grain shows of it

A credential reads the whole space, so what Grain shows, and to whom, is
Grain's to decide (field guide 10, "Access control in applications"):

- Who sees it: the account, and each member with `read` whose follow of
  the account stands, that neither blocks the other and the account has
  not denied.
- Whose records count: the account's galleries, items, photos, EXIF and
  stories; members' favorites and comments, where they have `write`, and
  of records in this space. A repo the writer set lists that is neither
  is left out. After the published policy changes, the writer set is read
  again (11.2).
- An account deactivated, suspended or taken down, as Jetstream's account
  events say, has its space hidden; a follower so, their favorites and
  comments.
- `!takedown` labels in the account's repo in the space, or in Grain's
  moderation account's, and what Grain's admins took down (a row of
  `takedown`, or a table of its own as `chat_takedown` is for messages),
  hide their subject, as for conversations.

The space's records are kept apart from the public tables, as a group's
pool is (`pool_record`): search, explore, For You, cameras, locations,
places, the sitemap and Open Graph images never read them, so nothing
there can show them. Where they are read:

- the account's profile (its private galleries beside its public ones,
  each wearing HUD's `space` badge, a lock);
- the gallery page and its photos, favorites and comments;
- the Following timeline, merged and paged with the public galleries as a
  group's pool is in the feed;
- stories;
- notifications and push of favorites and comments to the account;
- the account's log (`social.grain.getLog`, `docs/log.md`).

Signed out, a private account's profile shows its public galleries and
"This account is private". Signed-out pages are cached at the edge 30
seconds, and an account's never, so a space's records never reach a cache.
Its pictures are served from short-lived signed URLs, as a pool's are
(`cdn.space_url`, `groups/image.rs`): a private record's blobs never get a
CDN URL anyone can share.

## Keeping a copy

As for a conversation (`docs/chat.md`, "Keeping a copy"), the field
guide's checklist (11.4) held: nothing dropped on a notice alone;
`#repoRemoved` confirmed with `listWriters`; `#spaceDeleted` confirmed by
authorizing again, the copy deleted only on `SpaceDeleted`;
`UpstreamFailure` tried again, never taken as a refusal; refused any other
way, as once the account takes Grain off its member list, the space stops
showing at once and is deleted once the refusals have lasted 72 hours; an
account moving PDS (an `#identity` event) authorized again at its new
host and every repo read anew (10.2.5).

## Deleting

Deleting an account's data (`getAccountDeletionPlan`) plans `applyWrites`
deletes in its public repository, a shape with no room for a space, so its
records in its private space need a plan of their own, as a pool's have
(`getPoolDeletionPlan`): its own space's records, and its favorites and
comments in others'. Deleting the space itself (`deleteSpace`) is not
offered: HUD's `members` deletes only a space it made a moment before
whose members were refused, and the account's records in a space stay
its own to delete.

## Old and other clients

grain.social's minimum builds (`web/static/app-version.json`) are the
native shells', which draw the web, so no build of Grain's that would post
a private account's gallery publicly still runs. Another app writing
`social.grain.gallery` writes where it writes: a private account posting
from one posts publicly, and the setting says so.

## What was confirmed

A spike against the reference PDS (`@atproto/pds` 0.6.1, through
dev-env 0.7.29), on 2026-12-07, in the `spaces` test binary: the space
made keyed `self`, made again refused `SpaceAlreadyExists` with its
members kept; a follower's favorite and comment written from their own
repo into it, their `subject` the gallery's `at:space/` URI, the favorite
validated as `at-uri` (`@atproto/syntax` 0.8.0 takes `at:space/` there,
and so does HUD's `atproto` crate; the PDS ships no schema of a comment
to hold one to); a write by an account the member list does not
name accepted, and left out of the writer set; grain-serve reading the
member list, the writers and every repo's records as a member; a member
taken out leaving the writer set. `removeMembers` asks `manage=update`
(`assertSpaceAuthority` in the PDS's handler).

## Before this reaches main

- Delegation tokens grain-serve signs as a member with no PDS (field guide
  6.9) are what conversations rest on too; `docs/chat.md` has what is to
  confirm with the spec's authors.
- grain takes HUD's `members` (landed for 0.46.0) with `just hud-version`.
- Ship behind a feature flag (`flags.rs`), the setting gated on it.

## Not yet

Moving galleries posted while public into the space; per-gallery
audiences (a public account's followers are anyone, and only the
account's PDS, as the account, can add each to a member list); deleting
the space; push of a private account's new galleries to its followers.
