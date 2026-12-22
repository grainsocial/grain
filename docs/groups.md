# Groups

Groups are accounts on group hosts (`org.atgrp`, such as group-host),
run as the Atmosphere Groups proposal has them: each group's profile and
how it is joined in its `meta` space, its rules, roles, memberships and
labels in its `members` space, and, where it has one, Grain's pool
space, `social.grain.group.pool`, where each member writes their own
galleries at their own PDS, read by its members alone or by anyone as
its policy says. grain-serve reads a group through a
session as the group that an admin of it gave Grain at its host, and
answers the views from its index (`crates/grain-serve/src/groups`,
`crates/grain-serve/src/read/group.rs`). What people do in a group (ask
to join, leave, report, post to its pool) the views do through HUD at
the host and at their own PDS, with the host's published methods, but
for one of its internal ones, `org.atgrp.internal.getActorInvites`, which
lists a person's invites until their own invites space holds them.

Those calls go to the group's own host, wherever it runs: a member's PDS
proxies each to the service each group's views name as its `host`
(`atproto-proxy: <host DID>#atgrp`). grain-serve finds it as it reads the
group (`crates/grain-serve/src/groups/host.rs`): the group's DID names its
host only as its PDS, a URL, so it asks that URL whose DID it is
(`com.atproto.server.describeServer`), and takes `<DID>#atgrp` only where
that DID's document names the same URL as its `#atgrp`, as group-host's
does. A host that names no such service leaves its groups without a
`host`, and their members nothing to call there from Grain. What is found
is kept an hour by host, and kept past that while the host can't be asked.

The views bind each call's service to that `host` (`{"$":
"response.gallery.inGroup.host"}` and the like: HUD's "a service read
from the data"), so HUD asks sign-in for each such method at any service
(`rpc:<method>?aud=*`). Join, Request to join and its cancelling, Accept,
Leave group, Report to a group's admins and a group page's invite are
sent so. Notifications' invites are left at
`did:web:groups.grain.social#atgrp`, their list and its Accept:
`getActorInvites` with no group lists the invites of one host's groups,
and nothing says which other hosts a person is invited at, so an invite
elsewhere shows on its group's page alone. The groups world
(`harness/groups.mjs`) keeps its host at `did:web:opensocial.fyi`, not
grain.social's, reading its document where the host serves it
(`GRAIN_DID_WEB_HOSTS`), so its flows reach the host only as these
bindings send them.

## Starting a group

Grain decides who may start groups on its group host
(groups.grain.social) and never calls the host: it vouches for a person
with a short-lived admission it signs, and the host, which takes Grain's
admissions (its `FOUNDER_ISSUERS`), makes them a founder. Signed in, the
Groups page (`web/views/grain-groups.json`, drawn alike by the web and
the apps) asks grain-serve, through HUD as the account in use,
`social.grain.group.getFounderEligibility`: whether the account is at
least a week old on the network (`--founder-age-days` days), and whether
Grain's labeler labels it, or one of its records, `spam`. An account's
age is the `createdAt` of the first operation in its PLC audit log
(`<PLC directory>/<did>/log/audit`, the directory `GRAIN_PLC_URL` names),
asked once, with a ten-second limit, and kept in memory by DID, as it
never changes; `oldEnoughAt` is when it will be old enough. A `did:web`
has no PLC history, so Grain does not vouch for one (`accountAge`
`noHistory`); a directory that does not answer leaves the age unknown
for that request (`unknown`), and nothing is signed.

Where the account is eligible, the page asks
`social.grain.group.getFounderAdmission` too, as it is drawn, which
checks the conditions again (`AccountAgeUnknown` where the directory
still does not say) and answers `<group host>/new?admit=<jwt>`
(`crates/grain-serve/src/admission.rs`): both of the page's Start a group
buttons link there. Where it is not, they give way to why, in a line:
the day the account will be old enough, no PLC history, the age not read
just now, or the spam label. Signed out, they sign in. What keeps bots
out is these conditions, one admission per account at the host, and the
host's own limits. `/groups/start`, the page this was before, redirects
to `/groups`.

