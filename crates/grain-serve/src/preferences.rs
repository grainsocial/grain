//! An account's grain preferences: `social.grain.actor.getPreferences`
//! and `putPreferences`, the whole set at once, as Bluesky's
//! `app.bsky.actor.getPreferences` and `putPreferences` take them, each of
//! `social.grain.actor.defs#preferences`' kinds at most once;
//! `setPreference`, one kind of them, the others left as they are;
//! `editPinnedFeeds`, one feed of the pinned added, taken out or moved, as
//! the index holds them as it is called rather than as a page drew them;
//! and `social.grain.group.dismissInvite`, one group added to the invites
//! dismissed.
//!
//! The index keeps them as [`crate::index::preferences`] does: the pinned
//! feeds, the photo metadata an upload keeps, the theme, the invites
//! dismissed, the announcements dismissed, who may start a conversation
//! with the account and what it sees of labelled content are values of
//! `preference` by key (`pinnedFeeds`, `includeExif`, `includeLocation`,
//! `theme`, `dismissedInvites`, `dismissedNotices`, `allowIncoming`,
//! `contentFilters`); how each kind of notification reaches the account is
//! `notification_pref`, which listing notifications reads, one row for each
//! kind set and none for a kind left at its default.

use crate::App;
use crate::index::preferences::{
    ALLOW_INCOMING, CONTENT_FILTERS, DISMISSED_INVITES, DISMISSED_NOTICES, NotificationPref,
    Preferences,
};
use crate::xrpc::Failure;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const GET: &str = "social.grain.actor.getPreferences";
pub const PUT: &str = "social.grain.actor.putPreferences";
pub const SET: &str = "social.grain.actor.setPreference";
pub const EDIT_PINS: &str = "social.grain.actor.editPinnedFeeds";
pub const DISMISS_INVITE: &str = "social.grain.group.dismissInvite";

/// The `preference` keys these methods set, every one of them.
const KEYS: &[&str] = &[
    "pinnedFeeds",
    "includeExif",
    "includeLocation",
    "theme",
    DISMISSED_INVITES,
    DISMISSED_NOTICES,
    ALLOW_INCOMING,
    CONTENT_FILTERS,
];

/// Whom a `chatPref` may take messages from.
const INCOMING: &[&str] = &["all", "follows", "none"];

/// What a label may do for the viewer (`labelVisibility`).
const VISIBILITY: &[&str] = &["ignore", "warn", "hide"];

/// The most announcements a `dismissedNoticesPref` holds, and the longest
/// name of one, as its lexicon bounds them.
const MOST_NOTICES: usize = 100;
pub const NOTICE_LEN: usize = 64;

/// The kinds of notification a `notificationsPref` names.
const KINDS: &[&str] = &["favorites", "follows", "comments", "mentions", "moderation"];

/// The kind whose notifications are grain's own, from no one followed.
const MODERATION: &str = "moderation";

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "$type")]
enum Pref {
    #[serde(rename = "social.grain.actor.defs#pinnedFeedsPref")]
    PinnedFeeds { items: Vec<PinnedFeed> },
    #[serde(
        rename = "social.grain.actor.defs#photoMetadataPref",
        rename_all = "camelCase"
    )]
    PhotoMetadata {
        #[serde(skip_serializing_if = "Option::is_none")]
        include_exif: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        include_location: Option<bool>,
    },
    #[serde(rename = "social.grain.actor.defs#themePref")]
    Theme { theme: String },
    #[serde(rename = "social.grain.actor.defs#notificationsPref")]
    Notifications(std::collections::BTreeMap<String, Reach>),
    #[serde(rename = "social.grain.actor.defs#dismissedInvitesPref")]
    DismissedInvites { items: Vec<DismissedInvite> },
    #[serde(rename = "social.grain.actor.defs#dismissedNoticesPref")]
    DismissedNotices { items: Vec<DismissedNotice> },
    #[serde(rename = "social.grain.actor.defs#chatPref", rename_all = "camelCase")]
    Chat {
        #[serde(skip_serializing_if = "Option::is_none")]
        allow_incoming: Option<String>,
    },
    #[serde(rename = "social.grain.actor.defs#contentFiltersPref")]
    ContentFilters(ContentFilters),
}

