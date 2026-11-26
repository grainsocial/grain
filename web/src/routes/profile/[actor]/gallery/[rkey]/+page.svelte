<script lang="ts">
  import { createQuery, createInfiniteQuery } from '@tanstack/svelte-query'
  import { galleryQuery, actorFeedQuery } from '$lib/queries'
  import { page } from '$app/state'
  import GalleryMedia from '$lib/components/molecules/GalleryMedia.svelte'
  import GalleryCard from '$lib/components/molecules/GalleryCard.svelte'
  import GalleryMenu from '$lib/components/molecules/GalleryMenu.svelte'
  import GalleryGrid from '$lib/components/organisms/GalleryGrid.svelte'
  import DetailHeader from '$lib/components/molecules/DetailHeader.svelte'
  import CommentSheet from '$lib/components/organisms/CommentSheet.svelte'
  import ExifInfo from '$lib/components/atoms/ExifInfo.svelte'
  import Avatar from '$lib/components/atoms/Avatar.svelte'
  import RichText from '$lib/components/atoms/RichText.svelte'
  import FavoriteButton from '$lib/components/molecules/FavoriteButton.svelte'
  import FavedByFollowing from '$lib/components/molecules/FavedByFollowing.svelte'
  import OGMeta from '$lib/components/atoms/OGMeta.svelte'
  import BskyIcon from '$lib/components/atoms/BskyIcon.svelte'
  import { ArrowLeft, AlertTriangle, Info, MapPin } from 'lucide-svelte'
  import { goto } from '$app/navigation'
  import { relativeTime, profilePath, galleryPath } from '$lib/utils'
  import { snippet, labelsBlockIndexing, galleryJsonLd, atTags } from '$lib/seo'
  import { resolveLabels, labelDefsQuery } from '$lib/labels'
  import type { GalleryView } from '$lib/lexicons/social/grain/gallery/defs.ts'
