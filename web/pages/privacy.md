_Last Updated: December 19, 2026_

## Who this covers

This policy covers Grain at `grain.social`, the Grain apps for iOS and Android, the group host at `groups.grain.social`, and the PDS for `grain.social` handles.

## How Grain works

Grain is built on the [AT Protocol](https://atproto.com/). What you post lives in your own repository on your [PDS (Personal Data Server)](https://atproto.com/guides/glossary#pds-personal-data-server). That server hosts your account: ours if you have a `grain.social` handle, or Bluesky's, or another's. Grain reads the network and keeps an index, a copy of Grain's records, to draw feeds, search, profiles and notifications.

## Public data

Most of what you post on Grain is public: your profile, galleries, photos, stories, favorites, comments, follows and blocks. Anyone can read these records, on Grain and in any other app on the network, and other services may keep copies. When you delete a record, it goes from your PDS and from Grain's index. We can't delete copies that others made. Messages aren't public (see Messages below).

Stories leave the stories row after 24 hours. They stay public at their link, and in your story archive, until you delete them.

Blocks are public records. Mutes are private: only Grain keeps them.

## Members-only galleries in groups

Groups on Grain can keep their galleries members-only. A members-only gallery isn't public, but it isn't end-to-end encrypted either. It is written to the group's pool, a permissioned space, at your own PDS. These can read it: the group's members, your PDS, the group's host, and Grain, once an admin of the group has connected Grain to it. Grain keeps a copy of the pool's records to show them to members. It shows the pictures to members through links that expire within two hours.

Leaving a group, or being removed from it, keeps your galleries in its pool. To delete them, use Delete my galleries here on the group's page.

## Groups and the group host

Groups started on Grain live on our group host, `groups.grain.social`. It keeps each group's profile, rules, roles and members, its invitations, its requests to join (with any message you add), and reports made to the group's admins. A group's admins see these, including who made a report to them. A group's profile is public unless the group shows it to members only.

Before you start a group, Grain checks that your account is at least a week old. The check reads your account's history in the public PLC directory. Grain also checks that we haven't labelled your account as spam.

## Messages

Grain lets you message another account, one to one. A conversation is a permissioned space on the PDS of the person who started it. Each person's messages stay in their own repository in that space, on their own PDS. A message holds its text, and can share a public gallery.

Messages aren't public, but they aren't end-to-end encrypted. They can be read by both people in the conversation, by each person's PDS, by Grain, which every conversation started on Grain names as a reader, and by any other app that either person lets read it. Every conversation started on Grain also names Grain's moderation account as a member that can write in it but not read it, so that Grain's moderators can mark, in the conversation itself, a message that breaks our rules. For end-to-end encrypted messages, use [Germ](https://www.germnetwork.com/): where an account's profile says it takes messages on Germ, Grain shows a Message on Germ button. Germ is a separate service with its own policy, and Grain doesn't see messages sent there.

**What Grain keeps.** To show your conversations and tell you of new ones, Grain keeps a copy of each conversation it can read: who is in it, each message's text and the gallery it shares, and when it was sent. Grain reads each conversation as messages arrive, and again every hour. It also keeps when you last read each conversation, to count what's unread. Only you see that: the other person isn't shown when you read their messages.

**Who can message you.** In Settings > Messages, Who can message you is Everyone, People I follow, or No one, and People I follow until you choose. A conversation someone else starts doesn't show, or notify you, unless you take messages from them or have written in it. If either of you blocks the other, the conversation is hidden from both of you; its messages are kept, not shown. These are Grain's rules: another app that either of you uses shows what it chooses.

**Notifications.** A new message is pushed to the other person's devices through Apple Push Notification service or Google's Firebase Cloud Messaging, with the sender's display name and up to the first 100 characters of the message. There isn't yet a setting for notifications of messages alone; you can turn off Grain's notifications on your device.

**How long Grain keeps them.** Grain keeps its copy of a message until it is deleted from its author's repository, or the conversation itself is deleted. If the person who started a conversation takes Grain out of it, or Grain can no longer read it, Grain stops showing it at once and deletes its copy after 72 hours. The messages of an account that is deactivated or taken down are hidden, and kept until they are deleted.

**Unsending.** You can unsend a message you sent: open its menu and choose Unsend. It is deleted from your repository in the conversation and from Grain's copy, so it's gone for both of you. Another app that already read it may keep its own copy.

**Reporting.** You can report a message someone sent you: open its menu and choose Report. Grain's moderators see the message you reported together with up to five messages sent before it and five after it, from both of you, as Grain held them when you reported it. Grain keeps these with your report even if a message is unsent later. A message, a person's messages in a conversation, or a whole conversation that breaks our rules can be hidden on Grain. Grain keeps that decision itself and never publishes it as a label.

Grain doesn't yet let you delete a conversation, and deleting your account doesn't delete your messages: they stay in your repository in each conversation, and in Grain's copy, until they are deleted there.

## What Grain keeps besides public records

- **Settings:** your pinned feeds, theme, defaults for new uploads, notification settings, and the announcements and invites you dismissed.
- **Mutes:** the accounts and groups you muted.
- **Story views:** which stories you watched, kept for a week.
- **Galleries seen:** which galleries you saw in your feeds, and when, kept for 30 days, so that For You can show you new ones first. No one else on Grain sees this, including the photographer.
- **Notifications:** when you last read them.
- **Messages:** a copy of each conversation Grain can read, and when you last read each (see Messages).
- **Push:** the device token and platform for each device you turn notifications on for (see Notifications below).
- **Reports:** what you reported, the reason you chose, what you wrote, and your account; for a message, it and the messages around it (see Messages).
- **Moderation:** the labels, hides and takedowns we give out, by a person or automatically, the scores described under Moderation below, and a fingerprint of each picture and clip frame checked, also described there.
- **Story clips:** a copy of each clip Grain serves, on Grain's servers, for up to 24 hours (see Video stories below).
- **Usage:** which of Grain's methods your account called each day, kept for 30 days (see Analytics below).

Grain also keeps the Bluesky posts and Bluesky follows of accounts that use Grain. These are public records. We use them to find a gallery's cross-post on Bluesky and to suggest people to follow.

Grain doesn't hold your email address or password, except on our PDS: if you have a `grain.social` handle, the PDS holds the email address and password you signed up with, as any PDS does.

## Signing in and cookies

You sign in at your own PDS. Grain's sign-in server keeps your session so that Grain can act for you: an access token that lasts an hour, and a refresh token that lasts 30 days and is renewed while you use Grain. On the web it sets these cookies, all of them needed for the site to work:

- `__Host-grain-session`: the accounts you're signed in with, for 30 days, renewed as you use Grain.
- `__Host-grain-signin`: a sign-in in progress, for 10 minutes.
- `grain-scheme`: light or dark mode, for a year.

When you type a handle to sign in, your browser or app asks [typeahead.waow.tech](https://typeahead.waow.tech), a service run by others, for matching accounts. Create one takes you to a PDS run by others, which has its own terms and policy.

## EXIF metadata

Grain includes camera data from your photos by default: camera make and model, lens, exposure, aperture, focal length, ISO, flash, and when the photo was taken. It is stored with the photo on the AT Protocol, is public, and Grain keeps it in its index. You can turn it off for new uploads in Settings > Privacy.

Grain re-encodes each photo as it is uploaded, which leaves the file's own metadata, GPS included, behind. You can learn more about the types of metadata commonly embedded in photos at [exiv2.org](https://exiv2.org/tags.html).

## Location data

Grain adds a location to new galleries and stories by default. You can turn it off at any time in Settings > Privacy. When it's on, Grain reads GPS coordinates from your photo's metadata. To name the place, Grain's server sends the coordinates to [OpenStreetMap's Nominatim](https://nominatim.org). The gallery or story then records the place's name, an [H3](https://h3geo.org) cell (an area about 130 metres across), and its address. Depending on the place, the address can include a street, a house number and a postal code. Like the rest of the gallery, this location is public.

We do not collect or track your device location, and the apps don't ask for it. Location comes only from the photos you post.

## Moderation

To help moderators find spam, scams, impersonation and nudity, Grain sends some new content to Clef, [Cloudflare's model on Workers AI](https://developers.cloudflare.com/workers-ai/), to be scored:

- new photos, as a small copy;
- new stories: the picture, with its text and stickers drawn in, and for a clip, three frames from it, as small copies;
- the titles and descriptions of galleries;
- the handles, display names, bios and gallery titles of accounts.

Stories in a private account are scored too: Grain reads them from your account's space to send them.

Grain keeps each score with what was scored. A high score files a report, and a person reviews it.

**Automatic actions.** Some actions happen at once, without a person:

- A photo or story that scores high for nudity or sex is labelled Adult content (`porn`), Sexual content (`sexual`) or Nudity (`nudity`) by Grain's labeler. Each viewer's content filters then hide or cover it: adult and sexual content is hidden from anyone who hasn't turned adult content on, and nudity is covered. A story in a private account gets the same label, but Grain keeps it to itself and never publishes it.
- A new story is held from everyone but you while it is scored, for up to 10 seconds. If scoring takes longer, the story shows, and is scored once it can be.
- A gallery, photo, story or comment reported by 3 established accounts within 24 hours is hidden from everyone until a person decides. Reports about a child's safety are never counted this way.
- An account whose posts are labelled adult or sexual content automatically 3 times within 7 days is labelled Sexual content itself, which hides what it posts from anyone with adult content off.
- Accounts bridged from the fediverse by Bridgy Fed have their posts labelled as spam.

When Grain labels or hides your post or account, you're told in your notifications. Every automatic action can be undone. Each of the first four also goes to a person, who confirms it or undoes it. Nothing of an account reported or labelled for a child's safety is ever scored by a model: a person judges it.

**Contesting a decision.** Open the notification and choose See the moderation of your account. There you can appeal what Grain did to your post or account, for 30 days after, and say why. A person at Grain reviews your appeal, and you're told what they decided. For anything that page doesn't let you appeal, including a story in a private account, write to [support@grain.social](mailto:support@grain.social).

**Labels from Bluesky.** Grain also follows Bluesky's moderation service, reading the labels it publishes. When it takes down, suspends or hides an account or a Grain post, Grain hides it too. When it labels a Grain post or account as adult content, sexual content or nudity, your content filters treat it as they treat Grain's own labels. To contest one of Bluesky's labels, ask Bluesky, or write to us: a decision by Grain's moderators wins over it on Grain.

Grain also checks each new photo, story picture, story text and stickers, story clip and avatar, and those posted before these checks began, against a list of known child sexual abuse material, as described under Who else handles data. Grain's servers compute a fingerprint of the picture (a PDQ hash), and only that fingerprint is sent for the check, never the picture. For a clip, Grain's servers read its first frame and about one a second after, and send a fingerprint of each. A clip isn't played to anyone, or given to Bunny Stream, until every frame has been checked. A picture or clip that matches is hidden at once and reported, and a person reviews it. Grain keeps each picture's fingerprint while a post in its index shows the picture, so that it can check it again as the list grows. What the check found about a picture is kept with its report, for the person who reviews it.

We keep reports, labels, hides and takedowns, including after either account is deleted, so that we can enforce our rules.

## Video stories

A story can be a clip. The clip lives on your PDS, as your photos do. Once it has passed the checks above, Grain gives a copy to Bunny Stream, run by Bunny.net, which converts it for playback and serves it. This includes the clips of private accounts. Until Bunny Stream can play a clip, Grain's servers serve it from a copy they keep on disk. That copy is deleted once Bunny Stream plays the clip, or once the story is deleted or taken down, and after 24 hours at most.

When you delete a story or your account, or a story or account is taken down, Grain deletes its clip at Bunny Stream. A clip isn't deleted there when its story leaves the stories row after 24 hours: it stays, to play in your archive, until you delete the story.

## Notifications

If you turn on notifications in the iOS or Android app, Grain keeps your device's push token and sends notifications through Apple Push Notification service or Google's Firebase Cloud Messaging. A notification gives the other account's display name and what they did, such as favoriting your gallery or commenting on it. It does not include the comment's text. Grain deletes the token when you sign out, when Apple or Google say the device is gone, or when you delete your account.

## Logs

Grain's servers log each request: the page or method asked for, including any search terms, the app or browser asking, your account's DID when you're signed in, the result, and how long it took. They don't log your IP address, cookies, tokens, or what you post. Logs are kept for up to 30 days.

## Analytics

Grain counts how it's used, so we can tell which features people use and whether they work. It runs no analytics or tracking scripts and sets no cookies for this: the counts come from Grain's own servers, as they answer the app.

- Each day, Grain's server counts the requests it answers for each of Grain's methods, and how many failed. These counts name no one.
- When you're signed in, it notes which of Grain's methods your account's DID called each day, such as opening your notifications or the Moderation inbox. That's what lets us count how many people use a feature, rather than how often it's asked for. These notes are deleted after 30 days, leaving only counts.
- It counts what's posted to Grain each day, and how many accounts posted, favorited, commented or followed, from the records in its index. That includes what private accounts share with their followers and the stories shared with close friends, with the favorites and comments on them: only how many, never what they hold.

Only Grain's moderators see these counts, and only as totals: how many accounts did something, never which. They're not shared with or sold to anyone. Deleting your account deletes its notes.

## No ads or tracking

We do not serve ads, use third-party tracking, or sell user data.

## Who else handles data

- **Hetzner** runs our servers.
- **Cloudflare** carries all traffic to `grain.social`, so it handles your IP address. It also runs our DNS, stores the pictures of accounts on our PDS, and scores content for moderation with Workers AI, as described above.
- **Bunny.net** serves pictures through its CDN, stores our backups, and converts and serves story clips through Bunny Stream, as described under Video stories.
- **Bluesky's moderation service** publishes the takedowns and labels that Grain follows, as described under Moderation.
- **Apple** and **Google** deliver push notifications.
- **OpenStreetMap's Nominatim** names the place where a photo was taken.
- **Resend** sends email for accounts on our PDS.
- **typeahead.waow.tech** suggests accounts as you type a handle to sign in.
- **Bluesky** relays the network that Grain reads. Grain also searches for accounts through Bluesky's public API.
- Chad Miller (Grain Social) accesses Shield by Project Arachnid (https://projectarachnid.ca), a program of the Canadian Centre for Child Protection Inc., to facilitate the detection and removal of child sexual abuse material and harmful-abusive material of children and survivors of child sexual abuse on its services. It receives only the fingerprints Grain's servers compute of the pictures checked, never the pictures, as described under Moderation.
- **Germ:** when an account says on its profile that it takes messages on Germ, Grain shows a Message on Germ button. The button opens Germ, a separate service with its own policy.

## How long we keep data

- Records in Grain's index: until they're deleted from your PDS, or your account is deleted.
- Pictures in our CDN: up to a year. We purge them sooner when they're deleted or taken down.
- Story clips at Bunny Stream: until the story is deleted or taken down, or your account is deleted or taken down.
- Copies of story clips on Grain's servers: up to 24 hours.
- Story views: a week.
- Logs: up to 30 days.
- Which methods your account called each day: 30 days. The counts made from them, which name no one: kept.
- Backups: taken nightly and kept for 14 days.
- Picture fingerprints: while a post in Grain's index shows the picture.
- Reports, labels, hides, takedowns and moderation scores: kept, as described under Moderation.

## Deleting your account

Settings > Account > Delete account deletes every Grain record from your PDS. Grain then forgets what it indexed from your account, along with your settings, notification state, push tokens, mutes, story views and the methods it called.

Deleting your Grain account doesn't delete:

- your atproto account, or other apps' data in it, including posts you cross-posted to Bluesky;
- members-only galleries in groups (delete them first with Delete my galleries here on each group's page), or your memberships and requests at the group host;
- your messages, in each conversation and in Grain's copy (see Messages);
- reports, labels, takedowns and moderation scores;
- backups, for up to 14 days;
- copies that other services made.

To delete your atproto account itself, ask your PDS. If you have a `grain.social` handle, write to us.

## Your choices

You can change what your uploads include in Settings > Privacy, change notifications in Settings > Notifications, and delete any gallery, story or comment, or your whole account. Your data is in your own repository, so any AT Protocol tool can export it or move it to another PDS.

## Children's privacy

Grain is not directed at children. You must be at least 13 years old to use Grain, or older where your jurisdiction sets a higher minimum. We remove accounts we determine to belong to someone below that age. See [Child safety standards](/support/child-safety).

## Changes to policy

This policy may be updated. The date at the top shows the last change. Material changes will be communicated via the app or site.

## Contact

For privacy questions, contact us at [support@grain.social](mailto:support@grain.social).