/// What the viewer sees of labelled content, as `contentFiltersPref` has
/// it and the index keeps it, less its `$type`.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
struct ContentFilters {
    #[serde(skip_serializing_if = "Option::is_none")]
    adult_content: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    porn: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sexual: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    graphic_media: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nudity: Option<String>,
}

impl ContentFilters {
    /// Each label's setting, by its field's name.
    fn labels(&self) -> [(&'static str, &Option<String>); 4] {
        [
            ("porn", &self.porn),
            ("sexual", &self.sexual),
            ("graphicMedia", &self.graphic_media),
            ("nudity", &self.nudity),
        ]
    }
}

/// A group whose invite was dismissed.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct DismissedInvite {
    group: String,
}

/// An announcement dismissed, such as `groups`, the Home feed's card
/// introducing groups.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct DismissedNotice {
    notice: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
struct PinnedFeed {
    id: String,
    label: String,
    #[serde(rename = "type")]
    kind: String,
    path: String,
}

impl PinnedFeed {
    fn feed(id: &str, label: &str, path: &str) -> PinnedFeed {
        PinnedFeed {
            id: id.into(),
            label: label.into(),
            kind: "feed".into(),
            path: path.into(),
        }
    }

    /// Why it is not a pinned feed, as `pinnedFeed` bounds one, if it is
    /// not: an id empty, or a field past its `maxLength`.
    fn odd(&self) -> Option<String> {
        if self.id.is_empty() {
            return Some("a pinned feed has an id".into());
        }
        let bounds = [
            ("id", &self.id, ID_LEN),
            ("label", &self.label, 640),
            ("path", &self.path, 2048),
        ];
        let over = bounds.into_iter().find(|(_, v, most)| v.len() > *most);
        over.map(|(name, _, most)| format!("a pinned feed's {name} is at most {most} bytes"))
    }
}

/// The longest id of a pinned feed, as its lexicon bounds it.
const ID_LEN: usize = 2048;

/// The most feeds an `editPinnedFeeds`' `defaults` holds.
const MOST_DEFAULTS: usize = 20;

/// The pinned feeds of an account that saved none, as the views draw
/// them: For You and Following, named in English, where a client sends no
/// `defaults` naming them in its reader's language.
fn default_pins() -> Vec<PinnedFeed> {
    vec![
        PinnedFeed::feed("foryou", "For You", "/feeds/for-you"),
        PinnedFeed::feed("following", "Following", "/feeds/following"),
    ]
}

/// One edit of the pinned feeds.
#[derive(Debug, PartialEq)]
enum PinEdit {
    /// The feed at the end, where it is not pinned.
    Add(PinnedFeed),
    /// The feed of this id taken out.
    Remove(String),
    /// The feed of this id moved `by` places, -1 one earlier.
    Move(String, isize),
}

impl PinEdit {
    /// `pins` edited, or none where it would change nothing: a feed pinned
    /// already, none of the id to take out or move, a move past an end.
    fn apply(&self, mut pins: Vec<PinnedFeed>) -> Option<Vec<PinnedFeed>> {
        match self {
            PinEdit::Add(item) => {
                if pins.iter().any(|p| p.id == item.id) {
                    return None;
                }
                pins.push(item.clone());
            }
            PinEdit::Remove(id) => {
                let before = pins.len();
                pins.retain(|p| &p.id != id);
                if pins.len() == before {
                    return None;
                }
            }
            PinEdit::Move(id, by) => {
                let at = pins.iter().position(|p| &p.id == id)?;
                let to = at.checked_add_signed(*by).filter(|&to| to < pins.len())?;
                pins.swap(at, to);
            }
        }
        Some(pins)
    }
}

