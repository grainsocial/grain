//! grain-serve's integration tests, as one binary: each file here is a
//! module, so the tests, their helpers and the server they link are
//! compiled and linked once rather than once a file. `harness/cov.mjs`
//! runs each module in a process of its own, as each file was its own
//! binary, by its tests' names: `cargo test --test serve replay::` runs
//! one file's tests here.

// What the tests share: the reference PDS's accounts (grain's own
// tests' `common`, here `net`), grain-serve serving and the calls made to
// it (`common`), a CDN (`cdn`), a Bunny Stream (`bunny`) and a site with
// writers (`site`).
mod bunny;
mod cdn;
mod common;
#[path = "../../grain/tests/common/mod.rs"]
mod net;
mod site;

mod admission;
mod apps;
mod automatic;
mod backfill;
mod binary;
mod classify;
mod cli;
mod clips;
mod cross_post;
mod deletes;
mod describe;
mod edge;
mod gone;
mod graph;
mod group_hosts;
mod health;
mod index_records;
mod jetstream;
mod labeler;
mod moderation;
mod notifications;
mod og;
mod push;
mod read;
mod refresh_records;
mod replay;
mod sitemap;
mod spaces;
mod stories;
mod story_nsfw;
mod usage;
mod videos;
mod zines;

/// Every file of tests/ is a module above: cargo builds this target
/// alone (`autotests = false`), so a file left out would never run.
#[test]
fn every_test_file_is_a_module() {
    let root = include_str!("serve.rs");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(name) = name.strip_suffix(".rs") else {
            continue;
        };
        if name != "serve" {
            assert!(
                root.contains(&format!("\nmod {name};\n")),
                "tests/{name}.rs is not a module of tests/serve.rs"
            );
        }
    }
}
