# The account log

`social.grain.getLog` answers what is addressed to the viewer that changed
since a cursor, the oldest first, as Bluesky's `chat.bsky.convo.getLog`
does for its chat, but for the whole account. A client polls it with the
cursor it was last given (or, later, streams it), to know which screens
and counts to read again. HUD's app event source is that client: one loop
per signed-in account, while the page or app is shown.

An entry is a hint, never content. The client reads what it names again
through the methods it already calls, which keep their own rules: mutes,
blocks and preferences apply there.

**The rule: the log holds what is addressed to the account. What goes to
everyone, as a gallery in a feed, is never in it.**

## What is in it

grain-serve writes each entry as the index learns of the change, in the
same transaction, a row of `account_log` (`crates/grain-serve/src/index/log.rs`)
for each account it concerns.

Its conversations (`social.grain.chat.defs`, docs/chat.md):

- `#logMessage`: a message sent or unsent (its `author`, and `deleted` for
  one unsent). Only one that counts, once for each read that finds any.
- `#logReaction`: a reaction to a message was made or taken back.
- `#logRead`: the account marked the conversation read (`updateRead`), to
  it alone.
- `#logMembers`: the conversation began, or who is in it changed.
- `#logHidden`: it or something in it was hidden or shown again:
  - its `!takedown` labels;
  - an admin's takedown in it (`chat_takedown`) or of an account in it;
  - an account in it gone from its host or back;
  - a block between two in it;
  - its authority's PDS refusing Grain or reading again;
  - its forgetting.
- `#logLeaveConvo`: the account left it (`leaveConvo`), to it alone.
- `#logMuteConvo`, `#logUnmuteConvo`: the account muted it or unmuted it
  (`muteConvo`, `unmuteConvo`), to it alone, where that changed anything.

Each of the others goes to the accounts the conversation showed to before
the change or shows to after it, by the rules "What Grain shows of it"
keeps (docs/chat.md), as they stood then. No one is told of a conversation
that never showed to them, such as one from an account they take no
messages from. One who left it is still told of its messages, as a message
held after brings it back to their list. A follow, or a `chatPref`
changed, that shows a conversation is not logged: it is the account's own
doing, and its client reads again after it.

Its notifications (`social.grain.notification.defs`):

- `#logNotification`: a record new to the index notified the account, or a
  group made a notice for it. It carries the record's `uri` and the
  notification's `reason`, as `listNotifications` has them. It goes to the
  recipient alone, and only where `listNotifications` would list it then
  (`union(Of::Record, Way::InApp)`): an author they muted or block, or a
  kind they turned off, is not logged. A favorite or comment a read of a
  private account's space keeps new (docs/private.md) is logged so too,
  by its `at:space/` URI (`private_union`), in the transaction that keeps
  it; one read again, already held, is not. A follow of a private account
  not yet approved is logged with the reason `follow-request`; approving
  it logs no notification.
- `#logNotificationsSeen`: the account marked its notifications seen
  (`updateSeen`), for its other clients to count them again.

A record deleted, as a favorite taken back, is not logged: the count it
lowers is read again with the next entry, or the next time the screen is
read.

Its private accounts' spaces (`social.grain.getLog#logSpace`, carrying the
account, `did`): what one holds or whom it shows to changed, in the
transaction that changes it:

- a record of the account's, or a favorite or comment there, kept anew,
  changed or dropped by a read of the space;
- its member list changed (a follower approved or removed), or it was
  held for the first time;
- its `!takedown` labels changed;
- it hidden by its authority's PDS refusing Grain, shown again by a read
  after, or forgotten;
- whom it shows to changed from outside it (`index::log::Spaces`): a
  follow or unfollow, a block or unblock, between the account and
  another (the space of each of the two Grain holds), a denial of a
  request (the denying account's), or an account taken down or put back
  by an admin, or gone from its host or back (Jetstream's `#account`):
  that account's own space, and each space it is a member of, where its
  favorites and comments hide or show, logged there whatever changed.

Each goes to the accounts the space showed to before the change or shows
to after it, by the rules docs/private.md's "What Grain shows of it"
keeps (`index::private::sees`): the account itself and the approved
followers it shows to, never one it never showed to. A refusal or a
forgetting, and a change from outside the space but an account's status
in a space it is a member of, is logged only where it changed whom the
space shows to. A follow or block between two accounts neither of which
has a space Grain holds costs one indexed lookup of `private_space`.

## Cursor and gap

- `rev`, an entry's place, is one number for the whole log, never used
  twice: pruning keeps the newest row.
- The cursor answered is past the last entry answered or, where none are
  left, the log's newest place, whoever's entries those were. Without a
  cursor, `getLog` answers no entries and the cursor of now.
- Entries are kept a week (`KEPT`), pruned every hour
  (`index::log::start`). A cursor before the oldest kept, or past the
  newest (an index restored from a backup), is answered `gap: true`, no
  entries and the cursor of now: the client reads everything again.

## Not yet

A `wait` parameter, answering once an entry comes or a time passes (a long
poll), or a stream resuming from the cursor. Either can be added to the
lexicon without changing its entries, and polling stays the fallback.