/// How a kind of notification reaches the account.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Reach {
    push: bool,
    in_app: bool,
    from: String,
}

impl Pref {
    fn name(&self) -> &'static str {
        match self {
            Pref::PinnedFeeds { .. } => "pinnedFeedsPref",
            Pref::PhotoMetadata { .. } => "photoMetadataPref",
            Pref::Theme { .. } => "themePref",
            Pref::Notifications(_) => "notificationsPref",
            Pref::DismissedInvites { .. } => "dismissedInvitesPref",
            Pref::DismissedNotices { .. } => "dismissedNoticesPref",
            Pref::Chat { .. } => "chatPref",
            Pref::ContentFilters(_) => "contentFiltersPref",
        }
    }

    /// The `preference` keys this kind is kept under, and whether it is
    /// `notification_pref`.
    fn kept_in(&self) -> (&'static [&'static str], bool) {
        match self {
            Pref::PinnedFeeds { .. } => (&["pinnedFeeds"], false),
            Pref::PhotoMetadata { .. } => (&["includeExif", "includeLocation"], false),
            Pref::Theme { .. } => (&["theme"], false),
            Pref::Notifications(_) => (&[], true),
            Pref::DismissedInvites { .. } => (&[DISMISSED_INVITES], false),
            Pref::DismissedNotices { .. } => (&[DISMISSED_NOTICES], false),
            Pref::Chat { .. } => (&[ALLOW_INCOMING], false),
            Pref::ContentFilters(_) => (&[CONTENT_FILTERS], false),
        }
    }
}

/// `prefs` as the index keeps them, or why they are not preferences.
fn kept(prefs: Vec<Pref>) -> Result<Preferences, Failure> {
    let mut to = Preferences::default();
    let mut seen = Vec::new();
    for pref in prefs {
        if seen.contains(&pref.name()) {
            let why = format!("{} is set twice", pref.name());
            return Err(Failure::invalid(why));
        }
        seen.push(pref.name());
        match pref {
            Pref::PinnedFeeds { items } => to.values.push(("pinnedFeeds".into(), json(&items))),
            Pref::PhotoMetadata {
                include_exif,
                include_location,
            } => {
                let set = [
                    ("includeExif", include_exif),
                    ("includeLocation", include_location),
                ];
                for (key, value) in set {
                    if let Some(value) = value {
                        to.values.push((key.into(), json(&value)));
                    }
                }
            }
            Pref::Theme { theme } => to.values.push(("theme".into(), json(&theme))),
            Pref::DismissedInvites { items } => {
                if let Some(odd) = items.iter().find(|i| !i.group.starts_with("did:")) {
                    let why = format!("{} is not a group's DID", odd.group);
                    return Err(Failure::invalid(why));
                }
                to.values.push((DISMISSED_INVITES.into(), json(&items)));
            }
            Pref::DismissedNotices { items } => {
                if items.len() > MOST_NOTICES {
                    let why = format!("at most {MOST_NOTICES} notices are dismissed");
                    return Err(Failure::invalid(why));
                }
                let odd = |n: &&DismissedNotice| n.notice.is_empty() || n.notice.len() > NOTICE_LEN;
                if let Some(odd) = items.iter().find(odd) {
                    let why = format!("{:?} is not the name of a notice", odd.notice);
                    return Err(Failure::invalid(why));
                }
                to.values.push((DISMISSED_NOTICES.into(), json(&items)));
            }
            Pref::Notifications(kinds) => {
                for (kind, reach) in kinds {
                    if !KINDS.contains(&kind.as_str()) {
                        let why = format!("{kind} is not a kind of notification");
                        return Err(Failure::invalid(why));
                    }
                    if !["all", "follows"].contains(&reach.from.as_str()) {
                        let why = format!("{kind} is from all or follows, not {}", reach.from);
                        return Err(Failure::invalid(why));
                    }
                    if kind == MODERATION && reach.from != "all" {
                        let why = format!("{MODERATION} is grain's own word, from all");
                        return Err(Failure::invalid(why));
                    }
                    to.notifications.push(NotificationPref {
                        kind,
                        push: reach.push,
                        in_app: reach.in_app,
                        from_follows: reach.from == "follows",
                    });
                }
            }
            Pref::Chat { allow_incoming } => {
                if let Some(odd) = allow_incoming
                    .as_ref()
                    .filter(|a| !INCOMING.contains(&a.as_str()))
                {
                    let why = format!("allowIncoming is all, follows or none, not {odd}");
                    return Err(Failure::invalid(why));
                }
                if let Some(allow) = allow_incoming {
                    to.values.push((ALLOW_INCOMING.into(), json(&allow)));
                }
            }
            Pref::ContentFilters(filters) => {
                for (name, setting) in filters.labels() {
                    if let Some(odd) = setting
                        .as_ref()
                        .filter(|s| !VISIBILITY.contains(&s.as_str()))
                    {
                        let why = format!("{name} is ignore, warn or hide, not {odd}");
                        return Err(Failure::invalid(why));
                    }
                }
                if filters != ContentFilters::default() {
                    to.values.push((CONTENT_FILTERS.into(), json(&filters)));
                }
            }
        }
    }
    Ok(to)
}

