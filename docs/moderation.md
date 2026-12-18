# Automatic moderation

grain has one operator, who cannot watch the queues. So grain acts on its
own, at once, and every action it takes is readable and undone through
grain's MCP server (`crates/grain-mcp`) and the admin XRPC it calls. The
code is `crates/grain-serve/src/automatic.rs` and
`crates/grain-serve/src/index/automatic.rs`.

## What grain does

Every action is a label of grain's labeler with a reason (`label.reason`,
null for a person's label), so the reads already know what it means.

- **Classifiers** label stories and photos `porn`, `sexual` or `nudity`
  (`<classifier>: <signal> <score>`), and bridged accounts' posts `spam`
  (`bridged`). A story in a private account's space is labelled in
  `private_content_label`, which is never served.
- **A threshold of reports.** A gallery, story, photo or comment reported
  by 3 established accounts within 24 hours, in reports still open, gets
  `!hide` (`report-threshold: …`): out of every list until a person
  decides. An account is established when the index has held its Grain
  profile for 30 days, it wrote a gallery, story or comment, favorited or
  followed, it is not taken down or gone, grain's labeler has no label
  on it, and neither it nor the record's author blocks the other.
  Reports about the safety of a child never count, and nothing of an
  account with any is acted on.
- **Repeat offenders.** An account whose records grain labelled `porn` or
  `sexual` automatically 3 times within 7 days, labels still standing, is
  labelled `sexual` itself (`repeat-offender: 3 of its records posted
  within 7 days labelled porn or sexual`), which hides what it posts from
  anyone with adult content off, and grain files a report of it for a
  person. Only records posted within those days count, by their own
  `createdAt`, not when grain indexed or labelled them: an account
  importing its back catalogue, labelled within minutes of joining, has
  posted none of it lately. A record whose `createdAt` is in the future or
  not a datetime counts from when the index first held it (`indexed_at`),
  and a label on a record the index no longer holds from when it was
  given. A loop reads grain's new labels each minute (`stream_cursor`
  `automatic:labels`). Private spaces' labels do not count.
- **Known CSAM** holds a record by a report with `hold` set
  ([csam.md](csam.md)), which only a person decides.

The environment sets the thresholds, each a whole number, `0` turning its
rule off: `GRAIN_AUTO_HIDE_REPORTS` (3), `GRAIN_AUTO_HIDE_HOURS` (24),
`GRAIN_AUTO_ESTABLISHED_DAYS` (30), `GRAIN_AUTO_REPEAT_LABELS` (3),
`GRAIN_AUTO_REPEAT_DAYS` (7).

## Reading and undoing it

`social.grain.admin.listAutomaticActions` lists every action, newest
first, by kind (`classifier`, `reportThreshold`, `repeatOffender`,
`bridged`, `csamHold`) and time (`since`, `until`), each `standing`,
`negated` or `confirmed`, with the open report that confirms it.
`social.grain.admin.listReports` lists what waits on a person, by kind
(`report`, `appeal`, `hold`) and time.

- **Undo**: negate the label (`negateLabel`; MCP `label` with `negate`).
  Neither rule gives a label grain ever gave or negated on its subject
  again, so a negation sticks; grain's own reports asking for it are
  dismissed with it.
- **Confirm**: resolve its report (`resolveReport`). A threshold's `!hide`
  is then the person's too; dismissing the last open report on its subject
  shows it again.

Over MCP these are `list_automatic_actions`, `list_reports`, `label` and
`resolve_report`. A known-CSAM hold, and any action on an account with a
child-safety report or label, is shown by its ids, state and dates alone,
and acting on it is refused: a person uses `grain admin`.
