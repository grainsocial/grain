//! grain's server. It answers atproto's health check and its DID
//! document ([`did`]),
//! `social.grain.sync.refreshRecords` and its deprecated
//! `indexRecords` ([`sync`]), the queries that read
//! the index alone ([`read`]), what an account has seen of its
//! notifications ([`notification`]) and the devices they are pushed to
//! ([`push`]), the stories it watched ([`story`]), muting ([`graph`]),
//! moderation ([`moderation`]), permissioned spaces ([`spaces`]), groups
//! ([`groups`]) and vouching for people to start them ([`admission`]),
//! one-to-one conversations ([`chat`]),
//! what goes with a gallery ([`gallery`]), accounts
//! that go ([`accounts`]), draws the cards links unfurl into ([`og`]),
//! streams stories' clips until Bunny Stream plays them ([`clip`]),
//! and serves the apps' OAuth client document ([`apps`]); what it does
//! not answer is not found.
//! Off the path of any request, its classifiers score what
//! arrives for moderators to review ([`classify`]), its CDN is warmed
//! with what arrives and purged of what goes ([`edge`]), stories'
//! clips are given to Bunny Stream to play ([`video`]), what the labelers
//! it follows take down is hidden ([`labeler`]), and accounts whose
//! records it labelled often are labelled themselves ([`automatic`]).

pub mod accounts;
pub mod admission;
pub mod apps;
pub mod automatic;
pub mod backfill;
pub mod cdn;
pub mod chat;
pub mod classify;
pub mod clip;
pub mod csam;
pub mod describe;
pub mod did;
pub mod edge;
pub mod flags;
pub mod gallery;
pub mod graph;
pub mod groups;
pub mod index;
pub mod interactions;
pub mod jetstream;
pub mod labeler;
pub mod moderation;
pub mod notification;
pub mod og;
pub mod preferences;
pub mod private;
pub mod push;
pub mod query;
pub mod read;
pub mod spaces;
pub mod status;
pub mod story;
pub mod sync;
pub mod telemetry;
pub mod usage;
pub mod video;
pub mod viewer;
pub mod xrpc;

use anyhow::{Context, bail};
use axum::http::StatusCode;
use axum::{Json, Router, routing::any, routing::get, routing::post};
use grain::env::Ctx;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

/// Where the server listens unless `--listen` says.
pub const LISTEN: &str = "127.0.0.1:2600";

/// The flags `grain-serve` takes, each with a value. An empty value is
/// as if the flag were not given, so that a setting left unset turns its
/// part off: `--jetstream "$GRAIN_JETSTREAM"`.
pub const FLAGS: &[&str] = &[
    "--listen",
    "--index",
    "--public-url",
    "--jetstream",
    "--backfill",
    "--backfill-mirror",
    "--backfill-skip",
    "--backfill-concurrency",
    "--cdn",
    "--group-pictures",
    "--groups-url",
    "--site-url",
    "--connect-url",
    "--cdn-warm",
    "--bunny-api",
    "--bsky-appview",
    "--apns-key-id",
    "--apns-team-id",
    "--apns-topic",
    "--apns-url",
    "--fcm-project-id",
    "--clef-model",
    "--clef-url",
    "--describe-model",
    "--describe-url",
    "--classify-galleries",
    "--check-index",
    "--metrics",
    "--group-host-url",
    "--group-host-did",
    "--founder-age-days",
    "--hud-url",
    "--hud-did",
    "--bunny-stream-api",
    "--arachnid-url",
    "--labelers",
    "--clip-wait-ms",
];

/// What `grain-serve` says of its flags when given one it does not take.
pub const USAGE: &str = "usage: grain-serve [--listen <addr>] [--index <file>] [--public-url <https://host>] [--jetstream <wss://host>] [--backfill <https://directory>[,...]] [--backfill-mirror <https://mirror>] [--backfill-skip <host>[,...]] [--backfill-concurrency <n>] [--cdn <https://imgproxy>] [--group-pictures <https://host>] [--groups-url <https://host>] [--site-url <https://host>] [--connect-url <https://host>] [--cdn-warm <n>] [--bunny-api <https://api>] [--bsky-appview <https://appview>] [--apns-key-id <id>] [--apns-team-id <id>] [--apns-topic <bundle id>] [--apns-url <https://apns>] [--fcm-project-id <id>] [--clef-model <model>] [--clef-url <url>] [--describe-model <model>] [--describe-url <url>] [--classify-galleries <n>] [--check-index <file>] [--metrics <addr>] [--group-host-url <https://host>] [--group-host-did <did>] [--founder-age-days <n>] [--hud-url <http://host>] [--hud-did <did>] [--bunny-stream-api <https://api>] [--arachnid-url <https://host>] [--labelers <did>[=<value>+...][,...]] [--clip-wait-ms <n>]
environment: GRAIN_ADMIN_DIDS, GRAIN_MODERATION_DID, GRAIN_CDN_KEY, GRAIN_CDN_SALT, BUNNY_API_KEY, BUNNY_STREAM_LIBRARY, BUNNY_STREAM_KEY, BUNNY_STREAM_CDN, BUNNY_STREAM_TOKEN_KEY, BUNNY_STREAM_WEBHOOK_SECRET, GRAIN_APNS_KEY_FILE, GRAIN_FCM_KEY_FILE, CLOUDFLARE_ACCOUNT_ID, CLOUDFLARE_AI_TOKEN, ARACHNID_SHIELD_USERNAME, ARACHNID_SHIELD_PASSWORD, GRAIN_AUTO_HIDE_REPORTS, GRAIN_AUTO_HIDE_HOURS, GRAIN_AUTO_ESTABLISHED_DAYS, GRAIN_AUTO_REPEAT_LABELS, GRAIN_AUTO_REPEAT_DAYS, GRAIN_AUTO_SURE_EXPLICIT, GRAIN_AUTO_SURE_SEXUAL, RUST_LOG";