/// What the index keeps, as preferences: a kind with nothing kept is
/// left out, as is a value that no longer reads as what its key holds.
fn read(kept: Preferences) -> Vec<Pref> {
    let value = |key: &str| {
        let found = kept.values.iter().find(|(k, _)| k == key);
        found.and_then(|(_, v)| serde_json::from_str::<Value>(v).ok())
    };
    let mut prefs = Vec::new();
    if let Some(items) = value("pinnedFeeds").and_then(|v| serde_json::from_value(v).ok()) {
        prefs.push(Pref::PinnedFeeds { items });
    }
    let include_exif = value("includeExif").and_then(|v| v.as_bool());
    let include_location = value("includeLocation").and_then(|v| v.as_bool());
    if include_exif.is_some() || include_location.is_some() {
        prefs.push(Pref::PhotoMetadata {
            include_exif,
            include_location,
        });
    }
    if let Some(Value::String(theme)) = value("theme") {
        prefs.push(Pref::Theme { theme });
    }
    if !kept.notifications.is_empty() {
        let kinds = kept.notifications.into_iter().map(|n| {
            let from = if n.from_follows { "follows" } else { "all" };
            let reach = Reach {
                push: n.push,
                in_app: n.in_app,
                from: from.into(),
            };
            (n.kind, reach)
        });
        prefs.push(Pref::Notifications(kinds.collect()));
    }
    let dismissed = value(DISMISSED_INVITES).and_then(|v| serde_json::from_value(v).ok());
    if let Some(items) = dismissed {
        prefs.push(Pref::DismissedInvites { items });
    }
    let dismissed = value(DISMISSED_NOTICES).and_then(|v| serde_json::from_value(v).ok());
    if let Some(items) = dismissed {
        prefs.push(Pref::DismissedNotices { items });
    }
    if let Some(Value::String(allow)) = value(ALLOW_INCOMING) {
        prefs.push(Pref::Chat {
            allow_incoming: Some(allow),
        });
    }
    let filters = value(CONTENT_FILTERS).and_then(|v| serde_json::from_value(v).ok());
    if let Some(filters) = filters {
        prefs.push(Pref::ContentFilters(filters));
    }
    prefs
}

/// `value` as JSON text.
fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("a preference serializes")
}

fn index(app: &App) -> Result<&crate::index::Index, Failure> {
    let why = "this server keeps no index";
    let none = || Failure::new(StatusCode::NOT_IMPLEMENTED, "MethodNotImplemented", why);
    app.index.as_deref().ok_or_else(none)
}