The admission is atproto's service-auth JWT plus `sub`, the person:
`iss` grain-serve's DID, `aud` the host's (`--group-host-did`, else the
`did:web` of `--group-host-url`), `lxm`
`org.atgrp.internal.redeemAdmission`, lasting thirty minutes, as it is
made when the page is drawn and its person may stay on the page a while
before pressing Start a group; with a random `jti`, signed ES256 with
the P-256 key grain-serve's DID document names `#atproto`. That key is
grain-serve's own, `oauth_key`'s `atproto`, made on first start and kept
in the index; not the key it is an OAuth client of PDSes and group hosts
with, which every group's session is bound to, so either can change
without the other. Lose it and a new one is made, and the document names
it: an admission signed before then fails, and its person opens Groups
again for a new one. One lapsed fails at the host the same way.

A server without `--group-host-url`, or a DID and an index, vouches for
no one: `getFounderEligibility` answers no `host`, the page says starting
a group isn't open yet, and `getFounderAdmission` is not implemented.

## Connecting a group

An admin of a group, a member whose roles configure it, follows the
group's Connect Grain link, `<connect url>/groups/connect?group=<did>`.
grain-serve pushes a request for a read-only session as the group to its
host (PAR, as a confidential client), the admin approves it in the host's
console, and the host sends the browser back to
`<connect url>/groups/connect/callback` with the code. grain-serve keeps
the session in `group_session`, over any it held before, which it ends at
the host, reads the group at once, and sends the browser to the group's
page, `<site url>/profile/<handle>`, with `?connect=connected`, `refused`
(the host let someone approve who does not configure the group: the
session is revoked) or `failed`. Any DID may be asked of, whether Grain
knows of the group or not: one whose face is its members' alone from the
start declares nothing, so Grain reads it first when it is connected. Its
host refuses a DID that is no group, and the callback keeps no session
whose approver does not configure one.

