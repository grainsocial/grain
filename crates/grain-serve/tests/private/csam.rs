//! A private account's pictures, checked against known CSAM as public
//! ones are (`tests/csam/mod.rs`): read from its space as Grain, a member,
//! hashed here, and only the hash sent; a match held in the space and
//! reported with the record as Grain holds it, as a person's report of one
//! is.

use super::super::chat::{World, eventually, world};
use super::super::csam::{gradient, hash_of, quick, scanning};
use super::{profile, refresh, start, write};
use serde_json::{Value, json};

/// The keys of `account`'s records in its space that show.
fn shown(w: &World, account: &str) -> Vec<String> {
    w.index.read(|db| {
        let sql = format!(
            "SELECT r.rkey FROM private_record r WHERE r.account = ?1 AND {} ORDER BY r.rkey",
            grain_serve::index::private::shown("r")
        );
        let mut stmt = db.prepare(&sql).unwrap();
        let keys = stmt.query_map([account], |r| r.get(0)).unwrap();
        keys.map(Result::unwrap).collect()
    })
}

/// The reports filed, each its subject, label and the records kept with
/// it.
fn reports(w: &World) -> Vec<(String, String, Option<String>)> {
    w.index.read(|db| {
        let sql = "SELECT subject_uri, label, records FROM report WHERE hold = 1 ORDER BY id -- scans: report, a test's own";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        rows.unwrap().map(Result::unwrap).collect()
    })
}

#[tokio::test]
async fn a_private_accounts_picture_is_read_from_its_space_and_held_there() {
    let w = world().await;
    let (stand, _) = scanning(&w, quick()).await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let png = gradient(64, 48, 20);
    stand.list(&hash_of(&png), "csam", "exact");
    let media = w.upload(&alice, png.clone(), "image/png").await;
    let record = json!({"$type": "social.grain.photo", "photo": media, "alt": "",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": grain::keys::now_iso()});
    let made = write(&w, &alice, &space, "social.grain.photo", record.clone()).await;
    refresh(&w, &alice, &made).await;
    eventually("held", async || !reports(&w).is_empty()).await;
    assert_eq!(stand.hashes(), [hash_of(&png)]);
    let (subject, label, records) = reports(&w).remove(0);
    assert_eq!((subject.as_str(), label.as_str()), (made.as_str(), "csae"));
    let records: Value = serde_json::from_str(&records.unwrap()).unwrap();
    assert_eq!(records[0]["uri"], made);
    assert_eq!(records[0]["value"]["photo"], record["photo"]);
    // Out of view in the space, to its account too.
    assert!(shown(&w, &alice.did).is_empty());
}

#[tokio::test]
async fn a_private_accounts_picture_indexed_before_the_checks_is_swept() {
    let w = world().await;
    let alice = w.person().await;
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    let png = gradient(64, 48, 21);
    let media = w.upload(&alice, png.clone(), "image/png").await;
    let record = json!({"$type": "social.grain.photo", "photo": media, "alt": "",
        "aspectRatio": {"width": 64, "height": 48}, "createdAt": grain::keys::now_iso()});
    let made = write(&w, &alice, &space, "social.grain.photo", record).await;
    refresh(&w, &alice, &made).await;
    eventually("indexed", async || shown(&w, &alice.did).len() == 1).await;

    // Checked now: read from its space as a new one is, and held there.
    let (stand, _) = scanning(&w, quick()).await;
    stand.list(&hash_of(&png), "csam", "exact");
    eventually("held", async || !reports(&w).is_empty()).await;
    assert_eq!(stand.hashes(), [hash_of(&png)]);
    assert_eq!(reports(&w)[0].0, made);
    assert!(shown(&w, &alice.did).is_empty());
}
