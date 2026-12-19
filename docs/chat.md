# Chat

One-to-one conversations on Grain, each a permissioned space, as proposal
0016 has them. This is the design `feature/chat` builds to: the schemas are
in `lexicons/social/grain/chat`, and neither grain-serve nor the clients
serve it yet.

## A conversation

A conversation is a space of type `social.grain.chat.convo`, keyed by a TID,
whose authority is the account that started it: it lives on that account's
PDS, as a memberspace (`com.atproto.memberspace.policy`) publishing its
policy and its member list (`publishPolicy`, `publishMembers`). Its members
are the other account, reading and writing, Grain's appview,
`did:web:grain.social`, reading only, and Grain's moderation account
(`GRAIN_MODERATION_DID`), writing only ("Moderation"); the authority reads
and writes as any authority does, with no entry of its own. Each member's
messages, `social.grain.chat.message`, stay in their own repo in the space.

It is not end-to-end encrypted. The members' PDSes and every reader the
member list names can read it, as they can any space. Grain says so where it
offers messaging, and keeps "Message on Germ" for those who want that.

Why a memberspace, of the policies a PDS serves:

- A managedspace, Grain its managing app, has its authority's PDS ask Grain
  (`com.atproto.managedspace.checkAccess`) before every credential and every
  write it tracks, and a PDS with no answer refuses
  (`UpstreamFailure`): while grain-serve is down, or were Grain gone, the
  conversation would stop for every app. A memberspace's member list is
  its authority's, at its PDS, and Grain is a reader it names, which the
  authority can take out.
- A space host of Grain's own, as group-host is for groups, would make
  every conversation Grain's, and grain-serve a space host.

## Grain as a reader

A memberspace credential is bought with a delegation token naming a member.
grain-serve is a member under its own DID, and signs its own token: the
reference PDS takes a delegation token from any DID whose document names an
`#atproto` key, by that key (`resolveSpaceKey` in `@atproto/pds`'s
`auth-verifier.ts`), with nothing asking that the DID have a PDS. So
grain-serve reads a conversation with no session of any member's:

1. A delegation token, `typ` `atproto-space-delegation+jwt`, `iss`
   `did:web:grain.social`, `sub` the space, `aud` the authority's
   `#atproto_pds` (the space host's service id, as the proposal's example
   has it, not the bare authority its prose says), signed with the
   `#atproto` key its DID document names (`did.rs`, the key it signs
   admissions with). Each lasts 60 seconds with a fresh `jti`, as a PDS
   makes them, and is a bearer secret until used: the host binds the
   credential to whatever key the request names, so a token is never
   logged.
2. `com.atproto.space.authorizeSpaceSync` at the authority's PDS, with the
   token and a P-256 key made for the credential, registering its notify
   endpoint, as it does for a group's spaces (`groups/notify.rs`).
3. `listWriters` at the authority's PDS, then each writer's repo at their own
   PDS (`listRecords`, then `listRepoOps` from the last revision kept),
   signed with the credential's key (`Atproto-Space-Credential`, the
   `atproto-space-audience` the repo's DID, or the space's for
   `listWriters`).

The credential lasts ten minutes at the reference PDS (sixty at most), and
is bought again before it lapses.

A spike of this against `@atproto/pds` 0.6.2 (dev-env 0.7.29) on 2026-12-03,
on one PDS, found each step answered: `putMembers` took a `did:web` with no
PDS as a reader; the self-signed token bought a credential; both members'
messages read with it, and the next write was notified. It refused a DID not
in the member list, an account not in it with a token its PDS minted, a
token for another host, one signed by another key, one used twice, and
grain-serve once the authority took it out.

Before this reaches main:

