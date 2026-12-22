# guides

Grain's guides: a static site in [Astro](https://astro.build). It reads the
app's words, colors, fonts and illustrations from `web/`, so it needs no copy
of them.

```sh
cd guides && npm install
npm run dev      # as you write, with no search
npm run build    # dist/, with its search index
```

## Writing a guide

A guide is `src/content/guides/<slug>.mdx`. Its head:

```yaml
title: Share a gallery
description: One sentence, under the title and in search results.
topic: sharing   # sharing, finding, people, privacy or account
order: 1         # its place in the topic
try: https://grain.social/   # optional: the Try it on Grain button
```

Name a button or a screen by its word's key in `web/words/grain.social/en.json`,
never by typing it:

```mdx
Press <W k="shell.action.label" />.
```

It changes when the app does, and a key the app no longer has fails the build.

Some buttons are HUD's own, such as a story's stickers or Add account, and are
not in that file. Describe them where you can, and look at them again when
`@hud/renderer` moves.

An ordered list under a heading is drawn as numbered steps: start each with a
line in bold.

Each heading links to itself: press it for the section's address, such as
`/edit-your-profile/#your-links`. The address comes from the heading's words,
so rewording one breaks links to it.

Show the screen as well as saying it. `src/components/` has pictures a guide
can use without importing them, drawn with the same words: `Panel` for a
settings screen, `FeedPage` for a camera's, a place's or a hashtag's page, and
one each for a new gallery, alt text, camera data, a story, a Bluesky post and
signing in.

A link to a guide shows its title beside a drawing: `src/lib/share.ts` makes
the picture as the site is built, at `/share/<slug>.jpg`. Draw a new guide its
own in `src/lib/drawings.ts`, from the shapes the others use and the people in
`src/lib/people.ts`; until then it has the groups page's.

The groups page is made of the app's own words alone. What's new is
`src/content/news/<slug>.md`.

The site is in English. A reader's browser translates it.

## Checks

`.knotless/workflows/guides.yml` type-checks and builds the site, and keeps
pictures of its pages (`shots.mjs`) with the run.

## Deploying

`.knotless/workflows/guides-deploy.yml` puts main at guides.grain.social, on
Cloudflare Pages, once that check passes.
