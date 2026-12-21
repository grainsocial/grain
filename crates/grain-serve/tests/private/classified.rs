//! A private account's story scored as a public one is, against a Clef
//! of the test's own ([`crate::common::clef`]), its picture read from the
//! space as Grain: held from its followers while it is, and labeled past
//! `story-nsfw`'s threshold by Grain alone, never by its labeler, whose
//! labels anyone may query; its followers' content filters reading that
//! label as a public one's, and an admin negating it as any. Every answer
//! goes through `common`, so `harness/answers.mjs` holds it to its
//! lexicon.

use super::super::chat::{Person, World, moderated, q};
use super::{approve, follow, profile, refresh, start, write};
use grain_serve::classify::Classify;
use serde_json::{Value, json};
use std::time::Duration;

const STORIES: &str = "/xrpc/social.grain.story.getStories";
const QUERY_LABELS: &str = "/xrpc/com.atproto.label.queryLabels";
const NEGATE: &str = "/xrpc/social.grain.admin.negateLabel";
const APPLY: &str = "/xrpc/social.grain.admin.applyLabel";

/// A PNG of one pixel.
fn png() -> Vec<u8> {
    use base64::Engine;
    let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap()
}

/// `account`'s stories as `who` reads them: each its URI and the values
/// of its labels.
async fn stories(w: &World, who: &Person, account: &Person) -> Vec<(String, Vec<String>)> {
    let out = w.ok(who, &format!("{STORIES}?actor={}", account.did)).await;
    let stories = out["stories"].as_array().unwrap().iter();
    stories
        .map(|s| {
            let labels = s["labels"].as_array().into_iter().flatten();
            let vals = labels.map(|l| l["val"].as_str().unwrap().to_string());
            (s["uri"].as_str().unwrap().to_string(), vals.collect())
        })
        .collect()
}

/// `who` turns adult content on.
fn adult_content(w: &World, who: &Person) {
    w.index.writing(|db| {
        let sql =
            "INSERT INTO preference VALUES (?1, 'contentFilters', '{\"adultContent\":true}', ?2)";
        db.execute(sql, [who.did.as_str(), &grain::keys::now_iso()])
            .unwrap()
    });
}

