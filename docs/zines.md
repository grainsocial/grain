# Zines

A zine is photos an account already posted, laid out over a cover and spreads
as a small magazine's are. This is the design, and how far it is built.

## Where it shows

On its author's profile, as a row of covers above the grid, hidden until there
is one; on a page of its own, where it is read; and on a story, where its
author shares it to theirs. Not in any feed: a zine's photos were mostly in
one already.

A story can hold it with no change to its record: the cover is drawn into the
story's picture, and a link over it (`social.grain.story#link`) names the zine
by its `uri`, as one names a gallery.

## The shape

A zine is a record of its own, `social.grain.zine`, beside galleries and not
in place of one: its title, its cover, its spreads in order, the face its words
are set in (`font`), its self-labels and when it was made. It uploads nothing. Each photo on it is a
`com.atproto.repo.strongRef` to a `social.grain.photo` of its author's.

Each sheet (the cover, one page; a spread, two facing) is kept as it was laid
out: the paper's color, and the photos and words on it, each where it sits.
Positions are ten-thousandths of the sheet's width and height, as atproto's
records hold no fractions. So any app can draw a zine, and one made today
reads the same after Grain changes how it lays them out. `madeWith` says what
style laid a sheet out (`skate/paper`), as a hint for offering more like it:
nothing needs it to draw the sheet.

The alternative was to keep the styles' names and lay the photos out as the
zine is read. It is smaller, but a change to a style would redraw everyone's
old zines, and every app would need every style.

## Styles

A style is a function from some photos to a sheet. A look is a set of styles
with their papers and type. The first is Skate, after old skateboarding
magazines, with 30 styles, four or more for each count of photos a spread
takes. One style varies by its paper, by flipping left and right, and by which
photo is large. Shuffle draws many zines, scores them and gives one of the
best, keeping the photos in the order they were taken, each spread in another
style. A tap on a spread gives it its next style, and its own buttons step back
and on through them, take a photo from or give one to the nearest spread that
can, and swap which photo goes where. A tap on the cover gives another. Nobody
places anything by hand.

A zine's words are set in one face: Heavy (Syne, Grain's display face), or
Poster, Hand-cut, Typewriter or Marker (Anton, Bangers, Special Elite and
Permanent Marker, declared in `grain.social.json`'s fonts). The record keeps
its name, and its words' sizes already fit it.

## What a zine may draw

A zine's sheets can cover no one photo with a warning, so `zineView.photos`
leaves out what would need one (`photos_sql` in `read/zine.rs`):

- a photo that is not the zine's author's, deleted, or taken down;
- one Grain labelled, or a labeler it follows gave a label that hides;
- one in a gallery of the author's that carries such a label, or one of the
  author's own.

Where one is left out the paper shows. The sheets are answered as the record
has them, so a reader draws only the photos that are in `photos`.

A zine's own labels work as a gallery's do: those that hide leave it out of
lists, and the rest are in its `labels`.

## The flag

All of it is behind HUD's `zines` flag, which people turn on for themselves in
Settings' Beta features (`optIn`). grain-serve keeps zines whatever the flag
says, and shows an account's only where the flag is on for its author, so
turning it off hides them at once, shared links and stories' links with them,
and loses nothing. A zine shown reads the same to anyone, signed in or not,
whatever the flag is for them: the views gate on the viewer only what makes or
edits one (the maker, Make a zine, Edit zine) and the covers on a profile.

## Built

- The lexicons: `social.grain.zine`, `getZine`, `getZines`, and what they need
  in `social.grain.authFull`.
- grain-serve keeps zines (`zine`, V51) and answers the two reads. A profile
  (`getProfile`) has its latest 20 covers as `zines`, less any labelled, and a
  story's link may name a zine as it does a gallery.
- HUD draws one (`Zine`) and makes one (`ZineMaker`), shuffle, styles and
  sharing among it (HUD's `web/renderer/src/tree/zine/`): to a story, its
  cover drawn into the story's picture; to Bluesky, a post of its title over
  its link with the cover and up to its first nine spreads as a gallery
  (`app.bsky.embed.gallery`, ten pictures at most); and as a PDF, a page a
  sheet, drawn in the browser.
- The screens, behind the flag: the covers on a profile (`grain-app.json`), a
  zine to read, download as a PDF, share and delete (`grain-zine.json`;
  anyone downloads it, its author alone shares it to a story or Bluesky),
  and "Make a zine" in
  one's own gallery's menu, opening the maker at
  `/profile/{actor}/gallery/{rkey}/zine`. That screen is `grain-zines.json`,
  `getZines`' view: at a gallery it makes a zine of it, and at none it lists
  the account's zines, at `/profile/{actor}/zines`. At `new`
  (`/profile/{actor}/zines/new`, New zine beside the covers on one's own
  profile) it offers every gallery's photos to pick from. Photos kept in a
  space are not offered, as a zine is public.

## Not yet

- Favorites and comments. Their records take any subject already; counting
  them on a zine is not done.