/// What the server is set to do, from its flags ([`FLAGS`]) and, for
/// secrets, key files and who its admins are, its environment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// `--listen`: where the server listens. None is [`LISTEN`].
    pub listen: Option<String>,
    /// `--index`: the index's file. None keeps no index.
    pub index: Option<PathBuf>,
    /// `--public-url`: where the server is reached, which names its DID
    /// ([`service_did`]). None has no DID, and takes no service tokens.
    pub public_url: Option<String>,
    /// `--backfill` and the rest ([`backfill::Config::given`]): how to
    /// backfill the index. None, as tests and dev run, reads no repos.
    pub backfill: Option<backfill::Config>,
    /// `--jetstream`: the Jetstream to feed the index from, such as
    /// [`jetstream::DEFAULT`]. None follows none, as tests and dev run.
    pub jetstream: Option<String>,
    /// `--cdn`, and `GRAIN_CDN_KEY` and `GRAIN_CDN_SALT` from the
    /// environment: grain's imgproxy, and the hex key and salt it signs
    /// paths with ([`cdn::Cdn`]). None draws images from Bluesky's CDN.
    pub cdn: [Option<String>; 3],
    /// `--group-pictures`: where clients fetch the pictures of groups'
    /// spaces, which grain-serve draws itself ([`spaces::picture`]), and
    /// stories' clips it streams ([`clip`]): its public URL unless this
    /// names another address of it.
    pub group_pictures: Option<String>,
    /// `--groups-url`: where group hosts and browsers reach grain-serve
    /// for groups ([`groups::Groups::url`]): its group client's document,
    /// connecting a group, and hearing of its spaces' changes. Its public
    /// URL unless this names another address of it.
    pub groups_url: Option<String>,
    /// `--site-url`: where people browse Grain's pages, which an admin
    /// returns to from connecting a group ([`groups::Groups::site`]): its
    /// public URL unless this names another, as a dev shell is.
    pub site_url: Option<String>,
    /// `--connect-url`: where browsers reach grain-serve to connect a
    /// group ([`groups::Groups::browser`]), over https as a view's link
    /// must be: `--groups-url` unless this names another address of it.
    pub connect_url: Option<String>,
    /// `--cdn-warm`: how many requests warm grain's own CDN at once with
    /// what arrives ([`edge`]). None is [`edge::AT_ONCE`]; 0 warms none.
    pub cdn_warm: Option<usize>,
    /// `BUNNY_API_KEY` from the environment, and `--bunny-api`, None
    /// being [`edge::BUNNY_API`]: the API that purges grain's own CDN, Bunny,
    /// of what goes ([`edge`]). With no key, it is purged of nothing.
    pub purge: Option<edge::Purge>,
    /// `--bsky-appview`: the Bluesky appview whose typeahead
    /// `searchActorsTypeahead` fills out its own with, such as
    /// [`read::search::BSKY_APPVIEW`]. None asks none, as tests and dev
    /// run.
    pub bsky_appview: Option<String>,
    /// `GRAIN_ADMIN_DIDS`, from the environment: the DIDs of the accounts
    /// that moderate, separated by commas or spaces ([`moderation`]).
    pub admins: Vec<String>,
    /// `GRAIN_MODERATION_DID`, from the environment: Grain's moderation
    /// account, which each conversation's starter names a writer in it,
    /// for Grain's moderators to label what breaks Grain's rules there
    /// ([`chat`]), and whom a moderator's decision is credited to in the
    /// notifications it tells ([`read::notification`]). None names none:
    /// conversations start with no moderation account in them, as
    /// [`Settings::warn`] says, and decisions are grain's own DID's.
    pub moderation: Option<String>,
    /// `GRAIN_APNS_KEY_FILE` and `GRAIN_FCM_KEY_FILE` from the
    /// environment, and `--apns-*` and `--fcm-*`
    /// ([`push::Config::given`]): the services notifications are pushed
    /// by. With neither key file, as tests and dev run, none is pushed.
    pub push: push::Config,
    /// `CLOUDFLARE_ACCOUNT_ID` and `CLOUDFLARE_AI_TOKEN` from the
    /// environment, and `--clef-*` ([`classify::clef::Config::given`]):
    /// Clef, for the classifiers to ask. None asks no model, and only
    /// bridged accounts' posts are labeled.
    pub clef: Option<classify::clef::Config>,
    /// `CLOUDFLARE_ACCOUNT_ID` and `CLOUDFLARE_AI_TOKEN` from the
    /// environment, Clef's, and `--describe-*`
    /// ([`describe::Config::given`]): the vision model that writes photos'
    /// alt text ([`describe`]). None describes none.
    pub describe: Option<describe::Config>,
    /// `--classify-galleries`: how many galleries from before it started,
    /// the newest first, the gallery classifiers score as it starts
    /// ([`classify::Classify::sweep`]). None scores none.
    pub classify_galleries: Option<usize>,
    /// `--check-index`: only check that the index at this path is of this
    /// build's tables, so that starting would leave it as it is
    /// ([`check_index`]), and serve nothing.
    pub check_index: Option<PathBuf>,
    /// `--metrics`: where `/metrics` and `PUT /log` are answered, apart
    /// from the rest ([`telemetry::admin`]). None answers them nowhere.
    pub metrics: Option<String>,
    /// `--group-host-url`: the group host grain vouches for people to
    /// start groups on ([`admission`]), where its console is. None
    /// vouches for no one.
    pub group_host: Option<String>,
    /// `--group-host-did`: the group host's DID, an admission's `aud`.
    /// None is the `did:web` of `--group-host-url`.
    pub group_host_did: Option<String>,
    /// `--founder-age-days`: how old, in days, an account must be before
    /// grain vouches for it. None is [`admission::OLD_DAYS`].
    pub founder_age_days: Option<u64>,
    /// `--clip-wait-ms`: how long `refreshRecords` waits, from when it is
    /// called, for the clips of the stories it is told of to be checked,
    /// in milliseconds ([`sync`]). None is [`clip::WAIT`]; 0 waits not.
    pub clip_wait: Option<std::time::Duration>,
    /// `--hud-url` and `--hud-did`: the HUD that keeps Grain's feature
    /// flags, which grain-serve reads ([`flags`]). None gates nothing.
    pub hud: Option<flags::Hud>,
    /// `--labelers`: the labelers whose takedowns grain honours, separated
    /// by commas, each a DID with, after `=`, the values grain takes of
    /// it joined by `+` ([`labeler::Labeler::parse`]). None honours none.
    pub labelers: Vec<labeler::Labeler>,
    /// `ARACHNID_SHIELD_USERNAME` and `ARACHNID_SHIELD_PASSWORD` from the
    /// environment, both or neither, and `--arachnid-url`
    /// ([`csam::arachnid::Config::given`]): Arachnid Shield, which images'
    /// PDQ hashes are checked with against known CSAM ([`csam`]).
    /// None checks none.
    pub arachnid: Option<csam::arachnid::Config>,
    /// `BUNNY_STREAM_*` from the environment, and `--bunny-stream-api`
    /// ([`video::Library::given`]): the Bunny Stream library stories'
    /// clips are given to, to play. None gives it nothing: a story with a
    /// clip is its cover.
    pub videos: Option<video::Library>,
    /// `GRAIN_AUTO_*` from the environment ([`automatic::rules`]): when
    /// grain hides what is reported and labels accounts of its own.
    pub automatic: automatic::Rules,
}

