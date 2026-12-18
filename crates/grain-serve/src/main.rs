//! `grain-serve`: listens where `--listen` says, 127.0.0.1:2600 unless
//! given, keeping the index at `--index`, backfilled when `--backfill`
//! names directories and fed from `--jetstream` when that names one,
//! honouring the takedowns of the labelers `--labelers` names,
//! pushing by APNs and FCM when their key files are named, checking
//! images against known CSAM when Arachnid Shield's user is named, and taking service
//! tokens for the DID of `--public-url` when given
//! ([`grain_serve::Settings`], [`grain_serve::USAGE`]).

use anyhow::Context;
use grain::env::{Ctx, Env};
use grain::telemetry;
use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let settings = match grain_serve::parse_args(&args) {
        Ok(settings) => settings,
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
    };
    // Asked by deploy/rollout.sh before starting this build beside a
    // running one.
    if let Some(path) = &settings.check_index {
        println!("{}", grain_serve::check_index(path)?);
        return Ok(());
    }
    // GRAIN_COMMIT is the commit the image was built from (Dockerfile).
    let (version, commit) = (env!("CARGO_PKG_VERSION"), option_env!("GRAIN_COMMIT"));
    telemetry::init("grain-serve", version, commit);
    let runtime = tokio::runtime::Runtime::new().context("starting the runtime")?;
    let ran = runtime.block_on(run(settings));
    if let Err(err) = &ran {
        let f = telemetry::Fields {
            error: Some(format!("{err:#}")),
            ..Default::default()
        };
        telemetry::note(telemetry::Level::ERROR, "grain-serve failed", &f);
    }
    ran
}

async fn run(settings: grain_serve::Settings) -> anyhow::Result<()> {
    let app = Arc::new(settings.app(Ctx::new(Env::from_process()))?);
    settings.warn();
    if let Some(backfill) = settings.backfill(&app)? {
        tokio::spawn(backfill.run());
    }
    settings.flags(&app)?;
    settings.push(&app)?;
    settings.classify(&app);
    settings.edge(&app);
    settings.csam(&app)?;
    settings.follow(&app)?;
    settings.honour(&app)?;
    if let Some(index) = &app.index {
        grain_serve::read::photographer::start(index.clone());
        grain_serve::index::log::start(index.clone());
        grain_serve::usage::start(index.clone(), grain_serve::usage::EVERY);
    }
    let addr = settings.listen.as_deref().unwrap_or(grain_serve::LISTEN);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("listening on {addr}"))?;
    let listening = format!("http://{}", listener.local_addr()?);
    let f = telemetry::Fields {
        source: Some(&listening),
        did: app.did.as_deref(),
        ..Default::default()
    };
    telemetry::note(telemetry::Level::INFO, "listening", &f);
    grain_serve::telemetry::serve_admin(settings.metrics.as_deref(), app.clone()).await?;
    tokio::spawn(grain_serve::telemetry::summaries(
        grain_serve::telemetry::SUMMARY,
    ));
    grain_serve::groups::sync::start(app.clone());
    grain_serve::chat::sync::start(app.clone());
    grain_serve::private::sync::start(app.clone());
    let keeper = grain_serve::video::Keeper {
        app: app.clone(),
        timing: grain_serve::edge::Timing::default(),
    };
    keeper.start();
    grain_serve::clip::copies::start(app.clone());
    grain_serve::automatic::start(app.clone(), grain_serve::automatic::EVERY);
    grain_serve::serve(listener, app).await
}