/// `social.grain.actor.getPreferences`: the caller's, which only an
/// account may ask for.
pub async fn get_preferences(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::viewer(&app, &headers, GET).await?;
    let did = did.ok_or_else(Failure::authentication_required)?;
    crate::viewer::unshared();
    let prefs = read(index.preferences(&did, KEYS)?);
    Ok(Json(json!({ "preferences": prefs })))
}

#[derive(Deserialize)]
struct Input {
    preferences: Vec<Pref>,
}

/// `social.grain.actor.putPreferences`: the caller's set to the input,
/// every kind it leaves out unset.
pub async fn put_preferences(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::writer(&app, &headers, PUT).await?;
    let input: Input = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{preferences}}: {e}")))?;
    let to = kept(input.preferences)?;
    index.put_preferences(&did, KEYS, &to, &grain::keys::now_iso())?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct One {
    preference: Pref,
}

/// `social.grain.actor.setPreference`: the caller's preference of the
/// input's kind set to it, every other kind left as it is, answering the
/// whole set after.
pub async fn set_preference(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::writer(&app, &headers, SET).await?;
    let input: One = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{preference}}: {e}")))?;
    let (keys, notifications) = input.preference.kept_in();
    let to = kept(vec![input.preference])?;
    let now = grain::keys::now_iso();
    let after = index.set_preference(&did, keys, notifications, &to, KEYS, &now)?;
    Ok(Json(json!({ "preferences": read(after) })))
}

/// `editPinnedFeeds`' input.
#[derive(Deserialize)]
struct Editing {
    op: String,
    item: Option<PinnedFeed>,
    id: Option<String>,
    defaults: Option<Vec<PinnedFeed>>,
}

impl Editing {
    /// The edit it asks for and the pins to start from where none are
    /// saved (its `defaults`, else [`default_pins`]), or why it is no edit.
    fn parse(self) -> Result<(PinEdit, Vec<PinnedFeed>), Failure> {
        let Editing {
            op,
            item,
            id,
            defaults,
        } = self;
        let defaults = defaults.unwrap_or_else(default_pins);
        if defaults.len() > MOST_DEFAULTS {
            let why = format!("at most {MOST_DEFAULTS} feeds are defaults");
            return Err(Failure::invalid(why));
        }
        if let Some(why) = defaults.iter().find_map(PinnedFeed::odd) {
            return Err(Failure::invalid(why));
        }
        let id = || match id {
            Some(id) if !id.is_empty() && id.len() <= ID_LEN => Ok(id),
            _ => Err(Failure::invalid(format!(
                "{op} takes the id of a pinned feed"
            ))),
        };
        let edit = match op.as_str() {
            "add" => {
                let item = item.ok_or_else(|| Failure::invalid("add takes the item to pin"))?;
                if let Some(why) = item.odd() {
                    return Err(Failure::invalid(why));
                }
                PinEdit::Add(item)
            }
            "remove" => PinEdit::Remove(id()?),
            "moveUp" => PinEdit::Move(id()?, -1),
            "moveDown" => PinEdit::Move(id()?, 1),
            op => {
                let why = format!("op is add, remove, moveUp or moveDown, not {op}");
                return Err(Failure::invalid(why));
            }
        };
        Ok((edit, defaults))
    }
}

/// `social.grain.actor.editPinnedFeeds`: one feed of the caller's pinned
/// added, taken out or moved, as the index holds them now, so that a page
/// drawn before another edit never writes back what it drew; where the
/// caller saved none, from the defaults. An edit that changes nothing
/// writes nothing. Answers the whole set after, as `setPreference` does.
pub async fn edit_pinned_feeds(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::writer(&app, &headers, EDIT_PINS).await?;
    let input: Editing = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{op, item, id}}: {e}")))?;
    let (edit, defaults) = input.parse()?;
    let now = grain::keys::now_iso();
    let after = index.edit_preference(&did, "pinnedFeeds", KEYS, &now, |kept| {
        let saved = kept.and_then(|v| serde_json::from_str::<Vec<PinnedFeed>>(v).ok());
        edit.apply(saved.unwrap_or(defaults))
            .map(|pins| json(&pins))
    })?;
    Ok(Json(json!({ "preferences": read(after) })))
}

