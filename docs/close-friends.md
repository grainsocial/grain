# Close friends

Stories that only the people on an account's close friends list see, as
Instagram's Close Friends has them. This is the design and the spike
behind it, built on what private accounts already do (`docs/private.md`):
one space of the account's own, keyed `self`, made and kept by HUD's
`members` Action, read by grain-serve as a member under its own DID.

## What Instagram does

- The list is the poster's alone: nobody else sees it, nobody asks to join,
  and nobody is told when they are added or removed.
- The story composer has two buttons, Your story and Close Friends.
- Someone on the list sees the poster's ring green in the tray, and a green
  Close Friends badge on the story. That is how they learn they are on the
  list. They never learn who else is.
- Who sees a story is decided by the list as it is when someone views it, so
  a person removed loses the stories they could see before.
- Replies are DMs. On posts and Reels, the people on the list see each
  other's likes and comments.

## The shape

Each account's close friends are one memberspace at its PDS,
`at:space/<did>/social.grain.closeFriends/self`, made as a private
account's space is (`docs/private.md`, "The space"): the account its
authority, keyed `self`, publishing its policy and its member list. What
differs is who reads it. Grain's appview is its only reader, as the AT
Protocol Spaces field guide's write-only members have it ("a submissions or
tip-line space, where members post and only the authority and readers see
everything", atproto.how, 8.3):

- The account is the space's authority, and reads and writes it.
- Grain's appview, `did:web:grain.social`, is a member that reads, with a
  delegation token it signs itself, as for a private account.
- Grain's moderation account is a member that writes only, for its
  `!takedown` labels.
- Each friend is a member that writes only, so their favorites and comments
  on the account's stories are tracked. A friend gets no credential and
  reads nothing of the space themselves: they see its stories through Grain.
- A close friends story is a `social.grain.story` record in the account's
  repo in the space; a friend's favorite or comment on it, a
  `social.grain.favorite` or `social.grain.comment` in their own repo there.

The list is the member list. The space publishes it, as HUD's `members`
makes every space, as `com.atproto.memberspace.member` records in the
account's repo there. Only readers read them, and Grain is the only reader,
so no friend learns who else is on it. Grain reads it as it reads a private
account's (`private::sync`), and counts as friends the members writing and
not reading, other than its moderation account. So there is one copy of
the list, on the account's PDS, which Grain rebuilds by reading the space
again.

Adding a friend is HUD's `members` with `start`, putting Grain's appview
reading, the moderation account writing (`optional`, as the deployment
names it) and the friend writing; it makes the space the first time.
Removing one is `members` `remove`. Both call Grain's `refresh` with the
space's URI, so grain-serve reads the member list again at once. HUD calls
`createSpace`, `putMembers` and `removeMembers`, never `updateSpace`.

The space type is a lexicon, `social.grain.closeFriends`, of `"type":
"space"`, with its title and its collections: `social.grain.story`,
`social.grain.favorite` and `social.grain.comment`. A PDS resolves it to
show the consent screen and to read the collections a bare scope covers,
so it is published before anyone can grant the scopes below.

`social.grain.authFull` grows by:

- the account's own space, writing `social.grain.story`, with `manage`
  `create`, `update` and `delete` (the last for HUD's rollback of a space it
  just made whose members were refused), as for a private account;
- the same type with `authority` `*`, writing `social.grain.favorite` and
  `social.grain.comment`, and the account's own `social.grain.story` too,
  since HUD asks every space write as `authority=*`. No `read`: Grain reads
  for friends, so a friend's PDS never makes delegation tokens for it.

### Who sees what

- A close friends story shows to the account, and to each friend on its
  list that neither blocks the other. Where the account is private, a
  friend must also be one its private space shows to (`docs/private.md`,
  "What Grain shows of it"), as Instagram builds the list from followers.
- Grain counts a friend's favorites and comments there, of a story there.
  Anything by anyone else is left out, as for a private account.
- An inactive author's records are hidden, and an inactive account's whole
  space; `!takedown` labels in the account's or the moderation account's
  repo there, and what Grain's admins took down, hide their subject.
- A `#spaceDeleted` notice is confirmed with `authorizeSpaceSync`, and Grain
  drops its copy only on a `SpaceDeleted` answer; an account moving PDS is
  authorized again at its new host and read anew.

