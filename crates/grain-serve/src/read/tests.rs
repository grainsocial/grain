use super::*;
use crate::index::Index;
use crate::index::plan::{scans, sized};

#[test]
fn the_reads_read_by_index() {
    let index = Index::memory().unwrap();
    let mut queries = Vec::new();
    queries.extend(actor::queries());
    queries.extend(gallery::queries());
    queries.extend(comment::queries());
    queries.extend(graph::queries());
    queries.extend(story::queries());
    queries.extend(feed::queries());
    queries.extend(views::queries());
    queries.extend(group::queries());
    queries.extend(search::queries());
    queries.extend(sitemap::queries());
    queries.extend(notification::queries());
    queries.extend(inbox::queries());
    queries.extend(crate::push::send::queries());
    queries.push(crate::gallery::going_sql());
    queries.push(crate::gallery::POOL_MINE_SQL.to_string());
    queries.push(crate::gallery::POOLED_IN_SQL.to_string());
    queries.extend(crate::index::private::PLANS.iter().map(|q| q.to_string()));
    queries.extend(move_plan::queries());
    queries.extend(wrapped::queries());
    queries.extend(photographer::queries());
    queries.extend(private::queries());
    queries.extend(crate::chat::read::queries());
    queries.extend(crate::index::chat::queries());
    queries.extend(crate::index::log::queries());
    queries.extend(crate::index::private::queries());
    index.read(|db| {
        sized(db);
        for sql in &queries {
            assert_eq!(scans(db, sql), Vec::<String>::new(), "{sql}");
        }
    });
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter().map(|(k, v)| (k.to_string(), Value::from(*v)));
    Params(pairs.collect())
}

/// The parameters `query` gives `nsid`, held to its lexicon.
fn asked(nsid: &str, query: &str) -> Result<Params, String> {
    let uri: Uri = format!("/xrpc/{nsid}?{query}").parse().unwrap();
    checked(nsid, &uri).map_err(|f| f.message.clone())
}

#[test]
fn a_decision_says_what_it_was_about() {
    assert_eq!(inbox::subject_kind(None), "account");
    for (collection, kind) in [
        ("social.grain.gallery", "gallery"),
        ("social.grain.photo", "photo"),
        ("social.grain.comment", "comment"),
        ("social.grain.story", "story"),
        ("social.grain.favorite", "record"),
    ] {
        let uri = format!("at://did:plc:a/{collection}/3l2fhtq5xwk2c");
        assert_eq!(inbox::subject_kind(Some(&uri)), kind, "{collection}");
    }
}

#[test]
fn a_limit_is_held_to_its_bounds() {
    let followers = "social.grain.graph.getFollowers";
    let limit = |v: &str| asked(followers, &format!("actor=a.test&limit={v}")).map(|p| p.limit());
    assert_eq!(limit("100"), Ok(100));
    assert_eq!(asked(followers, "actor=a.test").unwrap().limit(), 50);
    assert_eq!(
        limit("0").unwrap_err(),
        "Error: limit can not be less than 1"
    );
    assert_eq!(
        limit("101").unwrap_err(),
        "Error: limit can not be greater than 100"
    );
    assert!(limit("ten").is_err());
}

#[test]
fn a_cursor_names_the_last_rows_key_and_uri() {
    let none = params(&[]);
    assert_eq!(none.after(true).unwrap(), (String::new(), String::new()));
    assert_eq!(none.after(false).unwrap().0, PAST_THE_END);
    let at = params(&[("cursor", "2026-10-31T12:00:00.000Z::at://did:plc:a/c/r")]);
    let (sort, uri) = at.after(false).unwrap();
    assert_eq!(
        (sort.as_str(), uri.as_str()),
        ("2026-10-31T12:00:00.000Z", "at://did:plc:a/c/r")
    );
    let bad = params(&[("cursor", "12")]).after(false).unwrap_err();
    assert_eq!(
        (&*bad.error, bad.message.as_str()),
        ("InvalidRequest", "malformed cursor")
    );

    let rows = vec![("a", "1"), ("b", "2"), ("c", "3")];
    assert_eq!(page(rows.clone(), 3, |r| *r), (rows.clone(), None));
    let (two, cursor) = page(rows, 2, |r| *r);
    assert_eq!((two.len(), cursor.as_deref()), (2, Some("b::2")));
}

#[test]
fn parameters_are_held_to_their_formats() {
    let gallery = asked("social.grain.gallery.getGallery", "gallery=not+a+uri");
    assert!(gallery.unwrap_err().contains("gallery"));
    let missing = asked("social.grain.story.getStory", "").unwrap_err();
    assert_eq!(missing, "Error: Params must have the property \"story\"");
    let p = asked("social.grain.gallery.searchGalleries", "q=x&fuzzy=false").unwrap();
    assert_eq!((p.flag("fuzzy"), p.limit()), (Some(false), 30));
    let none = params(&[]);
    let why = none.required("story").unwrap_err();
    assert_eq!(
        why.message,
        "Error: Params must have the property \"story\""
    );
    let labels = "com.atproto.label.queryLabels";
    let p = asked(labels, "uriPatterns=a&uriPatterns=b").unwrap();
    assert_eq!(
        (p.all("uriPatterns"), p.integer("limit")),
        (vec!["a", "b"], Some(50))
    );
}

#[test]
fn galleries_are_asked_for_one_to_twenty_five_at_a_time() {
    let method = "social.grain.gallery.getGalleries";
    let uri = |n: usize| format!("uris=at://did:plc:a/social.grain.gallery/g{n}");
    let query = |n: usize| (0..n).map(uri).collect::<Vec<_>>().join("&");
    let p = asked(method, &query(25)).unwrap();
    assert_eq!(p.all("uris").len(), 25);
    assert!(asked(method, &query(26)).unwrap_err().contains("uris"));
    assert!(asked(method, "").unwrap_err().contains("uris"));
    assert!(asked(method, "uris=nope").unwrap_err().contains("uris"));
}