#[derive(Deserialize)]
struct Dismissing {
    group: String,
}

/// `social.grain.group.dismissInvite`: `group` added to the caller's
/// invites dismissed, where it is not already, every other preference
/// left as it is.
pub async fn dismiss_invite(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let index = index(&app)?;
    let did = crate::viewer::writer(&app, &headers, DISMISS_INVITE).await?;
    let input: Dismissing = serde_json::from_slice(&body)
        .map_err(|e| Failure::invalid(format!("the input is not {{group}}: {e}")))?;
    if !input.group.starts_with("did:") {
        let why = format!("{} is not a group's DID", input.group);
        return Err(Failure::invalid(why));
    }
    index.dismiss_invite(&did, &input.group, &grain::keys::now_iso())?;
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs(value: Value) -> Vec<Pref> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn preferences_keep_and_read_back_as_they_were() {
        let set = prefs(json!([
            {
                "$type": "social.grain.actor.defs#pinnedFeedsPref",
                "items": [{ "id": "recent", "label": "Recent", "type": "feed", "path": "/" }],
            },
            { "$type": "social.grain.actor.defs#photoMetadataPref", "includeExif": false },
            { "$type": "social.grain.actor.defs#themePref", "theme": "dark" },
            {
                "$type": "social.grain.actor.defs#notificationsPref",
                "follows": { "push": false, "inApp": true, "from": "follows" },
                "comments": { "push": true, "inApp": false, "from": "all" },
            },
            {
                "$type": "social.grain.actor.defs#dismissedInvitesPref",
                "items": [{ "group": "did:plc:g" }],
            },
            {
                "$type": "social.grain.actor.defs#dismissedNoticesPref",
                "items": [{ "notice": "groups" }],
            },
        ]));
        let to = kept(set.clone()).unwrap();
        assert_eq!(
            to.values
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            [
                "pinnedFeeds",
                "includeExif",
                "theme",
                "dismissedInvites",
                "dismissedNotices"
            ]
        );
        let follows = to
            .notifications
            .iter()
            .find(|n| n.kind == "follows")
            .unwrap();
        assert!(!follows.push && follows.in_app && follows.from_follows);
        assert_eq!(read(to), set);
        assert!(read(Preferences::default()).is_empty());
    }

    #[test]
    fn what_is_not_a_preference_is_refused_or_read_as_none() {
        let twice = prefs(json!([
            { "$type": "social.grain.actor.defs#themePref", "theme": "dark" },
            { "$type": "social.grain.actor.defs#themePref", "theme": "light" },
        ]));
        assert_eq!(kept(twice).unwrap_err().error, "InvalidRequest");
        let odd = prefs(json!([{
            "$type": "social.grain.actor.defs#notificationsPref",
            "likes": { "push": true, "inApp": true, "from": "all" },
        }]));
        assert_eq!(kept(odd).unwrap_err().error, "InvalidRequest");
        let typo = prefs(json!([{
            "$type": "social.grain.actor.defs#notificationsPref",
            "follows": { "push": true, "inApp": true, "from": "follow" },
        }]));
        assert_eq!(kept(typo).unwrap_err().error, "InvalidRequest");
        let followed = prefs(json!([{
            "$type": "social.grain.actor.defs#notificationsPref",
            "moderation": { "push": false, "inApp": true, "from": "follows" },
        }]));
        assert_eq!(kept(followed).unwrap_err().error, "InvalidRequest");
        let handle = prefs(json!([{
            "$type": "social.grain.actor.defs#dismissedInvitesPref",
            "items": [{ "group": "rides.example.com" }],
        }]));
        assert_eq!(kept(handle).unwrap_err().error, "InvalidRequest");
        let unnamed = prefs(json!([{
            "$type": "social.grain.actor.defs#dismissedNoticesPref",
            "items": [{ "notice": "" }],
        }]));
        assert_eq!(kept(unnamed).unwrap_err().error, "InvalidRequest");
        let long = prefs(json!([{
            "$type": "social.grain.actor.defs#dismissedNoticesPref",
            "items": [{ "notice": "n".repeat(NOTICE_LEN + 1) }],
        }]));
        assert_eq!(kept(long).unwrap_err().error, "InvalidRequest");
        let many = prefs(json!([{
            "$type": "social.grain.actor.defs#dismissedNoticesPref",
            "items": vec![json!({ "notice": "groups" }); MOST_NOTICES + 1],
        }]));
        assert_eq!(kept(many).unwrap_err().error, "InvalidRequest");
        assert!(serde_json::from_value::<Vec<Pref>>(json!([{ "$type": "other" }])).is_err());
        // Values kept another way read as nothing.
        let stale = Preferences {
            values: vec![
                ("pinnedFeeds".into(), "{}".into()),
                ("includeExif".into(), "not json".into()),
                ("theme".into(), "1".into()),
                ("dismissedInvites".into(), r#"["did:plc:g"]"#.into()),
                ("dismissedNotices".into(), r#"["groups"]"#.into()),
            ],
            notifications: Vec::new(),
        };
        assert!(read(stale).is_empty());
    }

    #[test]
    fn who_may_start_a_conversation_is_kept_unless_unset() {
        let all =
            prefs(json!([{ "$type": "social.grain.actor.defs#chatPref", "allowIncoming": "all" }]));
        let to = kept(all.clone()).unwrap();
        assert_eq!(
            to.values,
            [("allowIncoming".to_string(), "\"all\"".to_string())]
        );
        assert_eq!(read(to), all);
        let unset = prefs(json!([{ "$type": "social.grain.actor.defs#chatPref" }]));
        assert!(
            kept(unset).unwrap().values.is_empty(),
            "follows, as none set is"
        );
        let odd = prefs(
            json!([{ "$type": "social.grain.actor.defs#chatPref", "allowIncoming": "friends" }]),
        );
        assert_eq!(kept(odd).unwrap_err().error, "InvalidRequest");
    }

    #[test]
    fn content_filters_are_kept_unless_all_default() {
        let on = prefs(json!([{
            "$type": "social.grain.actor.defs#contentFiltersPref",
            "adultContent": true,
            "porn": "warn",
            "graphicMedia": "ignore",
        }]));
        let to = kept(on.clone()).unwrap();
        assert_eq!(
            to.values,
            [(
                "contentFilters".to_string(),
                r#"{"adultContent":true,"porn":"warn","graphicMedia":"ignore"}"#.to_string()
            )]
        );
        assert_eq!(read(to), on);
        let unset = prefs(json!([{ "$type": "social.grain.actor.defs#contentFiltersPref" }]));
        assert!(kept(unset).unwrap().values.is_empty());
        let odd = prefs(json!([{
            "$type": "social.grain.actor.defs#contentFiltersPref",
            "nudity": "show",
        }]));
        assert_eq!(kept(odd).unwrap_err().error, "InvalidRequest");
    }

    fn pins(ids: &[&str]) -> Vec<PinnedFeed> {
        let pin = |id: &&str| PinnedFeed::feed(id, id, &format!("/feeds/{id}"));
        ids.iter().map(pin).collect()
    }

    fn ids(pins: Option<Vec<PinnedFeed>>) -> Option<Vec<String>> {
        pins.map(|p| p.into_iter().map(|p| p.id).collect())
    }

    #[test]
    fn a_pin_edit_changes_one_feed_or_nothing() {
        let now = || pins(&["foryou", "following", "camera:X"]);
        let add = PinEdit::Add(pins(&["hashtag:Y"]).remove(0));
        assert_eq!(
            ids(add.apply(now())),
            Some(vec![
                "foryou".into(),
                "following".into(),
                "camera:X".into(),
                "hashtag:Y".into()
            ])
        );
        let again = PinEdit::Add(pins(&["camera:X"]).remove(0));
        assert_eq!(again.apply(now()), None, "pinned already");
        let take = PinEdit::Remove("following".into());
        assert_eq!(
            ids(take.apply(now())),
            Some(vec!["foryou".into(), "camera:X".into()])
        );
        assert_eq!(PinEdit::Remove("recent".into()).apply(now()), None);
        let up = PinEdit::Move("camera:X".into(), -1);
        assert_eq!(
            ids(up.apply(now())),
            Some(vec!["foryou".into(), "camera:X".into(), "following".into()])
        );
        let down = PinEdit::Move("foryou".into(), 1);
        assert_eq!(
            ids(down.apply(now())),
            Some(vec!["following".into(), "foryou".into(), "camera:X".into()])
        );
        // Past an end, or a feed not pinned: nothing.
        assert_eq!(PinEdit::Move("foryou".into(), -1).apply(now()), None);
        assert_eq!(PinEdit::Move("camera:X".into(), 1).apply(now()), None);
        assert_eq!(PinEdit::Move("recent".into(), 1).apply(now()), None);
        assert_eq!(PinEdit::Move("x".into(), 1).apply(Vec::new()), None);
    }

    #[test]
    fn a_pin_edit_reads_its_input_or_says_why_not() {
        let parse = |v: Value| serde_json::from_value::<Editing>(v).unwrap().parse();
        let item =
            json!({ "id": "hashtag:Y", "label": "Y", "type": "hashtag", "path": "/hashtags/Y" });
        let (edit, defaults) = parse(json!({ "op": "add", "item": item })).unwrap();
        assert!(matches!(&edit, PinEdit::Add(p) if p.id == "hashtag:Y"));
        assert_eq!(defaults, default_pins());
        let given = json!([{ "id": "foryou", "label": "Für dich", "type": "feed", "path": "/feeds/for-you" }]);
        let (edit, defaults) =
            parse(json!({ "op": "moveDown", "id": "foryou", "defaults": given })).unwrap();
        assert_eq!(edit, PinEdit::Move("foryou".into(), 1));
        assert_eq!(defaults[0].label, "Für dich");
        assert_eq!(
            parse(json!({ "op": "moveUp", "id": "a" })).unwrap().0,
            PinEdit::Move("a".into(), -1)
        );
        assert_eq!(
            parse(json!({ "op": "remove", "id": "a" })).unwrap().0,
            PinEdit::Remove("a".into())
        );
        let long = "x".repeat(ID_LEN + 1);
        let unnamed = json!({ "id": "", "label": "Y", "type": "hashtag", "path": "/" });
        let over = json!({ "id": "a", "label": "l".repeat(641), "type": "feed", "path": "/" });
        for wrong in [
            json!({ "op": "pin", "id": "a" }),
            json!({ "op": "add" }),
            json!({ "op": "add", "item": unnamed }),
            json!({ "op": "add", "item": over }),
            json!({ "op": "remove" }),
            json!({ "op": "moveUp", "id": "" }),
            json!({ "op": "moveDown", "id": long }),
            json!({ "op": "remove", "id": "a", "defaults": vec![item.clone(); MOST_DEFAULTS + 1] }),
            json!({ "op": "remove", "id": "a", "defaults": [unnamed] }),
        ] {
            let failed = parse(wrong.clone()).unwrap_err();
            assert_eq!(failed.error, "InvalidRequest", "{wrong}");
        }
    }
}