These are a private account's rules, through the same gates.

### What the views show

As on Instagram:

- Settings, Close friends: the list, each with Remove; a search for people
  to add, anyone shown on Grain who neither blocks the other; and, until
  something is searched, the account's newest 100 followers. Each found or
  following account has Add, or Remove where it is on the list.
- The story composer: Close friends beside Your story, posting into the
  space.
- The story tray holds only accounts the viewer follows, so a friend who
  does not follow the account finds its close friends stories on its
  profile, not in the tray. An author's ring is green where a story the
  viewer has not
  watched is for close friends.
- A close friends story: a green Close friends badge.
- Its Favorite and comments write into the space.

Needing HUD: the composer's second send, the green ring and the badge.

### The flag

It ships behind HUD's feature flag `closeFriends`, an author's flag as
`privateAccounts` is: the views that keep a list or post to it are gated on
it, and grain-serve reads a close friends space and shows its stories only
where the flag is on for its account, failing closed.
`social.grain.server.getSpaceSupport` names the viewer's space as
`closeFriends` only where the flag is on for them and someone is on their
list, so the story composer, which offers Close friends where that is,
offers it to no one else, and not to an account whose list is empty, where
a story would show to it alone.

## What grain-serve keeps

Close friends are a second kind of an account's own space
(`crates/grain-serve/src/private`, `Kind::CloseFriends` beside
`Kind::Private`), read, kept, shown, moderated and deleted by the code
that does a private account's, which takes the kind: `spaces::member`
reads it, `private::sync` keeps its copy (notices by the space's type,
the hourly read, `refreshRecords` of the space or a record in it,
refusals, `#spaceDeleted`, identity moves), and what differs is what
counts there (the account's stories, and favorites and comments of
records in the space), who its people are (the account, and each member
writing and not reading, other than Grain's appview and its moderation
account: anyone else the list names is no friend, and is not kept), and
whom it shows to (`index::private::Kind::sees`).

The index keeps it in tables of its own, V47, each as its `private_`
namesake is: `friends_space`, `friends_member` (the list), `friends_record`,
`friends_label`, `friends_repo`, and `friends_takedown`, what Grain's
admins took down there, which nothing reads again (AGENTS.md). A second
set rather than a kind column on the first: no row of prod's moves, no
plan of a private account's reads changes, and a statement naming the
wrong table shows nothing, where one forgetting a kind would show a
close friends story to every follower a private account approved. The
statements are the same, their tables named for the kind
(`index::private::Sql`). Grain's own labels of a story there are in
`private_content_label` with a private account's, by the story's
`at:space/` URI.

What it answers:

- `social.grain.graph.getCloseFriends`: the viewer's list, by DID, paged;
  none with the flag off. With `q`, beside it `matches`: up to 25 accounts
  it finds, as `searchActors` finds them, less the viewer, groups and
  blocks either way, each with `viewer.closeFriend`. `viewer.closeFriend`
  on the items of `getFollowers` and the like too, to the viewer alone:
  the Close friends screen adds and removes by it. A profile says nothing
  of it.
- Stories: a close friends story is merged with the public ones, and a
  private account's, in `getStories`, `getStory`, `getArchive`,
  `getAuthors` and `markViewed`, by its `at:space/` URI, with
  `closeFriendsSpace` and never `space`; `storyAuthor.closeFriends` says
  the ring. Its picture and clip are signed as `friends`
  (`/group-picture/…/friends/…`, `/story-clip/friends/…`).
- `comment.getThread` of a close friends story, and of a private
  account's story, answers the comments in its space, naming it
  (`closeFriendsSpace`, `space`).