- The proposal says a delegation token is "minted by the user's PDS". The
  AT Protocol Spaces field guide (atproto.how, 6.9, "Identities without an
  account") describes this very case, a `did:web` with no PDS on a member
  list signing its own token, as working by design, the host checking every
  token alike. The spec's own words are still the PDS's: confirm with its
  authors. If it is not meant to work, the fallback is a managedspace, and
  its cost above.
- grain.social's DID document named no `#atproto` key on the morning of
  2026-12-03: the key, the one admissions are signed with, came with
  grain-serve's deploy of 629353d0 that evening, and
  `https://grain.social/.well-known/did.json` names it now
  (`zDnae…`, P-256), answered by grain-serve itself, as Caddy gives it
  `/.well-known/did.json`. Losing that key (`oauth_key`'s `atproto`) now
  stops every conversation's reads, not only admissions, until PDSes read
  the new document.
- The spike ran on one PDS. A reply crossing from its writer's PDS to the
  authority's and on to grain-serve has not run, nor been timed.

## Starting one

`social.grain.chat.getConvoAvailability` says whether the viewer can message
an account, and their conversation if they have one. Where they can and have
none, the client starts it, as the viewer, at their own PDS:

1. `com.atproto.space.createSpace`, type `social.grain.chat.convo`, the
   memberspace policy publishing its policy and members;
2. `com.atproto.memberspace.putMembers`: the account `read` and `write`,
   `did:web:grain.social` `read` alone, and Grain's moderation account,
   which availability answers as `moderation`, `write` alone;
3. `com.atproto.space.createRecord` of the first message;
4. `social.grain.sync.refreshRecords` with the message's `at:space/` URI,
   which is how grain-serve learns of the space and reads it at once.

Each later message is steps 3 and 4. `social.grain.authFull` grants these:
writing messages into a conversation of any authority, and making and
keeping the members of one's own (`manage`). `manage=update` reaches
`updateSpace` too, so an app holding it could make a conversation public or
change its policy: Grain's views call `createSpace` and `putMembers` alone.
Two accounts starting one at once make two: availability answers the
oldest, and the other stays a conversation of its own.

## Who may message whom

- `social.grain.actor.defs#chatPref`, `allowIncoming`: `all`, `follows` or
  `none`, `follows` where none is set. A conversation another account
  started shows to the viewer (`listConvos`, push) only where they take
  messages from it, or once they have written in it; availability says
  `notAccepted` otherwise.
- Either blocking the other: availability says `blocked`, and the
  conversation is left out of `listConvos`. Its messages are kept, unshown.
- Both PDSes must serve spaces, as `getSpaceSupport` finds them:
  availability says `noSpaces` otherwise.

These are Grain's rules, kept in what it shows and pushes. The member list is
the only gate the protocol keeps: an app a member reads the conversation
with shows what it chooses.

## What Grain shows of it

A credential reads the whole space, so what Grain shows of it, and to whom,
is Grain's to decide:

- Who is in it: the authority, and the members its published member
  records (`com.atproto.memberspace.member/<did>`) name, read from the
  authority's repo in the space alone, as anyone could write look-alikes in
  their own. A conversation whose member records Grain cannot read, as when
  its authority stopped publishing them, is shown to no one, and kept.
- Who sees it: its authority, and a member with `read`.
- Whose messages count: the authority's, and a member's with `write`. A repo
  the writer set lists that is neither is left out: the writer set is the
  authority's claim, needed but not enough. After its published policy
  changes, the writer set is read again.
- An author deactivated, suspended or taken down, as Jetstream's account
  events say, has their messages hidden; an authority so has the whole
  conversation hidden. Both are kept until they are deleted.
- A `!takedown` label (`com.atproto.label.record`) in the authority's repo
  in the space, or in Grain's moderation account's where the member list
  names it writing, hides its subject; labels in other repos, or of another
  space's records, are ignored, as `space::standing_labels` reads a group's.
- What Grain's admins took down there (`chat_takedown`, "Moderation") is
  hidden: a message, an account's messages there, or the conversation.

## Keeping a copy

- A notice (`notifySpaceUpdate`) is answered at once and read after: the
  reference PDS gives it ten seconds and never sends it again.
- Nothing is dropped on a notice alone, as its token is all that vouches for
  it. `#repoRemoved` is confirmed with `listWriters` first; `#spaceDeleted`
  by authorizing again, the copy deleted only when the host answers
  `SpaceDeleted`. `#registrationExpired` is authorized again with the same
  `notify`, and caught up from the last `spaceRev` kept; one older than 72
  hours lists the whole writer set. `UpstreamFailure` is tried again, never
  taken as a refusal.
- Refused any other way (`SpaceNotFound`, `NotAuthorized`,
  `AccountNotAuthorized`), as Grain is once its authority takes it off the
  member list, the conversation stops showing and pushing at once, its copy
  kept hidden, and is deleted once the refusals have lasted 72 hours.
- An authority whose `#atproto_pds` moves (a Jetstream `#identity` event) is
  authorized again at its new host, and every repo read anew, as the new
  host's op log starts empty; a writer's PDS and `#atproto_kem` key are
  resolved again on an `#identity` event or a failed MAC.

## Messages

A message has `text`, plain, up to 1000 graphemes, its optional `facets`
(`app.bsky.richtext.facet`: links, @mentions by DID and #tags, by their
UTF-8 bytes in the text), and an optional `embed` sharing a public gallery
(`#gallery`, a strong ref), or a story it replies to or shares (`#story`,
below). As Bluesky's DMs have them, the sender's client
finds the facets as it sends (HUD's `Messages` `send`, `{"$facets":
"text"}`), there is no bold or italics, and a reader draws a message
without facets by finding its links and mentions in its text; grain-serve
answers them as the record has them, in `messageView` and a report's
messages. A gallery in a group's pool is not shared so, as its `at:space/`
URI is no `at-uri`. Grain orders messages by `sentAt`, the record's
`createdAt` or when Grain first held it, whichever is earlier, so a clock
set ahead orders nothing.

Its author deletes a message by deleting its record from their repo in the
space (`com.atproto.space.deleteRecord`), and grain-serve drops it as it
hears: Unsend, in a message's menu on one's own, does so in Grain's views
(HUD's Action `delete` of an `at:space/` URI, then `refreshRecords`), so it
is gone for both.

### Reacting to a message

A reaction is a record of its own, `social.grain.chat.reaction`: the
message's `at:space/` URI (`message`) and one emoji (`value`), in the
reacting account's repo in the space, as its messages are. grain-serve
keeps it only where its message is one of the same conversation
(`chat_reaction`), and answers it in `messageView.reactions` by the rules a
message counts by, the latest alone of each account's to one message, with
the viewer's own in `viewer.reaction`. Deleting the record takes it back.

It is no message: it marks nothing read, counts as nothing unread, moves no
conversation up the list and pushes nothing. `#logReaction` tells open
screens to read the conversation again.

Grain's views offer six, HUD's `Reactions` (`grain.social#messageReactions`):
a row of emoji over the message while its menu is open, and a double tap on
a phone for the first. Another picked writes its record, then deletes the
one before; the viewer's own picked again deletes it. Any one emoji another
client writes is shown.

### Replying to a story

As Instagram's replies to a story, a story offers Reply to anyone but its
author who can message them (`grain.social#storyReply`, over each story in
the stories and the archive, gated by `getConvoAvailability`). It opens
`social.grain.chat.getStoryReply` as a sheet over the story: availability
for the story's author (`author`), and the story where the viewer may reply
to it (within its 24 hours, shown to them as `getStory` answers it, not
theirs). Its view (`grain-story-reply.json`) is the conversation with the
author, started by the first reply where there is none, each message sent
there carrying the story (`social.grain.chat.message#story`, its `uri`, an
`at:space/` one for a private account's or a close friends' story, and
`cid`). A view of its own, as HUD's `Messages` `send` writes every field
its record names, so a box cannot attach the story only sometimes.

grain-serve draws the story in `messageView.embed`
(`#storyEmbedView`) only to a reader who may still see it, by `getStory`'s
rules (a close friends' story never reaches anyone off the list), its 24
hours past too, as `getArchive` shows an account's expired stories to
anyone it shows its stories to; where it was deleted, taken down or does
not show to the reader, its `story` is absent, and the bubble says "Story
unavailable". Its push says "Replied to your story" to the story's author.

### Sharing a gallery or a story

As Instagram's Share sheet, a public gallery and a public story offer
Share: a sheet of faces to pick, a line to write and Send, and the page's link to copy or
share elsewhere, to those the app file's `shareSheet` flag is on for, signed
in; to anyone else Share shares the page's link alone. It opens
`social.grain.chat.getShareTargets` with the
subject's at:// URI. It answers the subject as a message carries it
(`embed`): a gallery as `social.grain.chat.message#gallery`, its strong
ref; a story as `#story`, its `uri` and `cid`, with `shared` true. It
answers the subject's page (`path`, `profile/<handle>/gallery/<rkey>` or
`profile/<handle>/story/<rkey>`, after `https://grain.social/`), and
Grain's moderation account (`moderation`), as availability does. A
subject that is no public gallery shown to the viewer, no public story
within its 24 hours shown to them, or one of an account either blocks, is
refused (`SubjectNotFound`): a gallery in a pool or a private account's
space, and a close friends' story, are not shared so.

Where the viewer's PDS serves no spaces, `canChat` is false (`noSpaces`)
and no one is offered. Otherwise `targets` lists, up to `limit` (24 by
default, at most 50), the other accounts of the viewer's latest one-to-one
conversations, as `listConvos` shows them, then the accounts they follow,
the latest followed first; with `q`, the accounts whose names match, as
`getCloseFriends` finds them. Each account is listed once, shown, not the
viewer, and one availability says the viewer can message: neither
blocking the other, taking messages from them, and their PDS serving
spaces. One whose PDS is not found is left out. grain-serve reads each
source from its own index, as many again as asked, each account's PDS from
its document as the resolver keeps it (a fresh read of each took seconds),
and whether each PDS serves spaces once, as last found however long ago,
asking again in the background where that has lapsed (asking one takes a
second or more, and a no lasts five minutes, so each sheet opened asked
most again); a PDS never asked is asked then, for at most 1.5 seconds, and
its accounts left out where it has not answered. Each target has its
`actor` (`profileView`) and, where they
have one, their conversation (`convo`, the oldest of one to one, as
availability answers it). The sheet is HUD's `Share` (`grain-share.json`):
Send writes one message to each person picked, the line written as its
text, into their conversation, or starts one with it, as a profile's
Message does.

A shared story reads and pushes as shared, not as a reply:
`#storyEmbedView` has `shared` true, and its push says "Shared a story"
where the message has no text, as a gallery shared so says "Shared a
gallery". Who sees the story is as for a reply: by `getStory`'s rules, its
24 hours past too.

## Moderation

As Bluesky's DMs and atproto's Moderating Spaces guide have it: a member
reports a message, moderators see it in context, and what they decide is
Grain's own, never a label on what a space holds from Grain's public
labeler, which anyone may query and so would learn the record exists.

- Each message's menu has Report on another's message:
  `com.atproto.moderation.createReport` with a
  `social.grain.chat.defs#messageRef` (its `at:space/` URI and CID), as
  `chat.bsky.convo.defs#messageRef` is Bluesky's. grain-serve takes it only
  from an account the conversation shows to, for a message it holds, and
  keeps with the report the message and up to five sent before it and five
  after (`report.messages`), as `chat.bsky.moderation.getMessageContext`
  shows them, so unsending erases nothing a moderator needs. The admin
  methods answer them as `reportView.messages`; `grain admin report <id>`
  prints them, and the MCP tools show them as they show any report, never
  a child-safety one.
- Resolving a message's report takes it down; an admin also takes down a
  message (`#messageRef`), an account's messages in a conversation or the
  conversation itself (`social.grain.chat.defs#convoRef`) with
  `updateSubjectStatus`, or `grain admin takedown <at:space/ address>`.
  Each is a row of `chat_takedown`, which nothing on the network rebuilds,
  hidden at once in every read and push; an account's takedown stays the
  account's, everywhere.
- Grain's moderation account, a dedicated atproto account
  (`moderation.grain.social`, its DID `GRAIN_MODERATION_DID`), is named a
  writer, not a reader, in each conversation as it starts, so that Grain can
  write a `!takedown` label record into the space from its own repo there,
  where the decision lives with the conversation and any app that trusts
  Grain's moderation honours it. grain-serve already honours such labels
  (above). Writing them needs a session as that account holding a space
  write scope: the reference PDS takes space writes from a full access
  token or OAuth (`ACCESS_FULL` in its `auth-scope.ts`), never an app
  password, so it comes as an OAuth grant through grain-serve's
  confidential client, approved once by the owner and kept as a group's
  session is, in a pull of its own. Named at creation, every conversation
  admits it already: none needs its starter to come back.

## Leaving and muting

Each is the account's alone, kept by grain-serve, not as a record: the
space, its member list and the other member's copy are untouched, as
Bluesky's `leaveConvo` and `muteConvo` and Instagram's Delete chat have
it.

- `social.grain.chat.leaveConvo` keeps when the account left
  (`chat_left`) and marks the conversation read. It leaves their
  `listConvos` and `getUnreadCount`, and `getMessages` answers them only
  the messages Grain held after; push of a message Grain held before stops.
  A message Grain holds after, the other member's or their own, brings it
  back, with only what came after: leaving does not stop anyone writing,
  blocking does. Availability still answers the conversation, so writing
  from a profile's Message goes into it rather than starting another.
- `social.grain.chat.muteConvo` (`chat_muted`): no push of its messages,
  and out of `getUnreadCount`, the Messages badge, but still listed, its
  `convoView` `muted`, with its own `unreadCount`. `unmuteConvo` undoes
  it.
- Neither touches moderation: a report is taken from one who left, kept
  with the messages around it, and takedowns hide as before.

Grain's views offer both in the ⋯ of a conversation's bar, beside Block
and Report account (`grain.social#convoMenu`), and in each Messages row's
⋯, where a muted one says Muted. Leave conversation asks first, naming
the other account, then closes the conversation's screen.

Both tables are among what the appview cannot rebuild (AGENTS.md).

## What grain-serve serves

- `social.grain.chat.listConvos`, `getMessages`, `getConvoAvailability`,
  `getStoryReply`, `getShareTargets`, `getUnreadCount`; `updateRead`, read
  state kept in the index for the viewer alone, not as records. A message
  Grain holds new marks the conversation read by its author up to it, as
  writing answers what came before. `leaveConvo`, `muteConvo` and
  `unmuteConvo`, above.
- What changed in the viewer's conversations, in their account's log,
  `social.grain.getLog` (docs/log.md): a message sent or unsent, a
  conversation read, left or muted, its members, and what hides or shows
  it, to each account it showed to before the change or shows to after it
  (left or muted, to the account alone).
- The space reader groups have (atproto-client's, which checks each
  answer's MAC under the writer's `#atproto_kem` key and the copy's LtHash
  against its commit), taken apart from them: a credential per
  conversation, its notify endpoint the groups' (`--groups-url`), an hourly
  read of each conversation besides, as "Keeping a copy" has it. Its tests
  cover a conversation deleted and its authority moving to another PDS.
  Reading as a member (`spaces::member`, given the collections a space's
  type holds, here messages alone) and judging what a read failing says
  (`spaces::sync`) are shared with private accounts (`docs/private.md`).
- Push of a new message to the other member, as `push::send` pushes the
  rest.

## Not yet

Group conversations, photos uploaded into a message, push of a reaction,
links and mentions, a push setting of messages' own (`notificationsPref`), deleting
a conversation, writing Grain's `!takedown` labels
into a conversation ("Moderation"), and deleting one's conversations with
one's account: `getAccountDeletionPlan` plans `applyWrites` deletes in the
account's own repository, a shape with no room for a space, so its
messages in conversations need a plan of their own, as a pool's has
(`getPoolDeletionPlan`).

grain-serve catches up after a lapsed registration by listing the whole
writer set, not from the last `spaceRev` kept: more read than needed, the
same copy. A conversation's member list may name more than one account
besides its authority, each a row of `chat_member`; only availability's
"the oldest conversation between two accounts" takes one of exactly two.