import type { PhotoView, ExifView } from '$lib/lexicons/social/grain/photo/defs.ts'

  let { data } = $props()

  const actor = $derived(data.actor)
  const rkey = $derived(data.rkey)
  const galleryUri = $derived(data.galleryUri)

  const galleryQ = createQuery(() => galleryQuery(galleryUri))
  const gallery = $derived((galleryQ.data as GalleryView) ?? null)
  const loading = $derived(galleryQ.isLoading)
  const bskyUrl = $derived((gallery as any)?.crossPost?.url ?? null)
  const favedByFollowing = $derived(gallery?.favedByFollowing ?? [])

  // Same fallback chain the card uses, so a gallery reads the same place name
  // in either layout.
  const locationLabel = $derived(
    gallery?.location
      ? (gallery.locationDisplay ?? gallery.location.name ?? gallery.location.value)
      : null,
  )
  const locationHref = $derived(
    gallery?.location && locationLabel
      ? `/location/${encodeURIComponent(gallery.location.value)}?name=${encodeURIComponent(locationLabel)}`
      : null,
  )

  const photos = $derived((gallery?.items ?? []) as PhotoView[])

  // The author's other galleries, from the same feed the profile page shows,
  // so the two share a cache entry. Only the first page is wanted: this is a
  // taste of the rest of the profile, not a second copy of it.
  const MORE_COUNT = 6
  const actorFeed = createInfiniteQuery(() => actorFeedQuery(actor))
  const moreGalleries = $derived(
    ((actorFeed.data?.pages[0]?.items ?? []) as GalleryView[])
      .filter((g) => g.uri !== galleryUri)
      .slice(0, MORE_COUNT),
  )
  const creatorHandle = $derived(gallery?.creator?.handle ?? null)
  let currentIndex = $state(0)
  const currentExif = $derived(photos[currentIndex]?.exif as ExifView | undefined)
  let doFavorite: (() => void) | undefined = $state(undefined)

  let commentSheetOpen = $state(false)

  // The card carried moderation itself; the split renders the media directly,
  // so it has to resolve the same labels. Four outcomes: hide the media behind
  // a warning, blur it, badge it, or nothing.
  const labelDefs = createQuery(() => labelDefsQuery())
  const labelResult = $derived(resolveLabels(gallery?.labels, labelDefs.data ?? []))
  let revealed = $state(false)
  const mediaHidden = $derived(
    (labelResult.action === 'hide' || labelResult.action === 'warn-content') && !revealed,
  )
  // Re-hide when navigating to another gallery, so a reveal cannot carry over.
  $effect(() => {
    void galleryUri
    revealed = false
  })

  // Even with the floor above, a caption like a bare URL plus a hashtag block
  // runs 250px and buries the comments. Clamp it and let the reader opt in.
  let captionEl: HTMLDivElement | undefined = $state()
  let captionExpanded = $state(false)
  let captionOverflows = $state(false)
  $effect(() => {
    // Re-measure when the gallery or the available height changes.
    void galleryUri
    void mediaMax
    if (!captionEl) return
    captionExpanded = false
    captionOverflows = captionEl.scrollHeight > captionEl.clientHeight + 1
  })

  // The photo gets whatever height the viewport can spare. Without this a
  // portrait frame at column width runs past the fold, which is the whole
  // reason this page is a split rather than a card.
  let isSplit = $state(false)
  let mediaMax = $state(560)
  // The row follows the photo, not the metadata: whatever height the media
  // settles at, the column matches it and the comment thread absorbs the
  // difference by scrolling. Without this the caption length decides the
  // layout and short photos get letterboxed to fit it.
  //
  // The photo is capped by height, so at most viewport sizes it is narrower
  // than the column it sits in. Sizing the column to the leftover width left a
  // dead strip of pane beside the photo, so measure the container and derive
  // the column from the photo's own shape instead.
  const SIDEBAR_W = 340
  // The column height must not depend on how much is in it, or posting a
  // comment would grow the column and shift the centred photo under you. It is
  // a function of the photo and the viewport only; the thread scrolls inside
  // it. This floor is what a short landscape frame needs before the clamped
  // caption and the actions leave the thread with nothing.
  const SIDEBAR_MIN_H = 540
  let splitEl: HTMLDivElement | undefined = $state()
  let splitW = $state(0)
  let mediaRatio: number | null = $state(null)
  $effect(() => {
    if (!splitEl) return
    const ro = new ResizeObserver(([e]) => (splitW = Math.round(e.contentRect.width)))
    ro.observe(splitEl)
    return () => ro.disconnect()
  })
  // Fits the photo inside the available box, then hands the column exactly the
  // width it settled at. Null while the ratio is unknown, where the old
  // fill-the-column behaviour is the safe fallback.
  const fit = $derived.by(() => {
    if (!mediaRatio || splitW <= SIDEBAR_W) return null
    // Only the height is derived. The column keeps the full available width for
    // every gallery, so the sidebar sits in the same place whatever the photo's
    // shape, and a portrait is centred in the same space a landscape fills.
    return { h: Math.round(Math.min(mediaMax, (splitW - SIDEBAR_W) / mediaRatio)) }
  })
  $effect(() => {
    const mq = window.matchMedia('(min-width: 900px)')
    const sync = () => {
      mediaMax = Math.max(320, Math.round(window.innerHeight - 150))
      isSplit = mq.matches
    }
    sync()
    window.addEventListener('resize', sync)
    return () => window.removeEventListener('resize', sync)
  })

  function back() {
    if (window.history.length > 1) history.back()
    else goto('/')
  }
</script>