A group nobody connected shows its profile alone, from its meta space,
where anyone may read that. One whose session is revoked or lapses
(unrefreshed for the host's grant life) is not connected again until an
admin connects it. One its host says is gone (its meta space deleted,
or the group switched off) is forgotten, its session kept for when it
is back; one whose DID is no one's any more is forgotten with its
session. A host refusing Grain as the app asking (`AppNotAuthorized`)
says nothing of the group: what was kept of it stays, and its session.

## Members-only or public galleries

A connected group with no pool yet offers those who configure it Make
galleries members-only (`viewer.membersOnlyUrl`), which connects it again
in one approval: `/groups/connect?group=<did>&galleries=members` asks for
`space:social.grain.group.pool?manage=create` and
`space:social.grain.group.pool?manage=update` (`connect::SET_POOL`)
beside the reads, and the callback makes the group's pool,
`social.grain.group.pool` keyed `self`, its members reading and writing
it and no one else reading it, with the session as the group
(`com.atproto.space.createSpace`) before keeping it; a pool the group has
already is made members-only (`com.atproto.space.updateSpace`). That
session reads the pool it made: a group host keeps a read of a space the
group has yet to make, as group-host's main does since 7bcc3ec, which is
why this needs no second approval. The page is told
`?connect=members-only`, or `pool-refused` where the host would not make
it (the approver's roles may not make spaces), the group as it was.

Grain never deletes the pool, nor closes it to writes: a space deleted is
deleted for good (its host answers `SpaceDeleted` after), and one closed
to a member's writes takes them out of its writer set until they write
again, so either would lose the galleries in it. Who reads it is its
policy's to say, as the Atmosphere Groups spec has every space's: its
`publicRead`, which its host publishes in the pool
(`com.atproto.space.policy`) and Grain reads with the rest of it
(`sync::read_space`), as the group where its session may, else as anyone,
as it reads a forum on redth.at (below). Once it has a pool, its admins
set it public or members-only again at once
(`social.grain.group.setGalleryMode`, offered as
`viewer.canSetGalleryMode`), which Grain does at its host
(`com.atproto.space.updateSpace`) with the session the group gave it,
then reads the group again; a session given before Grain asked to
(`SET_POOL`) may not, so its admins are offered to connect Grain again
instead (`viewer.galleryModeConnectUrl`), and the method refuses
(`ConnectAgain`). Nothing of it is kept in Grain alone: another app
reading the pool sees it as Grain does.

A group with a pool posts its new galleries there (`viewer.post`), its
gallery mode (`groupView.galleries`) `members` or `public` as the pool's
policy says. Public, its whole pool is anyone's who sees the group,
those posted while it was members-only too, each gallery said to be so
(`galleryGroupView.poolPublic`); members-only again, they are its
members' alone again. Either way only its members write in it: favorite,
comment, post. A group with no pool is public: its members' public
galleries, each with a submission, which its page shows to anyone who
sees it. Those submitted to a group that has a pool since stay in it, to
its members, and to anyone else while its pool is public. A members-only
group's page shows anyone else no galleries and no count, its public ones
staying on their authors' pages and in the public feeds, as public
records. Anyone can write a submission naming any group and any gallery,
so the reads count one only where its author is a member of the group
and wrote the gallery too (`pooled` and the gallery's DID): one naming
another's gallery puts it in no group, on its page (`inGroup`), the
group's, or in the feeds of those who muted the group.

A pool's pictures are served by grain-serve (`/group-picture/...`), as
no CDN can fetch from a space: a view names each at 640 wide for its
thumbnail and 1440 for its full size (`?w=`, `spaces::picture::WIDTHS`),
scaled once and kept a while (`picture::Scaled`), a picture narrower
than asked served as it is.

A secret group, one whose face is its members' alone (below), never
shows its galleries to anyone else, whatever its pool's policy says: its
galleries are members-only (`groupView.galleries` says `members`), so a
gallery posted to it goes into its pool. One with no pool yet takes no
galleries at all (no `viewer.post`, and Post to leaves it out) until an
admin makes its galleries members-only, and `setGalleryMode` refuses to
make one public (`SecretGroup`). Made public at its host again, its
pool's policy holds again. A public gallery already submitted to it
stays a public record in its author's repo, on their page and in the
feeds, but names the group (`inGroup`) to its members alone, as whether
someone is in a secret group is its members' to know.

A public gallery its author submitted to a group that has a pool since,
members-only or public, can be moved into the pool:
`social.grain.gallery.getMovePlan` answers the author its records as
they are (`crates/grain-serve/src/read/move_plan.rs`), and the group,
where it has a pool, the author is a member, and their PDS serves
spaces. An app writes them into the author's repo in the pool first,
their photos' blobs those already in their repository, then deletes the
public ones as `getDeletionPlan` plans, the submission with them: on the
reference PDS a blob a space record holds outlives the public record's
delete, while one deleted first is gone before the copy can hold it.
Others' favorites and comments of the public gallery do not move. The
gallery's ⋯ offers its author Move into the group
(`web/views/grain-gallery-view.json`, to apps of HUD 0.34.0 or later):
one send of a `Compose` writes the copy into the pool, then deletes what
the plan names (its `writes` ending in `deletes`), and its `leave` closes
the public gallery's page.

An author sees their own galleries in groups' pools on their own
profile, beside their public ones: the actor feed and `galleryCount`
asked of themselves count them, each with its `space` and its group
(`inGroup`, with where they stand with it), while anyone else is shown
their public galleries alone (`own` in `crates/grain-serve/src/read/group.rs`).
Leaving a group, or being put out, keeps their galleries there: their
records are still in their repo, which the reference PDS lets them read and
delete with their own credentials whatever their membership. A read of
the pool reads a writer taken out of its writer set as it reads a
writer, the group's space credential reaching any repo in the space,
and keeps what was kept of theirs where it cannot (`groups/sync.rs`);
the reads leave a non-member's records out (`pooled_by`) for everyone
but their author, who sees them with `inGroup.viewer.member` false,
their own pictures, and nothing of what the group's members said; and
back in the group as before once they rejoin. One the group took down
is gone from their profile too.

A gallery in a pool is deleted as a public one is, by the same Delete and
Select: `getDeletionPlan` of a gallery of the viewer's not in their repo
finds the pool holding it and plans the author's records there that go
with it (`gallery::pool_going`), answered with the space, which HUD
(0.35.0 and later) commits in one `com.atproto.space.applyWrites` there.
HUD then calls `refreshRecords` with the records' `at:space/` URIs,
which has the author's records in that pool read again at once: the
host tells Grain of its writers' changes alone, so without it a
gallery deleted by one who left would stay on their profile until the
hourly read.

All of one's galleries in a group go at once from its page's ⋯, Delete
my galleries here, offered where its pool holds any of theirs
(`viewer.galleryCount`), to a member or to one who left: HUD asks
`social.grain.group.getPoolDeletionPlan` again and again (`repeat`),
each answer at most 200 deletes in the pool, what was said of their
galleries before what hangs off them and the galleries last, until it
answers none. What they said of others' galleries there stays.

## A group posting as itself

An app signed in to Grain as the group (as a member signs one in) posts
galleries into the group's own repo, public records like anyone's. The
group's page lists them to anyone, beside its pool as its viewer sees
that, the latest first, and its `galleryCount` counts them to anyone
(`pool` in `crates/grain-serve/src/read/group.rs`). Wherever such a
gallery is drawn, its `creator` is the group by its face
(`Reader::put_group_face`): its handle, and its name and picture as its
host gives them to those who see its face, none to anyone else, over any
Grain profile signing in as it made. Its share card shows that face too,
and its collage the photos of the galleries it posted itself, beside its
public pool's.

## A group's posts on redth.at

redth.at runs a group's forum in a space the group owns, `at.redth.forum`
keyed `self`: each member's posts (`at.redth.forum.post`), comments and
votes in their own repo at their own PDS, the group's topics, labels and
the space's policy (`com.atproto.space.policy`) in its own. As the
Atmosphere Groups spec has it, the forum's policy says who reads it: a
public circle's lets anyone read it (`publicRead`), a members-only one's
its members alone. Grain reads it as that policy lets it
(`sync::read_forum`), for every group it reads, connected or not:

- as the group, where the session an admin gave Grain may read it
  (`space:at.redth.forum?action=read`, in `connect::SCOPE`), which
  registers Grain to hear of its changes (`sync::forum_repo`), as the
  pool;
- else as anyone, where its policy lets anyone read it, as Grain reads a
  group's meta space when it is not connected: read again hourly, as no
  notice comes of it;
- else not at all. A members-only forum the group lists in its members
  space (`org.atgrp.space`) that its session was not granted, as one given
  before Grain asked, refused `ScopeMissing`, is kept as
  `group_view.forum_unread`: its admins are offered to connect Grain
  again (`viewer.forumConnectUrl`, `/groups/connect?group=<did>`).

Each writer's posts are read at their PDS, those whose embed is their
pictures (`at.redth.forum.post#images`) kept in `forum_post`; those kept
of anyone who writes there no more go, as its host keeps its writers to
its members. A forum whose policy names other apps (`AppNotAuthorized`)
is left alone.

`social.grain.group.getForumPosts` answers them the latest first as the
forum's policy has them read: a public one's to whoever sees the group's
face, a members-only one's to its members alone, as its pool's. Those the
group labelled `!takedown` or `!hide`, and those of anyone not in it
where Grain knows its roster, or not shown, are left out. Each links to
its page on redth.at (`https://redth.at/c/<group handle>/<author>/<rkey>`),
its pictures at URLs grain-serve signs as it does the pool's
(`/group-picture/.../forum/...`). The group's page shows them in a
redth.at pane beside its galleries (`web/views/grain-app.json`), there
only while it has some, each cover opening the post on redth.at; to an
admin offered to connect Grain again, the pane says so, with Connect
Grain.

## Who sees a group's face

A group's face is its profile (name, description, website, avatar), how
it is joined, and how its galleries are kept. group-host's "Who sees it"
setting is whether anyone may read its meta space, and the host keeps
the group's `org.atgrp.declaration` in its public repo exactly while
anyone may. grain-serve takes the declaration, from Jetstream into the
index, as that word: a group with one shows its face to anyone; one
without shows anyone but its members its DID, handle and URL alone, and
where they stand with it (asked to join, say), and is left out of
`listGroups` and search. Search finds a group by that face, its handle,
name and description as its host gives them, never by a Grain profile
made by signing in as it. A read of the meta space as anyone that is
refused (a group not connected) keeps it members-only too
(`group_view.meta_refused`), with nothing of its face. Deleting or
making the declaration changes this at once; a group declared since it
was last read is read as its declaration arrives, and within the minute
where it came otherwise; and the hourly read reads every
group the index keeps, declared or not, so a connected members-only
group's members still see it change. Its face set at its host shows
over any Grain profile someone made by signing in to Grain as the group.

## Browsing groups

`listGroups` without `member` (Explore's shelf, the Groups page) lists
the groups Grain is connected to whose face the viewer sees, less those
members-only and by invite alone, which lead an outsider nowhere, though
a member has those of theirs listed. It ranks each by
`group_view.rank_at`: when a member last shared a gallery in it, moved
later by 2 days for 2 members sharing in the fortnight up to then, 4 for
4, 6 for 8 and 8 for 16, so a group many share in stays ahead of one
where a single gallery went up a little later, and both fall behind as
they go quiet. A gallery counts as the group's page shows it (its author
a member and shown, the group not having taken it down), from the
earlier of its `createdAt` and when the index held it, so a clock set
ahead pins nothing. Groups nobody shared in come last. The rank is made
again as a submission is written or deleted, as a member's pool records
are read, and at each read of the group.

## What grain-serve serves for it

- `/.well-known/did.json`, naming its `#atproto` key, which signs the
  admissions above;
- `/oauth/group-client-metadata.json` at `--groups-url`: its client
  document for group hosts, `private_key_jwt` with the key it was a
  client of PDSes with (`oauth_key`'s `grain::oauth::KID`). Connecting and
  refreshing are atproto-client's: the group's host is found again from
  the group's DID at the browser's return and before each refresh, must
  be an authorization server as atproto's profile has one (PAR required,
  its returns naming it by `iss`), and a grant it would not take is
  revoked. The member who approved, a host's own `member` beside the
  tokens, is read from the token endpoint's answer as it passes;
- `/groups/connect` and `/groups/connect/callback` at `--connect-url`;
- `/xrpc/com.atproto.space.confirmRegistration` and
  `/xrpc/com.atproto.space.notifySpaceUpdate` at `--groups-url`, where a
  host tells it of a space's changes, served by atproto-server's
  `space::Notifications` only on a server that reads groups: each call
  checked against the spaces lexicons, a token not of ours refused 400
  `InvalidRequest`. Each credential grain-serve buys (atproto-client's
  `space::Reader`) registers it there and is renewed within ten minutes.
  It keeps the last revision it saw of each space (atproto's
  `SpaceCheckpoint`, from the writer set as it reads it and each notice
  in step): a notice whose `prevSpaceRev` is not that one came after one
  it missed, and reads the group whole. Every group is read whole again
  hourly besides (`sync::BACKSTOP`). A group's labels stand as atproto's
  `space::standing_labels` reads them: of a subject, the latest made,
  until it expires, and none on another space's records;
- `/group-picture/...` at `--group-pictures`: a members-only pool's
  pictures and those of a group's posts on redth.at, at URLs it signs for
  a while, which HUD loads;
- `social.grain.group.refreshStanding`, called as the viewer: where
  Grain is connected to the group, it is read again from its host (its
  meta and members spaces and requests to join, `sync::group_part`)
  before the answer, the viewer's `{member, pending}` as the index then
  has them. Joining, accepting an invite, asking to join, cancelling a
  request and leaving are the host's (`org.atgrp.*`), and the index
  hears of them only by the host's notice, which may come after the page
  reloads: grain.social's views call this through HUD's Action
  `call.then` after each `org.atgrp.*` call, so the reload sees it. A
  call made while the group is read waits for a read begun after it
  rather than starting another (`sync::Reads`): the notice and the call,
  which come together, read it once.

The secret that signs those picture URLs and the notify tokens it gives
hosts is `oauth_key`'s `groups` key, made on first start and kept in the
index: lose it and the URLs out there and the registrations stop working
until renewed.

## Settings

The first four are grain-serve's public URL unless set
(`deploy/docker-compose.yml`):

| Flag                    | `.env`                      | What                                                                                                            |
| ----------------------- | --------------------------- | --------------------------------------------------------------------------------------------------------------- |
| `--groups-url`          | `GRAIN_GROUPS_URL`          | where hosts fetch its client document and notify it: public https in production, as a host fetches nothing else |
| `--connect-url`         | `GRAIN_CONNECT_URL`         | where a browser connects a group: `--groups-url` unless set                                                     |
| `--site-url`            | `GRAIN_SITE_URL`            | the pages that draw groups, where an admin lands after connecting: the public URL unless set                    |
| `--group-pictures`      | `GRAIN_GROUP_PICTURES`      | where clients fetch pool pictures                                                                               |
| `--group-host-url`      | `GRAIN_GROUP_HOST_URL`      | the group host Grain vouches for people to start groups on, its console's URL: it sends them to its `/new`      |
| `--group-host-did`      | `GRAIN_GROUP_HOST_DID`      | the group host's DID, an admission's `aud`: the `did:web` of `--group-host-url` unless set                      |
| `--founder-age-days`    | `GRAIN_FOUNDER_AGE_DAYS`    | how old, in days, an account must be before Grain vouches for it: 7 unless set                                  |

HUD in front of the pages must load images from the pictures' origin
(its `HUD_ORIGINS`) and be 0.25.0 or later for the group views.

## On this machine

`harness/README.md` runs the whole of it here: the reference PDS, group-host,
grain-serve, HUD and the next shell, seeded, with the checks of the shared
session and a walk of every group screen. The `spaces` tests run
group-host from `GRAIN_GROUP_HOST`; CI takes it from group-host's released
image (`.knotless/workflows/test.yml`).