- Notifications, push and the log (`#logSpace`, its `did` the account) as
  a private account's; the scans against known CSAM, the `story-nsfw`
  hold and label, reports by `#privateRecordRef`, takedowns by it and
  `#privateSpaceRef`, `getSubjectStatus`, the admin CLI and MCP by
  `at:space/` address, and `getAccountDeletionPlan` (the account's own
  close friends space, then its favorites and comments in others') too.

## Why not friends who read

The shape first weighed made each friend a member who reads, so they could
read close friends stories in any app with their own credential. Then the
member list would have to stay unpublished, or every friend would read who
else is on it, and Grain cannot read an unpublished list: `listMembers`
answers only the authority. So Grain would need its own copy:

- in its index, a table the appview cannot rebuild; or
- in the space, where every friend would read it; or
- in a second space only Grain reads, a second copy that could disagree.
  There, a disagreement leaks: Grain shows the stories to one set of people
  while the PDS lets another set read.

Friends who read would also keep reading in another app for up to ten
minutes after being removed, and every friend would see who else
favorited or commented. What that shape buys, friends reading in apps other
than Grain, nothing uses: no other app draws `social.grain.story`. An
account can still add another app as a reader of its space later.

## The spike

`harness/close-friends-check.mjs` asks the reference PDS what the design
leans on. It starts its own network: two PDSes on one PLC, through the
dev-env `harness/package.json` pins. Run on 2026-12-15 against
`@atproto/pds` 0.6.1, every step came out as the design needs:

```sh
cd harness && node close-friends-check.mjs
```

### The shape Grain builds (7)

- Alice made `at:space/<alice>/social.grain.closeFriends/self` as HUD's
  `members` makes a space, publishing its policy and members, with Grain
  reading, and moderation, Carol and Dave writing only. Grain bought a
  credential with its own token and read her repo there: her story, and
  the member list, Carol and Dave on it.
- Carol and Dave, on the list, asked for a credential and were told
  `SpaceNotFound`, as anyone not on it is.
- Dave favorited her story from the second PDS. The writer set named him,
  and Grain was told.
- Erin, not on the list, wrote into the space at her own PDS. Her PDS took
  it, but the writer set left her out, and Grain was not told.
- Alice removed Dave (`removeMembers`). The writer set named him removed,
  Grain was told of the removal, and the member list read Carol alone.
- Dave favorited again. His PDS took it, and the writer set still named him
  removed.

### A member learns nothing of the list (1)

These were asked of friends as members who read. Even they learn nothing
with `publishMembers: false`: no member records in the space; `listMembers`
and `getSpace` refused (`NotAuthorized: Not the space authority`); the same
`200 {"records":[]}` for any other repo, a member's or a stranger's;
`SpaceNotFound` for someone not on it; and no notice when the list changes.
Only those who wrote show up, through the writer set. With
`publishMembers: true`, every member reads every member record.

### The writer set names only those who wrote, and keeps them (2)

`listWriters` names a member who may write only once they have written,
and still after their record is deleted, until the authority's
`removeWriter`. A member who may not write can still write into their own
repo in the space, as Erin did in (7), but is never tracked, and Grain is
never told.

### A friend who reads keeps reading after removal (3)

A removed member who reads gets no new credential, but the one they bought
before still reads, and its notify registration still hears, for its life:
600 seconds here, 60 minutes at most. `@atproto/pds` 0.6.1 revokes nothing
on `removeMembers`. The field guide says atproto-crates' PDS does. Under the
shape Grain builds, no friend holds a credential, so there is nothing to
revoke.

### Video needs Range served by Grain (4)

A 4 MB `video/mp4` uploads and is posted as a story in the space. `getBlob`
answers it whole, 200, with no `accept-ranges`, and asked for
`Range: bytes=0-1023` answers 200 with the whole blob. A private account's
story clips are already served so (`docs/video.md`: Bunny Stream, or
grain-serve's own signed `/story-clip/` URL answering ranges from a copy on
disk), and a close friends story's take the same way.

### A member on another PDS writes, and Grain hears (5)

A member on the second PDS writes into the space at their own PDS, and
Grain's notify endpoint hears of it from the authority's PDS, 23 ms later.
Both PDSes ran in one process on loopback, so the 23 ms says the path
works, not how fast it is. This closes, for close friends, the cross-PDS
path `docs/chat.md` notes was never run.

### Grain's self-signed delegation token (6)

A token signed as `did:web:grain.social` with the `#atproto` key its
document names buys a credential and registers a notify endpoint. The same
token used twice is refused, as is one signed with another key. This is
what chat's spike found on 0.6.2. The field guide describes it as working
by design ("identities without an account", 6.9), while the spec's prose
still says a PDS mints delegation tokens: the question `docs/chat.md` puts
to the spec's authors stands.

## Not yet asked

- Timing across real PDSes.
- PDSes other than the reference one.
- The moderation account writing a `!takedown` label into the space.
