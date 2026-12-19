# Private accounts

An account whose galleries, photos and stories only the followers it
approves see, built on permissioned spaces as proposal 0016 has them and
as the AT Protocol Spaces field guide (atproto.how, "the field guide"
below) sets out their practice. This is the design a `feature/private`
branch builds to: grain-serve reads the spaces and answers follow
requests ("What grain-serve keeps"); what it shows of them, and the
views, follow. It reuses what conversations do (`docs/chat.md`) for one
account and its followers rather than two accounts.

## The space

A private account is a space of type `social.grain.actor.private`, keyed
`self`, whose authority is the account itself: it lives on the account's
own PDS, which is its space host, as a memberspace
(`com.atproto.memberspace.policy`) publishing its policy and its member
list (`publishPolicy`, `publishMembers`). Its members are:

- each follower the account kept as it went private or approved since,
  reading and writing;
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
serves spaces as `social.grain.server.getSpaceSupport` finds them. Make
account private is one `Action`, one press and one confirm, starting the
app file's `goPrivate` job, which HUD runs in the background as the
account, at its own PDS, with the session it signed in with, until it is
done: a deploy or a lost connection resumes it where it stopped. Its
steps, in turn:

1. Its `members` starts the space (`start: true`): HUD makes it if there
   is none (`com.atproto.space.createSpace`, the memberspace policy
   publishing policy and members, keyed `self`), then puts Grain's
   appview (`read`) and Grain's moderation account (`write`, not reading)
   in it (`com.atproto.memberspace.putMembers`), and calls
   Grain's `refresh` with the space's URI, so grain-serve reads it at
   once. The moderation account differs by deployment (production's
   `GRAIN_MODERATION_DID`, a test world's own), so the job cannot write it
   as a literal DID: the step's `from` pages `getSpaceSupport` and takes
   each of its `moderators`, Grain's moderation account where one is
   configured and none where none is. A space made before, as by an
   account private once already, is kept as it is, its followers with it.
2. Its next `members` keeps the account's followers, as on Instagram: it
   pages `social.grain.graph.getFollowersToKeep` (the followers the
   member list does not name, shown, neither blocking the other, and not
   denied or removed since they followed, by DID), and puts each page in
   reading and writing, a `putMembers` of 100 at a time. Those who
   followed while the account was public, after it was private once, are
   put in beside those kept then. However many followers, the job takes
   one call a hundred, and no screen holds the list.
3. Its `update` sets the profile's `visibility` to `followers`, the rest
   of the profile kept as stored (`createdAt` too, or now where it has
   none), last, so that no follower kept sees Requested while it runs.

While the job is queued, running or waiting out a refusal for now,
Private account says "Keeping your followers… n" under Make account
private, `n` the members it has put (`{"$job": "goPrivate.done"}`), read
from `{"$job": "goPrivate.status"}` through a `$pick`; HUD asks the screen
again every two seconds while it is, so the count climbs and the screen
turns to "Your account is private" once the profile is written. Where a
step was refused for good the job is `failed`, and it says "Couldn't
finish making your account private. Press Make account private to try
again.": the profile is still public, so Make account private is still
there, and pressing it resumes the job from where it stopped. Done or
cancelled, it says nothing. Make account private's confirm says the
account's followers stay, new followers will need its approval, and what
it already posted stays public.

Make account public is an `Action` with the `update` alone, setting
`visibility` to `public`, and `cancel: goPrivate`, which stops a
`goPrivate` still running; the space and its members stay.

Settings knows where it stands from the profile's `visibility` and from
`social.grain.server.getSpaceSupport`, which names the viewer's own space
as `private` (its `at:space/` URI) once grain-serve reads it with its
member list published and its PDS not refusing Grain, whatever the profile
or the flag says, and Grain's moderation account as `moderation` and as
`moderators`, a list of `{ did }` of at most one, empty where none is
configured, for the job's first step to page.
Privacy's Private account row is offered only where it says `supported`;
its screen says, after Instagram's Account privacy, who sees what while
public and while private (in feeds, tags and places too) and what anyone
still sees, and, muted, that private covers what is posted on Grain and
isn't end-to-end encrypted; and offers Follow requests and Followers once
`private` is there. Make account public's confirm says that what was
shared while private stays with the account's followers.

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

HUD's `update` beside `members` (its pull
at://did:plc:bcgltzqazw5tb6k2g3ttenbj/dev.knotless.pull/3n46hdigd5s6o,
since 0.46.0) lets an `Action` write one record of the account's own,
`{ collection, update, record }` as a Compose's update, each field literal,
bound or `{"$stored": …}`, swapped on the CID HUD read it at. With
`members` too, HUD names the members first, then writes the record.