#[tokio::test]
async fn a_private_story_is_held_then_labeled_by_grain_alone_for_its_followers_filters() {
    let w = moderated().await;
    let (fake, clef) = crate::common::clef::clef().await;
    fake.scores(0.1);
    fake.score("sexual", 0.9);
    fake.slow(Duration::from_millis(300));
    let classify = Classify {
        app: w.app.clone(),
        clef: Some(clef),
        // Held long enough for the reads below, each with a token from
        // the PDS, to be made while it is.
        timing: grain_serve::classify::Timing {
            hold: Duration::from_secs(10),
            ..crate::classify::quick()
        },
        sweep: 0,
    };
    assert!(classify.start());
    let (alice, bob) = (w.person().await, w.person().await);
    let admin = w.admin.as_ref().unwrap();
    profile(&w, &alice, "followers").await;
    let space = start(&w, &alice).await;
    follow(&w, &bob, &alice).await;
    approve(&w, &alice, &space, &bob).await;
    let media = w.upload(&alice, png(), "image/png").await;
    let record = json!({
        "$type": "social.grain.story", "media": media,
        "aspectRatio": {"width": 9, "height": 16}, "createdAt": grain::keys::now_iso(),
    });
    let story = write(&w, &alice, &space, "social.grain.story", record).await;
    refresh(&w, &alice, &story).await;

    // While Clef answers, alice sees it, bob does not.
    assert_eq!(stories(&w, &alice, &alice).await, [(story.clone(), vec![])]);
    assert!(stories(&w, &bob, &alice).await.is_empty());
    let scored = || w.index.classification("story-nsfw", &story).unwrap();
    for _ in 0..300 {
        if scored().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(scored().is_some(), "never scored");
    // Clef was shown its picture, read from the space, in each of its
    // requests. The accounts' own public records were scored too, by the
    // account classifiers.
    let c = crate::classify::classifier("story-nsfw");
    let asked = fake.asked();
    let of_story: Vec<&Value> = asked
        .iter()
        .map(|(_, b)| b)
        .filter(|b| crate::classify::asks(c, b))
        .collect();
    assert_eq!(of_story.len(), c.questions.len());
    for body in of_story {
        assert_eq!(body["images"].as_array().unwrap().len(), 1);
        assert_eq!(body["state"]["did"], alice.did);
    }

    // Labeled by Grain, never by its labeler: nothing anyone may query.
    assert!(w.index.labels(&story).unwrap().is_empty());
    for pattern in ["at:space/*", story.as_str(), "*"] {
        let path = format!("{QUERY_LABELS}?uriPatterns={}", q(pattern));
        let (status, out) = w.anyone(&path).await;
        assert_eq!(
            (status, out["labels"].clone()),
            (200, json!([])),
            "{pattern}"
        );
    }
    // Reported as a public story is, for a moderator, sure as its score
    // is: its owner may not appeal a label in their space.
    let reported: Vec<(String, String)> = w.index.read(|db| {
        let sql = "SELECT label, reason FROM report WHERE subject_uri = ?1
                   ORDER BY id -- scans: report, a test's own";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([&story], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.unwrap().map(Result::unwrap).collect()
    });
    let reason = "story-nsfw: sexual 0.90".to_string();
    assert_eq!(reported, [("sexual".to_string(), reason)]);

    // Hidden from bob, with adult content off; alice sees it labeled.
    assert!(stories(&w, &bob, &alice).await.is_empty());
    let labeled = (story.clone(), vec!["sexual".to_string()]);
    assert_eq!(
        stories(&w, &alice, &alice).await,
        std::slice::from_ref(&labeled)
    );
    // Bob turns adult content on, and sees it labeled, for his client to
    // cover.
    adult_content(&w, &bob);
    assert_eq!(stories(&w, &bob, &alice).await, [labeled]);
    let out = w.ok(&bob, &format!("{STORIES}?actor={}", alice.did)).await;
    assert_eq!(out["stories"][0]["labels"][0]["src"], w.did);

    // An admin negates it, as a public story's: it shows unlabeled, even
    // to one with adult content off, and stays negated.
    let carol = w.person().await;
    follow(&w, &carol, &alice).await;
    approve(&w, &alice, &space, &carol).await;
    assert!(stories(&w, &carol, &alice).await.is_empty());
    let negate = json!({"uri": story, "val": "sexual"});
    let (status, out) = w.post(admin, NEGATE, negate).await;
    assert_eq!(status, 200, "{out}");
    assert_eq!(stories(&w, &carol, &alice).await, [(story.clone(), vec![])]);
    // A label the content filters do not read is refused on it: what else
    // is done about one is a takedown.
    let (status, out) = w
        .post(admin, APPLY, json!({"uri": story, "val": "spam"}))
        .await;
    assert_eq!(
        (status, out["error"].as_str()),
        (400, Some("InvalidRequest"))
    );
    // Its owner was told of the label, and of it taken off.
    let told: Vec<(String, Option<String>)> = w.index.read(|db| {
        let sql = "SELECT reason, label FROM moderation_notice WHERE recipient = ?1
                   ORDER BY created_at, uri -- sorts: moderation_notice, a test's own";
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([&alice.did], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.unwrap().map(Result::unwrap).collect()
    });
    let sexual = Some("sexual".to_string());
    assert_eq!(
        told,
        [
            ("moderation-labeled".to_string(), sexual.clone()),
            ("moderation-unlabeled".to_string(), sexual)
        ]
    );

    // Deleted from the space, its labels go with it.
    let rkey = story.rsplit('/').next().unwrap();
    let delete = json!({"space": space, "repo": alice.did, "collection": "social.grain.story", "rkey": rkey});
    w.at_pds(&alice, "com.atproto.space.deleteRecord", delete)
        .await;
    refresh(&w, &alice, &story).await;
    let left: i64 = w.index.read(|db| {
        let sql = "SELECT count(*) FROM private_content_label WHERE uri = ?1";
        db.query_row(sql, [&story], |r| r.get(0)).unwrap()
    });
    assert_eq!(left, 0);

    // A story alice labels herself carries her label to her followers,
    // from her, beside any of Grain's: here none, Clef scoring it low.
    fake.scores(0.1);
    let media = w.upload(&alice, png(), "image/png").await;
    let own = json!({"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "nudity"}]});
    let record = json!({
        "$type": "social.grain.story", "media": media, "labels": own,
        "aspectRatio": {"width": 9, "height": 16}, "createdAt": grain::keys::now_iso(),
    });
    let labelled = write(&w, &alice, &space, "social.grain.story", record).await;
    refresh(&w, &alice, &labelled).await;
    let scored = || w.index.classification("story-nsfw", &labelled).unwrap();
    for _ in 0..300 {
        if scored().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(scored().is_some(), "never scored");
    let out = w.ok(&bob, &format!("{STORIES}?actor={}", alice.did)).await;
    let shown = &out["stories"][0];
    assert_eq!(shown["uri"], labelled.as_str(), "{out}");
    let labels = shown["labels"].as_array().unwrap();
    assert_eq!(labels.len(), 1, "{out}");
    assert_eq!(
        (labels[0]["val"].as_str(), labels[0]["src"].as_str()),
        (Some("nudity"), Some(alice.did.as_str()))
    );
    let _: Value = out;
}