{#if gallery}
  {@const by = gallery.creator.displayName || `@${gallery.creator.handle}`}
  {@const count = photos.length === 1 ? '1 photo' : `${photos.length} photos`}
  <OGMeta
    title="{gallery.title} by {by} on Grain"
    description={snippet(gallery.description) ??
      `${count} by ${by}${locationLabel ? ` in ${locationLabel}` : ''} on Grain.`}
    image="/og/profile/{actor}/gallery/{rkey}"
    imageAlt="{gallery.title}, {count} by {by}"
    url="{page.url.origin}{galleryPath(gallery)}"
    type="article"
    noindex={labelsBlockIndexing(gallery.labels)}
    jsonLd={galleryJsonLd(gallery, page.url.origin, galleryPath(gallery), profilePath(gallery.creator))}
    at={atTags(gallery.uri, gallery.creator.did, photos.map((p) => p.uri))}
  />
{:else}
  <OGMeta title="Gallery on Grain" noindex />
{/if}

{#if loading}
  <p class="state">Loading...</p>
{:else if !gallery}
  <p class="state">Gallery not found</p>
{:else}
  <!-- Below 900px this collapses to the card, which is already the right
       shape for a phone; the split only earns its keep on a wide screen. -->
  <div class="stacked">
    <!-- The split's own back button lives in the metadata column, which is
         hidden here, so the stacked view needs its own header — as it had
         before this page grew a desktop layout. -->
    <DetailHeader label={gallery.title ?? 'Gallery'}>
      {#snippet actions()}
        {#if bskyUrl}
          <a
            class="bsky-link"
            href={bskyUrl}
            target="_blank"
            rel="noopener noreferrer"
            title="View on Bluesky"
          >
            <BskyIcon />
          </a>
        {/if}
      {/snippet}
    </DetailHeader>
    <GalleryCard
      {gallery}
      onCommentClick={() => (commentSheetOpen = true)}
    />
  </div>

  <!-- The floor is a panorama guard, not a layout target: it is the smallest
       height that still fits the author, actions and composer, so it only bites
       on genuinely short frames. Set any higher and ordinary landscape photos
       get a sidebar hanging below them for no reason. -->
  <div
    class="split"
    bind:this={splitEl}
    style:--row-h="{Math.min(mediaMax, Math.max(fit?.h ?? 0, SIDEBAR_MIN_H))}px"
  >
    <div class="media">
      {#if mediaHidden}
        <div class="media-hidden" style:height="{fit?.h ?? 420}px">
          <div class="warning">
            <Info size={16} />
            <span>{labelResult.name}</span>
          </div>
          <button class="warning-show" type="button" onclick={() => (revealed = true)}>
            Show
          </button>
        </div>
      {:else}
        <GalleryMedia
          {photos}
          title={gallery.title}
          bind:currentIndex
          bind:renderedRatio={mediaRatio}
          maxHeight={fit?.h ?? mediaMax}
          obscured={labelResult.action === 'warn-media' && !revealed}
          warnLabel={labelResult.name}
          onShow={() => (revealed = true)}
          onDoubleTap={() => doFavorite?.()}
        />
      {/if}
    </div>

    <aside class="meta">
      <div class="meta-top">
        <button class="icon-btn" type="button" onclick={back} aria-label="Back">
          <ArrowLeft size={20} />
        </button>
        <div class="meta-actions">
          {#if bskyUrl}
            <a class="bsky-link" href={bskyUrl} target="_blank" rel="noopener noreferrer" title="View on Bluesky">
              <BskyIcon />
            </a>
          {/if}
          <GalleryMenu {gallery} />
        </div>
      </div>

      <!-- The location is a sibling of the author link rather than nested in
           it: both are links, and the card only gets away with nesting them
           because it silences the SSR placement check. -->
      <div class="identity">
        <a class="author" href={profilePath(gallery.creator)}>
          <Avatar
            did={gallery.creator?.did ?? ''}
            src={gallery.creator?.avatar ?? null}
            name={gallery.creator?.displayName ?? gallery.creator?.handle}
            size={40}
          />
          <span class="author-text">
            <span class="author-name">{gallery.creator?.displayName || gallery.creator?.handle}</span>
            <span class="author-sub">
              {gallery.creator?.handle ? `@${gallery.creator.handle}` : ''}
              {#if gallery.createdAt}· {relativeTime(gallery.createdAt)}{/if}
            </span>
          </span>
        </a>
        {#if locationHref && locationLabel}
          <a class="location" href={locationHref}>
            <MapPin size={14} />
            <span>{locationLabel}</span>
          </a>
        {/if}
      </div>

      <!-- The title, caption and EXIF, one block, whether or not a comment
           thread is wrapped around them. -->
      {#snippet body()}
        <div class="body">
          <h1>{gallery.title}</h1>
          {#if gallery.description}
            <div
              class="description"
              class:clamped={!captionExpanded}
              bind:this={captionEl}
            >
              <RichText text={gallery.description} />
            </div>
            {#if captionOverflows && !captionExpanded}
              <button class="more" type="button" onclick={() => (captionExpanded = true)}>
                more
              </button>
            {/if}
          {/if}
          {#if labelResult.action === 'badge'}
            <span class="label-badge"><AlertTriangle size={12} /> {labelResult.name}</span>
          {/if}
          {#if currentExif}
            <div class="exif"><ExifInfo exif={currentExif} /></div>
          {/if}
        </div>
      {/snippet}

      <div class="thread">
        <CommentSheet
          open={isSplit}
          inline
          subjectUri={gallery.uri}
          onClose={() => {}}
        >
          {#snippet before()}
            {@render body()}
          {/snippet}
          {#snippet footer()}
            <div class="actions">
              <FavoriteButton
                galleryUri={gallery.uri}
                viewerFav={gallery.viewer?.fav ?? null}
                favCount={gallery.favCount ?? 0}
                countHref={`/profile/${actor}/gallery/${rkey}/favorited-by`}
                bind:favorite={doFavorite}
              />
            </div>
            {#if favedByFollowing.length > 0}
              <div class="faved-by-row">
                <FavedByFollowing
                  people={favedByFollowing}
                  href="/profile/{actor}/gallery/{rkey}/favorited-by"
                />
              </div>
            {/if}
          {/snippet}
        </CommentSheet>
      </div>
    </aside>
  </div>

  {#if moreGalleries.length > 0}
    <section class="more">
      <a class="more-head" href="/profile/{actor}">
        <h2 class="more-title">
          More galleries from
          <strong>{creatorHandle ? `@${creatorHandle}` : 'this account'}</strong>
        </h2>
      </a>
      <GalleryGrid items={moreGalleries} />
    </section>
  {/if}

  <CommentSheet
    open={commentSheetOpen}
    subjectUri={gallery.uri}
    onClose={() => { commentSheetOpen = false }}
  />
{/if}

<style>
  .state {
    text-align: center;
    color: var(--text-muted);
    padding: 48px 16px;
    font-size: 14px;
  }

  .split { display: none; }
  .stacked { max-width: 600px; margin: 0 auto; }

  @media (min-width: 900px) {
    .stacked { display: none; }
    .split {
      display: grid;
      grid-template-columns: minmax(0, 1fr) 340px;
      gap: 0;
      align-items: start;
    }
    /* Deliberately not stretched to --row-h: when the floor is taller than the
       photo, growing the pane would letterbox it. The sidebar simply runs a
       little past the photo instead, which reads better than black bars.
       No backdrop, so the space a narrower photo leaves beside it reads as page
       rather than as bars — and a hairline of rounding cannot show. */
    .media {
      min-width: 0;
      display: flex;
      align-items: center;
      justify-content: center;
      align-self: center;
    }
    /* A definite height, deliberately: see SIDEBAR_MIN_H. Content-sized would
       make the column jump every time a comment is posted. */
    .meta {
      display: flex;
      flex-direction: column;
      gap: 14px;
      padding: 12px 16px 0;
      min-width: 0;
      height: var(--row-h);
      overflow: hidden;
    }
    .thread {
      flex: 1;
      min-height: 0;
      display: flex;
      overflow: hidden;
    }
    .thread :global(.sheet.inline) { width: 100%; }
  }

  .meta-top {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  /* Back stays left; the actions sit right. */
  .meta-top > :nth-child(2) { margin-left: auto; }
  .meta-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .icon-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    margin-left: -6px;
    border: none;
    border-radius: 50%;
    background: none;
    color: var(--text-primary);
    cursor: pointer;
  }
  .icon-btn:hover { background: var(--bg-hover); }
  .bsky-link { color: var(--text-muted); display: flex; padding: 4px; }
  .bsky-link:hover { color: #0085ff; }

  .author {
    display: flex;
    align-items: center;
    gap: 10px;
    text-decoration: none;
    color: inherit;
    min-width: 0;
  }
  .identity { display: flex; flex-direction: column; gap: 8px; }
  .author-text { display: flex; flex-direction: column; min-width: 0; }
  .author-name { font-size: 15px; font-weight: 600; }
  .author-sub { font-size: 13px; color: var(--text-muted); }

  .location {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: 13px;
    color: var(--text-muted);
    text-decoration: none;
    transition: color 0.12s;
  }
  .location span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .location :global(svg) { flex-shrink: 0; }
  .location:hover { color: var(--grain); }

  h1 {
    font-size: 18px;
    font-weight: 700;
    margin: 0 0 4px;
    letter-spacing: -0.01em;
  }
  .description {
    font-size: 14px;
    line-height: 1.55;
    color: var(--text-secondary);
    white-space: pre-wrap;
  }
  .exif { font-size: 13px; }

  /* Mirrors the card's treatment: the warning stands in for the media rather
     than sitting over it, so a hidden gallery shows nothing of the photo. */
  .media-hidden {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    width: 100%;
    padding: 16px;
    border-radius: 8px;
    background: var(--bg-elevated);
  }
  .warning {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-secondary);
    font-size: 14px;
    font-weight: 500;
  }
  .warning-show {
    background: none;
    border: none;
    padding: 0;
    color: var(--grain);
    font-family: var(--font-body);
    font-size: 14px;
    font-weight: 500;
    cursor: pointer;
  }
  .warning-show:hover { text-decoration: underline; }
  .label-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-top: 6px;
    padding: 3px 8px;
    border-radius: 999px;
    background: var(--bg-elevated);
    color: var(--text-secondary);
    font-size: 12px;
    font-weight: 600;
  }
  /* Stacked, this is as tall as the caption and pushes the thread off the
     bottom. The sidebar has the width to run it inline. */
  .exif :global(.exif-info) {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 12px;
  }

  .description.clamped {
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .more {
    margin-top: 2px;
    padding: 0;
    border: none;
    background: none;
    font-size: 13px;
    font-weight: 600;
    color: var(--text-muted);
    cursor: pointer;
  }
  .more:hover { color: var(--text-primary); }

  .actions {
    display: flex;
    align-items: center;
    gap: 16px;
  }

  /* "Favorited by people you follow", under the favorite button it summarizes. */
  .faved-by-row {
    padding-top: 8px;
  }

  .more {
    max-width: 600px;
    margin: 0 auto;
    padding: 24px 0 32px;
  }
  .more-head {
    display: block;
    padding: 0 16px 12px;
    text-decoration: none;
    color: inherit;
  }
  .more-title {
    margin: 0;
    font-size: 14px;
    font-weight: 400;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .more-title strong { font-weight: 700; }
  .more-head:hover .more-title { text-decoration: underline; }
  @media (min-width: 900px) {
    /* The split runs the full 935px column, so the strip below it does too.
       The grid itself stays three across, the same grid as the profile. */
    .more {
      max-width: none;
      margin-top: 8px;
    }
    /* Flush with the column, in line with the photo's left edge above it. */
    .more-head { padding-inline: 0; }
  }
</style>