## Following

A follow is the public `social.grain.graph.follow` record it always was.
Of a private account, it is a request until the account approves it: a
follow whose author the space's member list does not name, and the
account has not denied.

A follow of a private account counts once approved alone, as on
Instagram (`counts` in `index/private.rs`): a request, or one denied or
removed, is in neither the account's followers nor whom its author
follows, their lists or their counts (`getProfile`, `getFollowers`,
`getFollowing`, `getKnownFollowers`, suggestions and Wrapped), and the
account's follow of its author is no "Follows you" (`viewer.followedBy`).

- **Approve**, in the account's Follow requests: `members` `put`, the
  follower reading and writing. Their follow then counts.
- **Deny**: a row of `follow_denied` (the account, the follower, when),
  kept by grain-serve, not as a record, as `chat_left` is: the follow
  record is the follower's, and nothing at the PDS changes. It leaves
  Follow requests and is not asked again until the follower follows anew:
  a follow made after the denial, by the earlier of the `createdAt` its
  record says and when Grain first held it, so that no clock set back or
  ahead outlasts one. Denying asks that the account be private, and that
  the follower follow it and be no member (`NotRequested` otherwise). It
  joins what the appview cannot rebuild (AGENTS.md).
- **Remove follower**, from the account's followers: HUD's `members`
  `remove`, then `refresh`, and nothing else. grain-serve, reading the
  member list without someone it named reading before, keeps a
  `follow_denied` row for them, so that their follow, which still stands,
  does not come back as a request. In `getFollowers` of the viewer's own
  followers, while private, each carries `approved`, the member list
  naming them reading, as all it lists are, and Remove is offered on
  them.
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
followed, and Following once approved: `getProfile`'s `viewer.following`
is the follow either way, and `viewer.followRequested` says it is a
request, a follow standing that the space would not show its author
(below).