/// `grain-serve`'s settings, from its arguments, the first being the
/// program's name, and its environment ([`Settings::parse`]).
pub fn parse_args(args: &[String]) -> Result<Settings, String> {
    Settings::parse(args, |name| std::env::var(name).ok())
}

impl Settings {
    /// The settings `args` give, the first being the program's name, with
    /// what is kept in the environment read by `env`; the usage, saying
    /// what was wrong, for arguments it does not take.
    pub fn parse(
        args: &[String],
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Settings, String> {
        let mut flags = std::collections::HashMap::new();
        let mut it = args.iter().skip(1);
        while let Some(flag) = it.next() {
            let Some(name) = FLAGS.iter().find(|name| **name == flag.as_str()) else {
                return Err(format!("unexpected {flag}\n{USAGE}"));
            };
            let value = it.next().cloned().ok_or(format!("{flag} takes a value"))?;
            flags.insert(*name, value);
        }
        // A flag by its name, a variable by its own, as given; and either
        // empty as unset, for all but what tells the two apart.
        let given = |name: &str| match name.starts_with("--") {
            true => flags.get(name).cloned(),
            false => env(name),
        };
        let get = |name: &str| given(name).filter(|v| !v.is_empty());
        let url = |name: &str| get(name).map(|url| url.trim_end_matches('/').to_string());
        Ok(Settings {
            listen: get("--listen"),
            index: get("--index").map(PathBuf::from),
            public_url: get("--public-url"),
            backfill: backfill::Config::given(given)?,
            jetstream: get("--jetstream"),
            cdn: [get("--cdn"), get("GRAIN_CDN_KEY"), get("GRAIN_CDN_SALT")],
            group_pictures: url("--group-pictures"),
            groups_url: url("--groups-url"),
            site_url: url("--site-url"),
            connect_url: url("--connect-url"),
            cdn_warm: match get("--cdn-warm") {
                Some(n) => Some(n.parse().map_err(|_| "--cdn-warm takes a number")?),
                None => None,
            },
            purge: get("BUNNY_API_KEY").map(|key| edge::Purge {
                api: url("--bunny-api").unwrap_or_else(|| edge::BUNNY_API.into()),
                key,
            }),
            bsky_appview: url("--bsky-appview"),
            admins: get("GRAIN_ADMIN_DIDS")
                .unwrap_or_default()
                .split([',', ' '])
                .filter(|did| !did.is_empty())
                .map(str::to_string)
                .collect(),
            moderation: get("GRAIN_MODERATION_DID"),
            push: push::Config::given(given),
            clef: classify::clef::Config::given(given),
            describe: describe::Config::given(given),
            classify_galleries: match get("--classify-galleries") {
                Some(n) => Some(
                    n.parse()
                        .map_err(|_| "--classify-galleries takes a number")?,
                ),
                None => None,
            },
            check_index: get("--check-index").map(PathBuf::from),
            metrics: get("--metrics"),
            group_host: url("--group-host-url"),
            group_host_did: get("--group-host-did"),
            founder_age_days: match get("--founder-age-days") {
                Some(n) => Some(n.parse().map_err(|_| "--founder-age-days takes a number")?),
                None => None,
            },
            clip_wait: match get("--clip-wait-ms") {
                Some(n) => Some(std::time::Duration::from_millis(
                    n.parse().map_err(|_| "--clip-wait-ms takes a number")?,
                )),
                None => None,
            },
            hud: match (url("--hud-url"), get("--hud-did")) {
                (Some(url), Some(did)) => Some(flags::Hud { url, did }),
                (None, None) => None,
                _ => return Err("--hud-url and --hud-did go together".into()),
            },
            labelers: get("--labelers")
                .unwrap_or_default()
                .split(',')
                .filter(|named| !named.is_empty())
                .map(labeler::Labeler::parse)
                .collect::<Result<_, _>>()?,
            arachnid: csam::arachnid::Config::given(given)?,
            videos: video::Library::given(get)?,
            automatic: automatic::rules(get)?,
        })
    }

    /// Starts keeping Grain's feature flags as the HUD these settings name
    /// says ([`flags::start`]), on the runtime this is called on: as
    /// grain-serve, by its DID and `#atproto` key. With no HUD, gates
    /// nothing. Whether it reads them.
    pub fn flags(&self, app: &App) -> anyhow::Result<bool> {
        let Some(index) = &app.index else {
            return Ok(false);
        };
        let hud = self.hud.clone();
        if hud.is_some() && app.admission.key.is_none() {
            bail!("--hud-url needs --public-url, which names grain-serve's DID and key");
        }
        // The key admissions are signed with, its own copy, as the index
        // keeps it ([`admission::KID`]).
        let key = match hud.is_some() {
            true => {
                let made = || groups::private_jwk(&grain::crypto::P256Key::generate());
                Some(groups::from_jwk(&index.oauth_key(admission::KID, made)?)?)
            }
            false => None,
        };
        let iss = app.did.clone().unwrap_or_default();
        flags::start(index.clone(), app.ctx.http.clone(), hud, iss, key)
    }

    /// Says, once as the server starts, what these settings leave out that
    /// is missed later: with no `GRAIN_MODERATION_DID`, conversations
    /// start with no moderation account in them, and nothing admits one
    /// afterwards. Whether it said anything.
    pub fn warn(&self) -> bool {
        if self.moderation.is_some() {
            return false;
        }
        tracing::warn!(
            "GRAIN_MODERATION_DID is not set: conversations start with no moderation account in them"
        );
        true
    }

    /// The backfill these settings ask for, of `app`'s index, for the
    /// caller to run ([`backfill::Backfill::run`]).
    pub fn backfill(&self, app: &App) -> anyhow::Result<Option<Arc<backfill::Backfill>>> {
        let Some(config) = &self.backfill else {
            return Ok(None);
        };
        let index = app.index.clone();
        let index = index.ok_or_else(|| anyhow::anyhow!("--backfill needs --index"))?;
        let backfill = backfill::Backfill::new(index, app.ctx.clone(), config.clone());
        Ok(Some(backfill))
    }

    /// Starts following the Jetstream these settings name into `app`'s
    /// index, on the runtime this is called on; whether there is one.
    pub fn follow(&self, app: &App) -> anyhow::Result<bool> {
        let Some(url) = &self.jetstream else {
            return Ok(false);
        };
        let Some(index) = &app.index else {
            bail!("--jetstream needs --index");
        };
        let timing = atproto_client::stream::Timing::default();
        let (index, ctx, url) = (index.clone(), app.ctx.clone(), url.clone());
        let follow = jetstream::follow(index, url, timing, jetstream::SAVE, Some(ctx));
        tokio::spawn(follow);
        Ok(true)
    }

    /// Starts following each labeler these settings name into `app`'s
    /// index ([`labeler`]), on the runtime this is called on; whether
    /// there is any.
    pub fn honour(&self, app: &App) -> anyhow::Result<bool> {
        if self.labelers.is_empty() {
            return Ok(false);
        }
        let Some(index) = &app.index else {
            bail!("--labelers needs --index");
        };
        let timing = atproto_client::stream::Timing::default();
        for labeler in &self.labelers {
            let (index, ctx, labeler) = (index.clone(), app.ctx.clone(), labeler.clone());
            tokio::spawn(labeler::follow(index, ctx, labeler, timing, labeler::SAVE));
        }
        Ok(true)
    }

    /// Starts pushing what arrives in `app`'s index by the services these
    /// settings name, on the runtime this is called on; whether any is.
    pub fn push(&self, app: &App) -> anyhow::Result<bool> {
        if self.push == push::Config::default() {
            return Ok(false);
        }
        let Some(index) = &app.index else {
            bail!("GRAIN_APNS_KEY_FILE and GRAIN_FCM_KEY_FILE need --index");
        };
        let transports = push::Transports::new(&self.push)?;
        tracing::info!(
            apns = transports.apns.is_some(),
            fcm = transports.fcm.is_some(),
            "pushing"
        );
        let retry = push::send::Retry::default();
        push::send::start(index.clone(), Arc::new(transports), retry);
        Ok(true)
    }

    /// Starts the classifiers on `app`'s index, on the runtime this is
    /// called on, asking the Clef these settings name; whether there is an
    /// index for them to score.
    pub fn classify(&self, app: &Arc<App>) -> bool {
        if app.index.is_none() {
            return false;
        }
        let classify = classify::Classify {
            app: app.clone(),
            clef: self.clef.clone(),
            timing: classify::Timing::default(),
            sweep: self.classify_galleries.unwrap_or(0),
        };
        classify.start()
    }

    /// Starts the scans of `app`'s index against known CSAM, on the
    /// runtime this is called on, as these settings name the services
    /// ([`csam`]); whether they name one. Refused for a server with no
    /// index or no DID, which files the reports of what matches.
    pub fn csam(&self, app: &Arc<App>) -> anyhow::Result<bool> {
        let Some(arachnid) = self.arachnid.clone() else {
            return Ok(false);
        };
        let url = arachnid.url.clone();
        let timing = csam::Timing::default();
        let Some(scanner) = csam::Scanner::new(app.clone(), arachnid, timing) else {
            bail!(
                "ARACHNID_SHIELD_USERNAME needs --index, and --public-url, whose DID files its reports"
            );
        };
        tracing::info!(%url, "csam: checking images with Arachnid Shield");
        Ok(scanner.start())
    }

    /// Starts keeping `app`'s CDN as its index says ([`edge`]), on the
    /// runtime this is called on: warming it `--cdn-warm` requests at a
    /// time, and purging it by Bunny's API with `BUNNY_API_KEY`; whether
    /// it does either. Only grain's own CDN is kept, of an index.
    pub fn edge(&self, app: &App) -> bool {
        let Some(index) = app.index.clone().filter(|_| app.cdn.own()) else {
            return false;
        };
        let at_once = self.cdn_warm.unwrap_or(edge::AT_ONCE);
        if at_once == 0 && self.purge.is_none() {
            return false;
        }
        tracing::info!(at_once, purge = ?self.purge, "keeping the CDN");
        let edge = edge::Edge {
            index,
            http: app.ctx.http.clone(),
            cdn: app.cdn.clone(),
            at_once,
            purge: self.purge.clone(),
            timing: edge::Timing::default(),
        };
        edge.start()
    }

    /// The server `ctx` and these settings make: its index opened, and
    /// its DID named.
    pub fn app(&self, ctx: Ctx) -> anyhow::Result<App> {
        let did = self.public_url.as_deref().map(service_did).transpose()?;
        let [url, key, salt] = self.cdn.each_ref().map(Option::as_deref);
        let mut cdn = cdn::Cdn::new(url, key, salt)?;
        if let Some(library) = &self.videos {
            cdn = cdn.with_videos(&library.cdn, &library.token_key);
        }
        let index = match &self.index {
            Some(path) => Some(Arc::new(index::Index::open(path)?)),
            None => None,
        };
        // The copies of stories' clips, beside the index's file
        // (`clips/`), in the data directory.
        let clips = match &self.index {
            Some(path) => {
                let dir = path.parent().unwrap_or(std::path::Path::new("."));
                let root = dir.join("clips");
                let copies = clip::Copies::under(&root);
                copies.with_context(|| format!("clearing {}", root.display()))?
            }
            None => clip::Copies::default(),
        };
        // What signs its URLs of groups' pictures and its notify tokens,
        // kept in the index, for a server with a DID.
        let made = || groups::private_jwk(&grain::crypto::P256Key::generate());
        let secret = match (&did, &index) {
            (Some(_), Some(index)) => Some(groups::from_jwk(&index.oauth_key(groups::KID, made)?)?),
            _ => None,
        };
        let pictures = self.group_pictures.as_ref().or(self.public_url.as_ref());
        if let (Some(secret), Some(url)) = (&secret, pictures) {
            cdn = cdn.with_spaces(url, &secret.to_bytes());
        }
        // What its DID document names `#atproto` and signs admissions
        // with, kept in the index, for a server with a DID.
        let key = match (&did, &index) {
            (Some(_), Some(index)) => {
                Some(groups::from_jwk(&index.oauth_key(admission::KID, made)?)?)
            }
            _ => None,
        };
        let host = self.group_host.as_deref();
        let host_did = self.group_host_did.as_deref();
        let host = host
            .map(|url| admission::Host::at(url, host_did))
            .transpose()?;
        // A client of group hosts under the key it was a client of PDSes
        // with.
        let groups = match (&secret, &index, &self.public_url) {
            (Some(secret), Some(index), Some(public)) => {
                let key = groups::from_jwk(&index.oauth_key(grain::oauth::KID, made)?)?;
                let url = self.groups_url.as_deref().unwrap_or(public);
                let site = self.site_url.as_deref().unwrap_or(public);
                let browser = self.connect_url.as_deref().unwrap_or(url);
                let groups = groups::Groups::new(&ctx, url, key, &secret.to_bytes())
                    .with_site(site)
                    .with_browser(browser);
                Some(Arc::new(groups))
            }
            _ => None,
        };
        Ok(App {
            ctx,
            index,
            did,
            groups,
            cdn,
            bsky_appview: self.bsky_appview.clone(),
            public_url: self
                .public_url
                .as_ref()
                .map(|u| u.trim_end_matches('/').into()),
            admins: self.admins.clone(),
            moderation: self.moderation.clone(),
            cards: og::Cards::default(),
            rankings: Default::default(),
            admission: admission::Admission {
                key,
                host,
                old_days: self.founder_age_days.unwrap_or(admission::OLD_DAYS),
                ..Default::default()
            },
            videos: self.videos.clone().map(Arc::new),
            clips: Arc::new(clips),
            automatic: self.automatic,
            clip_wait: self.clip_wait.unwrap_or(clip::WAIT),
            describe: self
                .describe
                .clone()
                .map(|c| Arc::new(describe::Describer::new(c))),
        })
    }
}

/// What the routes share.
pub struct App {
    pub ctx: Ctx,
    /// The index, if the server keeps one.
    pub index: Option<Arc<index::Index>>,
    /// The DID service tokens name the server by in `aud`, if it has one:
    /// [`service_did`] of `--public-url`.
    pub did: Option<String>,
    /// Its side of the groups it reads ([`groups`]), for a server with a
    /// DID and an index.
    pub groups: Option<Arc<groups::Groups>>,
    /// Where views send clients for images.
    pub cdn: cdn::Cdn,
    /// The Bluesky appview typeahead asks too, if any.
    pub bsky_appview: Option<String>,
    /// `--public-url`, with no trailing slash, if it has one: what the
    /// apps' client ID ([`apps`]) and cross-posts link under.
    pub public_url: Option<String>,
    /// The accounts that moderate, by DID ([`moderation`]).
    pub admins: Vec<String>,
    /// Grain's moderation account, by DID, if it has one: a writer in each
    /// conversation, never shown as a person in it ([`chat`]), and the
    /// author of a moderator's decision's notification
    /// ([`read::notification`]).
    pub moderation: Option<String>,
    /// The OpenGraph cards drawn lately.
    pub cards: og::Cards,
    /// The For You rankings made lately ([`read::foryou::Rankings`]).
    pub rankings: read::foryou::Rankings,
    /// What it vouches for people to start groups with ([`admission`]).
    pub admission: admission::Admission,
    /// The Bunny Stream library stories' clips play from, if any
    /// ([`video`]).
    pub videos: Option<Arc<video::Library>>,
    /// The copies of stories' clips it serves them from ([`clip::copies`]).
    pub clips: Arc<clip::Copies>,
    /// When grain hides what is reported and labels accounts of its own
    /// ([`automatic`]).
    pub automatic: automatic::Rules,
    /// How long `refreshRecords` waits for the clips of the stories it is
    /// told of to be checked, from when it is called ([`sync`]).
    pub clip_wait: std::time::Duration,
    /// The model that writes photos' alt text, and how often each account
    /// asked it, if it has one ([`describe`]).
    pub describe: Option<Arc<describe::Describer>>,
}

impl App {
    /// A server that keeps no index and has no DID: one that answers its
    /// health check. Its copies of clips are kept in a directory of their
    /// own under the system's temporary one.
    pub fn bare(ctx: Ctx) -> App {
        App {
            ctx,
            index: None,
            did: None,
            groups: None,
            cdn: cdn::Cdn::default(),
            bsky_appview: None,
            public_url: None,
            admins: Vec::new(),
            moderation: None,
            cards: og::Cards::default(),
            rankings: Default::default(),
            admission: admission::Admission::default(),
            videos: None,
            clips: Default::default(),
            automatic: automatic::Rules::default(),
            clip_wait: clip::WAIT,
            describe: None,
        }
    }
}

pub use grain::identity::service_did;

/// Whether the index at `path` is missing or of this build's tables, so
/// that starting with it leaves it as it is: what it says of it, or an
/// error saying what starting would do. Asked by deploy/rollout.sh before
/// starting a build beside a running one: both have the index open while
/// one hands over to the other, which is safe only if this one would not
/// migrate it.
pub fn check_index(path: &std::path::Path) -> anyhow::Result<String> {
    let this = index::schema::MIGRATIONS.len();
    match index::Index::version_at(path)? {
        Some(at) if at < this => bail!(
            "{}: its tables are version {at}, this build's {this}: starting would migrate it",
            path.display()
        ),
        Some(at) if at > this => bail!(
            "{}: its tables are version {at}, past this build's {this}: it would not start",
            path.display()
        ),
        _ => Ok(format!("{}: this build keeps it", path.display())),
    }
}

/// The routes the server answers; anything else is not found.
pub fn router(app: Arc<App>) -> Router {
    let routes = spaces::routes(moderation::routes(og::routes(read::routes(Router::new()))));
    let routes = query::routes(usage::routes(chat::routes(routes)));
    groups::routes(routes, &app)
        .route("/healthz", get(status::healthz))
        .route("/_status", get(status::status))
        .route("/xrpc/_health", get(health))
        .route(atproto_server::did::PATH, get(did::did_document))
        .route(
            &format!("/xrpc/{}", admission::ELIGIBILITY),
            get(admission::get_founder_eligibility),
        )
        .route(
            &format!("/xrpc/{}", admission::ADMISSION),
            get(admission::get_founder_admission),
        )
        .route(&format!("/xrpc/{}", sync::LXM), post(sync::refresh_records))
        .route(
            &format!("/xrpc/{}", sync::INDEX_LXM),
            post(sync::index_records),
        )
        .route(
            &format!("/xrpc/{}", notification::UPDATE_SEEN),
            post(notification::update_seen),
        )
        .route(&format!("/xrpc/{}", graph::MUTE), post(graph::mute_actor))
        .route(
            &format!("/xrpc/{}", graph::UNMUTE),
            post(graph::unmute_actor),
        )
        .route(
            &format!("/xrpc/{}", graph::MUTE_GROUP),
            post(graph::mute_group),
        )
        .route(
            &format!("/xrpc/{}", graph::DENY),
            post(graph::deny_follow_request),
        )
        .route(
            &format!("/xrpc/{}", groups::gallery_mode::LXM),
            post(groups::gallery_mode::set_gallery_mode),
        )
        .route(
            &format!("/xrpc/{}", groups::standing::LXM),
            post(groups::standing::refresh_standing),
        )
        .route(&format!("/xrpc/{}", push::REGISTER), post(push::register))
        .route(
            &format!("/xrpc/{}", push::UNREGISTER),
            post(push::unregister),
        )
        .route(
            &format!("/xrpc/{}", story::MARK_VIEWED),
            post(story::mark_viewed),
        )
        .route(
            &format!("/xrpc/{}", interactions::SEND),
            post(interactions::send),
        )
        .route(
            &format!("/xrpc/{}", preferences::GET),
            get(preferences::get_preferences),
        )
        .route(
            &format!("/xrpc/{}", preferences::PUT),
            post(preferences::put_preferences),
        )
        .route(
            &format!("/xrpc/{}", preferences::SET),
            post(preferences::set_preference),
        )
        .route(
            &format!("/xrpc/{}", preferences::EDIT_PINS),
            post(preferences::edit_pinned_feeds),
        )
        .route(
            &format!("/xrpc/{}", preferences::DISMISS_INVITE),
            post(preferences::dismiss_invite),
        )
        .route(
            &format!("/xrpc/{}", read::wrapped::SHARE),
            post(read::wrapped::share_year_in_review),
        )
        .route(
            &format!("/xrpc/{}", describe::DESCRIBE),
            post(describe::describe_photo),
        )
        .route(
            &format!("/xrpc/{}", accounts::DELETE_ACCOUNT),
            post(accounts::delete_account),
        )
        .route(
            &format!("/xrpc/{}", accounts::GET_ACCOUNT_DELETION_PLAN),
            get(accounts::get_account_deletion_plan),
        )
        .route(video::WEBHOOK, post(video::webhook))
        .route(clip::PATH, get(clip::clip))
        .route(apps::APP_METADATA, get(apps::app_client_metadata))
        .route("/xrpc/{*method}", any(not_implemented))
        .layer(axum::middleware::from_fn(viewer::answers))
        .with_state(app)
}

/// A method the server does not serve, as atproto's XRPC servers refuse it.
async fn not_implemented() -> atproto_server::Error {
    atproto_server::Error::of(StatusCode::NOT_IMPLEMENTED)
}

/// `/xrpc/_health`, as atproto services answer it: the running version.
async fn health() -> Json<Value> {
    Json(json!({ "version": env!("CARGO_PKG_VERSION") }))
}

/// Serves `app` on `listener` until the process is told to stop, by
/// SIGTERM or SIGINT, each request logged and counted
/// ([`telemetry::observed`]), and, with an index, counted by its route
/// for the admins ([`usage::counted`]), what was counted written as it
/// stops.
pub async fn serve(listener: tokio::net::TcpListener, app: Arc<App>) -> anyhow::Result<()> {
    std::sync::LazyLock::force(&status::STARTED);
    let index = app.index.clone();
    let routes = router(app);
    let routes = match &index {
        Some(index) => usage::counted(routes, index.clone()),
        None => routes,
    };
    axum::serve(listener, telemetry::observed(routes))
        // As docker stops it (SIGTERM, through tini) or ctrl-c does: it
        // finishes the requests it has, for a rollout's old container.
        .with_graceful_shutdown(async {
            let kind = tokio::signal::unix::SignalKind::terminate();
            let mut term = tokio::signal::unix::signal(kind).expect("installing a SIGTERM handler");
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            telemetry::said("stopping: finishing the requests it has", None);
        })
        .await?;
    if let Some(index) = &index {
        index.flush_usage()?;
    }
    telemetry::said("stopped", None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use grain::env::Env;

    #[test]
    fn the_did_is_the_public_urls_host() {
        let did = |url| service_did(url).unwrap();
        assert_eq!(did("https://grain.social"), "did:web:grain.social");
        assert_eq!(did("https://grain.social/"), "did:web:grain.social");
        assert_eq!(did("http://127.0.0.1:2600"), "did:web:127.0.0.1%3A2600");
        for wrong in ["grain.social", "https://", "https://grain.social/xrpc"] {
            let why = service_did(wrong).unwrap_err().to_string();
            assert!(why.starts_with(wrong), "{why}");
        }
    }

    /// `grain-serve` given `flags`.
    fn args(flags: &[&str]) -> Vec<String> {
        let all = std::iter::once("grain-serve").chain(flags.iter().copied());
        all.map(str::to_string).collect()
    }

    #[test]
    fn settings_are_read_from_flags_and_the_environment() {
        let none = |_: &str| None;
        assert_eq!(Settings::parse(&args(&[]), none), Ok(Settings::default()));
        // Every flag given empty is every part off.
        let empty: Vec<&str> = FLAGS.iter().flat_map(|f| [*f, ""]).collect();
        let off = Settings::parse(&args(&empty), |_| Some(String::new()));
        assert_eq!(off, Ok(Settings::default()));
        let set = Settings::parse(
            &args(&[
                "--listen",
                "0.0.0.0:2600",
                "--index",
                "/data/index.db",
                "--public-url",
                "https://grain.social",
                "--cdn",
                "https://cdn.grain.social",
                "--bsky-appview",
                "https://public.api.bsky.app/",
                "--jetstream",
                jetstream::DEFAULT,
                "--cdn-warm",
                "2",
                "--bunny-api",
                "https://bunny.test/",
            ]),
            |name| match name {
                "GRAIN_ADMIN_DIDS" => Some("did:plc:alice, did:web:bob.test".into()),
                "GRAIN_MODERATION_DID" => Some("did:plc:moderation".into()),
                "GRAIN_CDN_KEY" => Some("00".into()),
                "BUNNY_API_KEY" => Some("sekrit".into()),
                // A setting is a flag: its variable is never read.
                "GRAIN_INDEX" => Some("/elsewhere.db".into()),
                _ => None,
            },
        )
        .unwrap();
        assert_eq!(set.listen.as_deref(), Some("0.0.0.0:2600"));
        assert_eq!(set.admins, ["did:plc:alice", "did:web:bob.test"]);
        assert_eq!(set.moderation.as_deref(), Some("did:plc:moderation"));
        assert!(!set.warn(), "nothing to say");
        assert!(Settings::default().warn(), "no moderation account");
        assert_eq!(
            set.bsky_appview.as_deref(),
            Some("https://public.api.bsky.app")
        );
        assert_eq!(set.jetstream.as_deref(), Some(jetstream::DEFAULT));
        assert_eq!(set.cdn[0].as_deref(), Some("https://cdn.grain.social"));
        assert_eq!(set.cdn[1].as_deref(), Some("00"));
        assert_eq!(set.cdn_warm, Some(2));
        let purge = set.purge.clone().unwrap();
        assert_eq!(
            (purge.api.as_str(), purge.key.as_str()),
            ("https://bunny.test", "sekrit")
        );
        assert!(
            !format!("{set:?}").contains("sekrit"),
            "the key is not shown"
        );
        // With no --bunny-api, Bunny's own; with no key, none.
        let key = |name: &str| (name == "BUNNY_API_KEY").then(|| "k".to_string());
        let bunny = Settings::parse(&args(&[]), key).unwrap().purge.unwrap();
        assert_eq!(bunny.api, edge::BUNNY_API);
        let keyless = Settings::parse(&args(&["--bunny-api", "https://b.test"]), none);
        assert_eq!(keyless.unwrap().purge, None);
        assert!(
            set.app(Ctx::new(Env::from_vars(|_| None))).is_err(),
            "a CDN with no salt"
        );
        assert_eq!(set.index, Some(PathBuf::from("/data/index.db")));
        assert_eq!(set.public_url.as_deref(), Some("https://grain.social"));
        // The last of a flag given twice is the one taken.
        let twice = Settings::parse(&args(&["--index", "a.db", "--index", "b.db"]), none);
        assert_eq!(twice.unwrap().index, Some(PathBuf::from("b.db")));
        let sweep = Settings::parse(&args(&["--classify-galleries", "500"]), none);
        assert_eq!(sweep.unwrap().classify_galleries, Some(500));
        let sweep = Settings::parse(&args(&["--classify-galleries", "all"]), none);
        assert_eq!(sweep.unwrap_err(), "--classify-galleries takes a number");
    }

    #[test]
    fn vouching_is_read_from_flags() {
        let flags = args(&["--group-host-url", "https://groups.grain.social/"]);
        let set = Settings::parse(&flags, |_| None).unwrap();
        assert_eq!(
            set.group_host.as_deref(),
            Some("https://groups.grain.social")
        );
        let app = set.app(Ctx::new(Env::from_vars(|_| None))).unwrap();
        let host = app.admission.host.as_ref().unwrap();
        assert_eq!(host.did, "did:web:groups.grain.social");
        assert!(app.admission.key.is_none(), "no DID and no index, no key");
        assert_eq!(app.admission.old_days, admission::OLD_DAYS);
        // A host whose DID is not its console's, and accounts of any age.
        let local = args(&[
            "--group-host-url",
            "https://console.test",
            "--group-host-did",
            "did:web:opensocial.fyi",
            "--founder-age-days",
            "0",
        ]);
        let local = Settings::parse(&local, |_| None).unwrap();
        let app = local.app(Ctx::new(Env::from_vars(|_| None))).unwrap();
        let host = app.admission.host.as_ref().unwrap();
        assert_eq!(host.did, "did:web:opensocial.fyi");
        assert_eq!(app.admission.old_days, 0);
        let days = Settings::parse(&args(&["--founder-age-days", "a week"]), |_| None);
        assert_eq!(days.unwrap_err(), "--founder-age-days takes a number");
    }

    #[test]
    fn how_long_a_refresh_waits_for_clips_is_read_from_its_flag() {
        let ctx = || Ctx::new(Env::from_vars(|_| None));
        let unset = Settings::parse(&args(&[]), |_| None).unwrap();
        assert_eq!(unset.app(ctx()).unwrap().clip_wait, clip::WAIT);
        let set = Settings::parse(&args(&["--clip-wait-ms", "1500"]), |_| None).unwrap();
        let wait = set.app(ctx()).unwrap().clip_wait;
        assert_eq!(wait, std::time::Duration::from_millis(1500));
        let wrong = Settings::parse(&args(&["--clip-wait-ms", "soon"]), |_| None);
        assert_eq!(wrong.unwrap_err(), "--clip-wait-ms takes a number");
    }

    #[test]
    fn the_hud_keeping_flags_is_named_by_both_flags() {
        let both = args(&[
            "--hud-url",
            "http://hud-grain:8787/",
            "--hud-did",
            "did:web:grain.social",
        ]);
        let hud = Settings::parse(&both, |_| None).unwrap().hud.unwrap();
        assert_eq!(
            (hud.url.as_str(), hud.did.as_str()),
            ("http://hud-grain:8787", "did:web:grain.social")
        );
        let half = Settings::parse(&args(&["--hud-url", "http://hud:8787"]), |_| None);
        assert_eq!(half.unwrap_err(), "--hud-url and --hud-did go together");
        assert_eq!(Settings::parse(&args(&[]), |_| None).unwrap().hud, None);
    }

    #[tokio::test]
    async fn the_labelers_honoured_are_dids_and_need_an_index() {
        let a = "did:plc:labelera";
        let named = format!("{a},did:plc:labelerb=!takedown+!hide");
        let named = Settings::parse(&args(&["--labelers", &named]), |_| None).unwrap();
        let values = |vals: &[&str]| vals.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        assert_eq!(
            named.labelers,
            [
                labeler::Labeler {
                    did: a.into(),
                    values: values(&["!takedown", "!suspend", "!hide", "porn", "sexual", "nudity"]),
                },
                labeler::Labeler {
                    did: "did:plc:labelerb".into(),
                    values: values(&["!takedown", "!hide"]),
                },
            ]
        );
        // None unless named: following none.
        let off = Settings::parse(&args(&["--labelers", ""]), |_| None).unwrap();
        assert!(off.labelers.is_empty());
        assert!(
            Settings::parse(&args(&[]), |_| None)
                .unwrap()
                .labelers
                .is_empty()
        );
        let url = Settings::parse(&args(&["--labelers", "https://mod.bsky.app"]), |_| None);
        assert_eq!(
            url.unwrap_err(),
            "--labelers takes DIDs, not https://mod.bsky.app"
        );
        let bare = Settings::parse(&args(&["--labelers", "did:plc:labelera="]), |_| None);
        assert_eq!(
            bare.unwrap_err(),
            "--labelers names no values for did:plc:labelera"
        );
        let ctx = || Ctx::new(Env::from_vars(|_| None));
        assert!(!off.honour(&off.app(ctx()).unwrap()).unwrap());
        let refused = named.honour(&named.app(ctx()).unwrap()).unwrap_err();
        assert_eq!(refused.to_string(), "--labelers needs --index");
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.db");
        // One that answers nowhere: its document is asked for until then.
        let both = [
            "--labelers",
            "did:web:localhost%3A1",
            "--index",
            db.to_str().unwrap(),
        ];
        let both = Settings::parse(&args(&both), |_| None).unwrap();
        let app = both.app(ctx()).unwrap();
        assert!(both.honour(&app).unwrap());
    }

    #[tokio::test]
    async fn flags_are_read_only_as_grain_serve() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.db");
        let db = db.to_str().unwrap();
        let ctx = || Ctx::new(Env::from_vars(|_| None));
        // No index, nothing to gate; no HUD, nothing gated.
        let none = Settings::parse(&args(&[]), |_| None).unwrap();
        assert!(!none.flags(&none.app(ctx()).unwrap()).unwrap());
        let indexed = Settings::parse(&args(&["--index", db]), |_| None).unwrap();
        assert!(!indexed.flags(&indexed.app(ctx()).unwrap()).unwrap());
        // A HUD, but no DID to ask as.
        let hud = [
            "--hud-url",
            "http://127.0.0.1:9",
            "--hud-did",
            "did:web:hud.test",
        ];
        let keyless = Settings::parse(&args(&[&["--index", db][..], &hud].concat()), |_| None);
        let keyless = keyless.unwrap();
        assert!(keyless.flags(&keyless.app(ctx()).unwrap()).is_err());
        // Asking as grain-serve: gated until HUD answers.
        let full = [
            &["--index", db, "--public-url", "https://grain.test"][..],
            &hud,
        ]
        .concat();
        let set = Settings::parse(&args(&full), |_| None).unwrap();
        let app = set.app(ctx()).unwrap();
        assert!(set.flags(&app).unwrap());
        let index = app.index.as_ref().unwrap();
        assert!(!index.flag_on(flags::MODERATION_INBOX, "did:plc:a").unwrap());
    }

    #[test]
    fn what_it_does_not_take_is_refused_with_its_usage() {
        let none = |_: &str| None;
        let unknown = Settings::parse(&args(&["--private"]), none).unwrap_err();
        assert!(unknown.starts_with("unexpected --private\nusage: grain-serve"));
        assert!(FLAGS.iter().all(|flag| USAGE.contains(flag)));
        let bare = Settings::parse(&args(&["--index"]), none).unwrap_err();
        assert_eq!(bare, "--index takes a value");
        let many = Settings::parse(&args(&["--cdn-warm", "many"]), none).unwrap_err();
        assert_eq!(many, "--cdn-warm takes a number");
        // A setting is a flag, not its old variable.
        let var = Settings::parse(&args(&["GRAIN_INDEX=/data/index.db"]), none);
        assert!(var.unwrap_err().starts_with("unexpected GRAIN_INDEX"));
    }

    #[test]
    fn the_index_is_checked_against_this_builds_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        let said = check_index(&path).unwrap();
        assert!(said.ends_with("index.db: this build keeps it"), "{said}");
        drop(index::Index::open(&path).unwrap());
        assert!(check_index(&path).unwrap().ends_with("keeps it"));
        let at = |v: usize| {
            let db = rusqlite::Connection::open(&path).unwrap();
            db.pragma_update(None, "user_version", v as i64).unwrap();
            check_index(&path).unwrap_err().to_string()
        };
        let this = index::schema::MIGRATIONS.len();
        assert!(at(this - 1).ends_with("starting would migrate it"));
        assert!(at(this + 1).ends_with("it would not start"));
        let unreadable = dir.path().join("not-a-db");
        std::fs::write(&unreadable, "not sqlite at all, and long enough to be read").unwrap();
        assert!(check_index(&unreadable).is_err());
        let set = Settings::parse(&args(&["--check-index", "/data/index.db"]), |_| None);
        assert_eq!(
            set.unwrap().check_index,
            Some(PathBuf::from("/data/index.db"))
        );
    }