A request notifies the account as `follow-request` ("asked to follow
you"), in place of `follow`, and is pushed as a follow is. Approving it
notifies no one: the request's notification reads as the plain `follow`
from then on, and the follower learns of it as their follow button turns
to Following. A denied request is left out of the account's
notifications. A public account's follows notify as they always did.

## Notifications

A favorite or comment in the space, of a gallery, story or comment there,
notifies the author of what it is of by the reasons a public one would
(`gallery-favorite`, `gallery-comment`, `reply`, ...), its `uri` and
`galleryUri` or `storyUri` their `at:space/` URIs, the gallery drawn as
the viewer sees it there (`crate::read::notification`). Only while the
account is private and the space shows to both its recipient and its
author: a follower blocked, removed, gone from their host or no longer
following has their favorites and comments notify no more, at once. They
sort by when they say they were made, the index keeping no time it first
held them, as the space's other reads do. A read of the space that keeps
one new to the index logs it (`docs/log.md`) and pushes it, if made
within the hour, once; one read again, as every hour, is neither.
Mentions in comments there are not read.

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
- the same type with `authority` `*`, writing `social.grain.favorite`,
  `social.grain.comment`, and the account's own collections too
  (`social.grain.gallery`, `.gallery.item`, `social.grain.photo`,
  `.photo.exif`, `social.grain.story`): HUD asks every space write a view
  makes as `space:<type>?authority=*&collection=…` (HUD's sign-in.md), so
  only a set granting that covers what Compose writes into the account's
  own space. Followers need no `read`: Grain reads for them (9.2).

Every write path of the views follows it: New gallery (a composer of its
own while private, its Post to "Your followers" or a group with a pool;
public groups take public galleries), Add to your story, Edit gallery,
and a gallery's Favorite, Comment and replies, a comment's Favorite and
a story's Favorite, each with `space` `{ type, at }` where `at` reads the
account's space or nothing. A gallery's `space` names a group's pool too,
so the gallery's own writes read `{"$unless": [inGroup, space]}`; comment
and story views, and `getThread` of a subject in a space, carry `space`
only for a private account's. Wrapped's Add slide to story, which
uploads its picture into the public repository, is not offered while
private. A private gallery or story offers no Share: its page opens for
the account and its approved followers alone, and HUD drew a Link whose
`share` pointed at the private route as an error; the public Share is
gated off by `space` (and, for a gallery, kept where it is a group's
pool's, `inGroup`). A composer's given space value is
`{"$first": [..., null]}`, since a given value that reads nothing leaves
its Compose undrawn.

The e2e check's flow (`harness/e2e/flows.spec.mjs`, "a private
account, …") runs all of it in the production-like world: gina, the one
account HUD has `privateAccounts` on for (its flags written before it
starts, `harness/e2e/setup.mjs`), hank her follower and ivy an outsider,
the space's pictures served from grain-serve's own https front
(`--group-pictures`). grain-serve there names no HUD, so its own gate
holds everything on; HUD's gates the views.

## Grain as a reader

As for a conversation (`docs/chat.md`, "Grain as a reader"): grain-serve is
a member under its own DID, signs its own delegation token for the space
(`aud` the account's `#atproto_pds`), buys a credential with
`com.atproto.space.authorizeSpaceSync`, registering its notify endpoint,
then lists the writers and reads each at their own PDS. The credential is
bought again before it lapses. It is the reader conversations have,
`spaces::member`, given the space type's collections, and its copy is
kept by `private::sync` as `chat::sync` keeps a conversation's, the parts
they share in `spaces::sync`; notices go to it by the space's type,
beside `chat::sync` and `groups::notify`.

Since followers read through Grain and never hold a credential of their
own, taking one out is seen in Grain at once: Grain reads the member list
again on every `refresh` the views call after `members` (HUD's `members`
names the space's own URI, `at:space/<did>/social.grain.actor.private/self`,
which reads the space as below; a member's record there reads that
member's repo), and on every notice. Another app a follower reads the
space with keeps reading until its credential lapses (an hour at most,
field guide 6).

A read costs what changed since the one before, as the sync log of the
spaces design has it (`private::sync::read`): with the credential it
buys anew, it lists the writer set's entries moved since the space's
revision it last read every repo to (`listWriters` from that revision),
and, none having moved, that call is all it reads, the hourly read of
every space included. The member list is published as records in the
account's own repo there, so where that repo moved, Grain reads its
writes since the revision it read the list to (`listRepoOps`, under the
set hash it kept, the commit vouched for by the PDS's MAC) and applies
each member put or taken off alone (`index::private::change_private`):
one approval, one removal, whatever the list's length, logged to that
member and the account (and to everyone it shows to where a member's
favorites and comments stopped counting). The labels are read again only
where the account's or Grain's moderation account's repo moved, or a
label read lapses; the repos, only those listed as moved. The list is
read whole, from the repo as its PDS vouches for it (`getRepo`, keeping
its revision and set hash), else as listed, where Grain holds no
revision to read on from (a space new to it, refused, moved to another
PDS, or its account's identity changed), where those writes cannot be
read or do not come to the commit the PDS vouches for, or where they
name Grain itself, as when the list is published or withdrawn.

## What Grain shows of it

A credential reads the whole space, so what Grain shows, and to whom, is
Grain's to decide (field guide 10, "Access control in applications"):

- Who sees it: the account, and each member with `read` whose follow of
  the account stands, that neither blocks the other and the account has
  not denied since that follow (`index::private::sees`, every read of
  the space's records gated on it, beside the record's own
  `index::private::shown`). Unfollowing, a block, a denial and being taken
  off the member list each hide it at once.
- Whose records count: the account's galleries, items, photos, EXIF and
  stories; members' favorites and comments, where they have `write`, and
  of records in this space. A repo the writer set lists that is neither
  is left out. After the published policy changes, the writer set is read
  again (11.2).
- An account deactivated, suspended or taken down, as Jetstream's account
  events say, has its space hidden; a follower so, their favorites and
  comments.
- `!takedown` labels in the account's repo in the space, or in Grain's
  moderation account's, and what Grain's admins took down there
  (`private_takedown`, as `chat_takedown` is for messages: a record, an
  account's records there, or the space whole), hide their subject, as for
  conversations. Every read of a space's records holds to one gate,
  `index::private::shown`, so a takedown or a label hides a record from
  each at once.

The space's records are kept apart from the public tables, as a group's
pool is (`pool_record`), and read only through the gate above, per
viewer. A record of the space is named by its `at:space/` URI everywhere
Grain names it
(`at:space/<account>/social.grain.actor.private/self/<author>/<collection>/<rkey>`),
as the favorites and comments of it name it, and a gallery's view says
its `space`, as a pool's does. Where they are read
(`crates/grain-serve/src/read/private.rs`):

- the account's profile: `getProfile` says `visibility: followers` of an
  account that is private, to anyone, and counts its private galleries
  in `galleryCount` to anyone, as Instagram counts a private account's
  posts; its galleries (the actor
  feed) are its public ones and, to those who see the space, its
  private ones, newest first, paged by one cursor, wearing no badge (the
  lock by the account's name says it is private);
- the gallery page (`getGallery` of its `at:space/` URI, refused
  `NotFound` to anyone else), its photos, who favorited it
  (`getFavorites`) and its comments (`comment.getThread`), the viewer's
  own favorite of it its `viewer.fav`;
- every feed: each shows the viewer everything they may see. Of each
  private account whose space the viewer sees and that they did not mute,
  the galleries a feed takes there are merged and paged with its public
  ones by one cursor, as a group's pool is in the Groups feed (`merged`),
  drawn as Following draws them, with their pictures, counts, favorites
  and the viewer's own. Each feed takes them as it takes public ones:
  - Following: those of each account the viewer follows, not their own,
    as its public galleries are;
  - Recent: all of them, the viewer's own too;
  - the genre feeds (street, bw, film, ...): those whose description
    holds one of the hashtags `genre_tag` names for the genre, matched as
    `gallery_genre`'s triggers match a public gallery's. Computed as the
    feed is read rather than kept in a table of their own: a space is
    read one account at a time, of the few whose spaces the viewer sees,
    and the rule is a few dozen tags; a table would be a second copy of
    each gallery's description to keep in step as spaces are read whole,
    in part and forgotten. Not by the `genre` classifier, which never scores a
    private photo: Clef reads a photo at its public CDN URL, which a
    private photo has none of, and handing it the picture would show it
    outside the space;
  - Hashtag: those whose description, or a comment on which in the space
    that shows, holds the tag;
  - Camera: those with a photo whose EXIF in the space names the camera,
    by the name a card gives it (`camera::clean`), read from the
    account's items and EXIF as drawing its galleries reads them;
  - Location: those whose cell, or address or place's name, the feed's
    place names, read from the gallery's `location` and `address` as the
    public galleries' are;
  - For You: ranked with the public galleries by the same weights, from
    the favorites in the spaces the viewer sees: theirs there are seeds,
    who else favorited those there co-favoriters, those co-favoriters'
    favorites there paths, and a gallery's favorites there its
    popularity; the month's most favorited, where the viewer has favorited
    nothing anyone else has, take in the spaces' galleries by their
    favorites there. Never the viewer's own, as with public galleries.
    One the viewer saw (`feed.sendInteractions`, by its `at:space/` URI)
    goes below those they have not, as a public one does.
    Only the followers the account approved can favorite in its space, so
    a private gallery is reached only through them, and its popularity
    counts theirs alone; there is no classifier score in For You to
    give it;
- stories (`getAuthors`, `getStories`, `getStory` of its `at:space/`
  URI, `getArchive`, merged and paged with the public ones, and
  `markViewed`);
- notifications and push of favorites and comments to the account;
- the account's log (`social.grain.getLog`, `docs/log.md`).

What lists accounts, groups or places to everyone, rather than the
galleries one viewer may see, stays as it was, and never reads a space:
search, suggestions, Explore's shelves of groups, cameras
(`getCameras`) and places (`getLocations`), the sitemap and Open Graph
images. Their counts and thumbnails are the network's, the same to each
who asks: a private gallery counted in a camera's or a place's tile would
say to anyone that the account posted with it or there, and its picture
there would show it. Search reads full-text indexes of the network's
records, and suggestions rank accounts by what anyone can see of them; a
space's text and favorites in either would be one filter away from
everyone. A follower finds the account's galleries in the feeds, where
they would find a public one, and the account itself on its profile.

Signed out, a private account's profile shows its public galleries and
"This account is private". Signed-out pages are cached at the edge 30
seconds, and an account's never, so a space's records never reach a cache.
Its pictures are served from short-lived signed URLs, as a pool's are
(`cdn.space_url`, kind `private`, drawn by `spaces/picture.rs`, which reads
the blob as Grain, a member, at its author's PDS): a private record's
blobs never get a CDN URL anyone can share. The private galleries page by
the `createdAt` their records say, as a pool's do.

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

## What grain-serve keeps

The index keeps each space apart from the public tables
(`crates/grain-serve/src/index/private.rs`): `private_space`, as read
last (its host, whether its member list was published, since when its
PDS refused Grain, the revision and set hash of the account's repo there
its member list was read to, whether that list names Grain's moderation
account writing, the space's revision its writers were read to, and
whether a label read there lapses: all read again, a space without them
read whole); `private_member`, its member list, the account
among them; `private_record`, what counts there, each record's value as
JSON and, for a favorite or comment, its subject; `private_label`, what
its `!takedown` labels hide; `private_repo`, where each writer's repo was
read to; `private_takedown`, what Grain's admins took down there, which
nothing reads again and so joins what the appview cannot rebuild
(AGENTS.md). What does not count is never kept: a record of another
collection, one that does not fit its lexicon, a gallery or the like by
anyone but the account, a favorite or comment of a record outside the
space, and anything of a repo neither the account's nor a writing
member's. A member taken out has their records dropped with the read
that finds it. An account the index forgets (deleted at its host, or
having deleted its data) has its records in every space dropped, and its
own space forgotten.

`profile.visibility` is indexed from each `social.grain.actor.profile`
as it is (Jetstream, backfill, `refreshRecords`), so an account is
private by one query (`index::private::private`): the flag on for it,
its profile saying `followers`, and its space held, its member list
published, not refused.

`social.grain.graph.getFollowRequests` lists the follows of the viewer
by accounts shown and unblocked either way that its member list does not
name and it has not denied since, the newest first, paged; none for an
account that is not private. `social.grain.graph.denyFollowRequest`
keeps a denial.

`follow_denied` is written by `denyFollowRequest`, and by a read of the
space that finds a follower taken off its member list. `#logSpace` is
logged for changes from outside the space too (`docs/log.md`): a follow,
unfollow, block or unblock between the account and another, a denial, or
an account taken down or put back, or gone from its host or back; to whom
the space showed or shows, and, for an account's status, in each space
it is a member of.

## Deleting

Grain plans the deletes from its copy, as it does a pool's
(`getPoolDeletionPlan`): only a member's credential reads a space, so
the account's PDS cannot be listed for them as its repository is. HUD's
`deletes` commits a plan naming a `space` with
`com.atproto.space.applyWrites` in the account's repo there, and calls
`refresh` with what it deleted, which reads that repo again.

- **A gallery.** `social.grain.gallery.getDeletionPlan` given a private
  gallery's `at:space/` URI (the `uri` its view carries) plans, in the
  account's space, the gallery, its items, the photos no other gallery of
  the account's places, their EXIF, and the account's own favorite of it
  and comments on it, children first, the plan's `space` the account's;
  the gallery views' Delete gallery Action works unchanged. Followers'
  favorites and comments of it are theirs, and stay.
- **An account's data.** `social.grain.server.getAccountDeletionPlan`
  answers first the account's records in spaces, one space a plan, named
  by its `space`: its own space whole (favorites and comments, EXIF,
  items, photos, galleries, then stories), then its favorites and comments
  in each other private account's space, by its DID; then, as before, its
  repository, read from its PDS. One method rather than one of its own, as
  the pool has: Settings' Delete account is one Action, whose `deletes`
  repeats one plan until it comes back empty and then calls
  `deleteAccount`, so a private account pressing it loses everything
  Grain holds of it with no second step; the answer only grows, by an
  optional `space`, and is as before for an account that holds nothing in
  a space. `deleteAccount` refuses (`RecordsRemain`) while Grain holds a
  record of the account's in a space.

Deleting the space itself (`deleteSpace`) is never asked: HUD's `members`
deletes only a space it made a moment before whose members were refused.
Once the account's records are gone, its space holds only its followers'
favorites and comments, which are theirs, and its member list. A record of
the account's there that Grain does not keep (one not fitting its
lexicon) is not planned, and stays.

## Moderation

As for a conversation (`docs/chat.md`, "Moderation"), what is done about
a record in a space is Grain's own, never its labeler's: a label anyone
may query would say the record exists.

- **Reports.** `com.atproto.moderation.createReport` takes a
  `social.grain.actor.defs#privateRecordRef` (the record's `at:space/`
  URI, its CID if the client has it) only from an account the space shows
  to (`index::private::sees`), of a record Grain holds, shown or not;
  anything else is `RecordNotFound`, so a report says nothing of what a
  space holds to one it does not show to. It is kept with the record, and
  for a gallery the photos it places, as Grain holds them then
  (`report.records`, `social.grain.admin.defs#reportedRecord`), so that
  the account deleting them erases nothing a moderator needs. Resolving it
  takes the record down.
- **Takedowns.** `com.atproto.admin.updateSubjectStatus` takes down a
  record (`#privateRecordRef`), an account's records in a space or the
  space whole (`social.grain.actor.defs#privateSpaceRef`), and
  `getSubjectStatus` says so of a record or a space by its `at:space/`
  URI; the `grain admin takedown` and `status` commands, and the MCP
  server's `takedown` and `moderation_status`, take a private account's
  record or space by its `at:space/` address, as they take a
  conversation's.
- **Stories classified.** A story new in the space is held from the
  account's followers while `story-nsfw` scores it, 10 s at most, as a
  public story is (`crate::classify`), its picture read from the space as
  Grain. Past the threshold it is labeled `porn`, `sexual` or `nudity` by
  Grain alone, in `private_content_label`, never by its labeler, and
  reported. Its followers' content filters read that label, and its
  self-labels, as they read a public story's; its view carries them; the
  account is told, as of a moderator's label.
  `social.grain.admin.applyLabel` and `negateLabel` take the story's
  `at:space/` URI, for the labels the content filters read only. The
  labels go with the story, or the space.

## The views

- **Settings**: Privacy's Private account row and screen ("Turning it
  on"); Follow requests, with its count, where there are some.
- **Follow requests** (`grain-follow-requests.json`): Approve (`members`
  `put`, reading and writing), Deny (`denyFollowRequest`).
- **Profile**: Request, Requested (Cancel request) and Following;
  "This account is private" where the viewer sees none of its private
  galleries, signed out too; a small lock after a private account's name
  in its header (`joins.profile.visibility`), and no badge on its
  galleries in the grid (the `badge`s are a group pool's alone).
- **Gallery page and feed cards**: no lock and no badge, as on
  Instagram: a private account's galleries are only ever shown to those
  allowed to see them, and its lock is on its profile alone.
- **Notifications**: `follow-request` reads "asked to follow you", with
  See follow requests in its row; push opens Follow requests, and private
  galleries and stories by their `at:space/` URIs.
- **Reports** of a private gallery, story or comment send
  `#privateRecordRef` (`{"$first": [{"$unless": [space, strongRef]},
  privateRecordRef]}`).

Not yet: a notification row about a private record opens its author
rather than the gallery (HUD opens a row's `at://` URI alone, and a
List's `opens` takes no binding); "No longer follows you" (the reads do
not list members no longer following); Remove follower from the blocks.

## Old and other clients

grain.social's minimum builds (`web/static/app-version.json`) are the
native shells', which draw the web, so no build of Grain's that would post
a private account's gallery publicly still runs. Another app writing
`social.grain.gallery` writes where it writes: a private account posting
from one posts publicly, and the setting says so.

## The flag

It ships behind HUD's feature flag `privateAccounts`, declared in the app
file's `flags` (`web/grain.social.json`) and set by HUD's operators
(`set_flag`): on for everyone, its operators, or accounts by DID. It is
an author's flag: what it gates is whether an account can be private.

- **The views.** The Private account setting, Follow requests and their
  row in Settings, and Remove follower are gated
  `{"when": {"$flag": "privateAccounts"}}`: HUD resolves the gate on the
  server, so an account it is off for is never sent them. What a private
  account's privacy shows others (Request and Requested on its follow
  button, the lock by its name and in its galleries' bylines, "This account is private") is drawn
  from what grain-serve answers of it, for every viewer, as the account
  chose it.
- **grain-serve.** `PRIVATE_ACCOUNTS` is among `flags::GATED`
  (`flags.rs`), read from HUD's `place.hud.getFlags`: an account is
  private, its space read and shown to its members, only where the flag
  is on for it; `getFollowRequests` and `denyFollowRequest` answer only
  such an account. Turned off for one that is private, its private
  galleries show to no one, not to everyone: the gate fails closed, and
  the space and its members are untouched, shown again once it is on.
- **Tests** run with no HUD named, where no flag gates anything
  (`flags.rs`), so they cover the feature on; the gate's own tests set the
  flag in the index (`Index::set_flags`).

The flag is declared in the app file with the first pull that gates on
it, as `hud check` warns of a flag nothing gates on.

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
- grain takes HUD's `members` (landed for 0.46.0): its preview, on
  `feature/private` (at://did:plc:bcgltzqazw5tb6k2g3ttenbj/dev.knotless.pull/3n42cfmu2o2aq),
  and the preview of HUD's fix letting an Action's `existing` be a
  record's `at:space/` URI (at://did:plc:bcgltzqazw5tb6k2g3ttenbj/dev.knotless.pull/3n42tdcpq6qik,
  also for 0.46.0), without which a follower's own favorite of a private
  gallery, comment or story was drawn not done once read again, then
  HUD's release of both, `just hud-version 0.46.0`.
- Profiles the index held before `profile.visibility` (V31) have none,
  and need no backfill: none says `followers` yet, as no client of
  Grain's writes it before this ships, and an account is private only
  where Grain also holds its space, which only Grain's views make with
  Grain a reader, writing the profile as they do, after V31. A profile
  another app wrote `followers` into earlier, with no space, is not
  private either way.

## Not yet

Moving galleries posted while public into the space; per-gallery
audiences (a public account's followers are anyone, and only the
account's PDS, as the account, can add each to a member list); deleting
the space; push of a private account's new galleries to its followers.