    #[tokio::test]
    async fn push_starts_where_a_service_is_named() {
        let ctx = || Ctx::new(Env::from_vars(|_| None));
        let none = Settings::default();
        assert!(!none.push(&none.app(ctx()).unwrap()).unwrap());
        let dir = tempfile::tempdir().unwrap();
        let named = |index: bool, key_file: &str| Settings {
            index: index.then(|| dir.path().join("index.db")),
            push: push::Config {
                apns: None,
                fcm: Some(push::fcm::Config {
                    key_file: dir.path().join(key_file),
                    project_id: Some("grain-test".into()),
                    url: push::fcm::URL.into(),
                }),
            },
            ..Settings::default()
        };
        let unindexed = named(false, "none.json");
        let why = unindexed.push(&unindexed.app(ctx()).unwrap()).unwrap_err();
        assert!(why.to_string().ends_with("need --index"), "{why}");
        let unreadable = named(true, "none.json");
        assert!(unreadable.push(&unreadable.app(ctx()).unwrap()).is_err());
        let account = serde_json::json!({
            "client_email": "push@grain-test.iam.gserviceaccount.com",
            "private_key": include_str!("push/test-rsa-key.pem"),
        });
        std::fs::write(dir.path().join("account.json"), account.to_string()).unwrap();
        let set = named(true, "account.json");
        assert!(set.push(&set.app(ctx()).unwrap()).unwrap());
    }

    #[test]
    fn the_app_opens_its_index_and_names_its_did() {
        let ctx = || Ctx::new(Env::from_vars(|_| None));
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            index: Some(dir.path().join("index.db")),
            public_url: Some("https://grain.social/".into()),
            ..Settings::default()
        };
        let app = settings.app(ctx()).unwrap();
        assert!(app.index.is_some());
        assert_eq!(app.did.as_deref(), Some("did:web:grain.social"));
        assert_eq!(app.public_url.as_deref(), Some("https://grain.social"));
        assert!(app.groups.is_some(), "a DID and an index read groups");
        assert!(
            app.admission.key.is_some(),
            "and keep the key that signs admissions"
        );
        let bare = Settings::default().app(ctx()).unwrap();
        assert!(bare.index.is_none() && bare.did.is_none() && bare.public_url.is_none());
        let wrong = Settings {
            public_url: Some("grain.social".into()),
            ..Settings::default()
        };
        assert!(wrong.app(ctx()).is_err());
    }
}
