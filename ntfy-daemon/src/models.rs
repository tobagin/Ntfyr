use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::OnceLock;

use futures::stream::Stream;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::Error;

pub const DEFAULT_SERVER: &str = "https://ntfy.sh";
static EMOJI_MAP: OnceLock<HashMap<String, String>> = OnceLock::new();

fn emoji_map() -> &'static HashMap<String, String> {
    EMOJI_MAP.get_or_init(move || {
        serde_json::from_str(include_str!("../data/mailer_emoji_map.json")).unwrap()
    })
}

pub fn validate_topic(topic: &str) -> Result<&str, Error> {
    let re = Regex::new(r"^[\w\-]{1,64}$").unwrap();
    if re.is_match(topic) {
        Ok(topic)
    } else {
        Err(Error::InvalidTopic(topic.to_string()))
    }
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct ReceivedMessage {
    pub id: String,
    pub topic: String,
    /// Links this message to an earlier one it updates/replaces. Set by ntfy's
    /// notification-update feature; equals the original message's `id`.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence_id: Option<String>,
    pub expires: Option<u64>,
    pub message: Option<String>,
    #[serde(default = "Default::default")]
    pub time: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub attachment: Option<Attachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    /// URL to open when the notification body is clicked (ntfy `click` field).
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub click: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<bool>,
    /// ntfy flags markdown bodies with `content_type: "text/markdown"`; this is
    /// the real signal on the wire (the `markdown` bool is not sent).
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
}

impl ReceivedMessage {
    /// Whether the message body should be rendered as Markdown.
    pub fn is_markdown(&self) -> bool {
        self.content_type.as_deref() == Some("text/markdown") || self.markdown == Some(true)
    }
    /// The stable key identifying the notification this message belongs to:
    /// its `sequence_id` if it is an update, otherwise its own `id`.
    pub fn seq_key(&self) -> &str {
        self.sequence_id.as_deref().unwrap_or(&self.id)
    }
    fn extend_with_emojis(&self, text: &mut String) {
        // Add emojis
        for t in &self.tags {
            if let Some(emoji) = emoji_map().get(t) {
                text.push_str(emoji);
            }
        }
    }
    pub fn display_title(&self) -> Option<String> {
        self.title.as_ref().map(|title| {
            let mut title_text = String::new();
            self.extend_with_emojis(&mut title_text);

            if !title_text.is_empty() {
                title_text.push(' ');
            }

            title_text.push_str(title);
            title_text
        })
    }
    pub fn notification_title(&self, subscription: &Subscription) -> String {
        self.display_title()
            .or(if subscription.display_name.is_empty() {
                None
            } else {
                Some(subscription.display_name.to_string())
            })
            .unwrap_or(self.topic.to_string())
    }

    pub fn display_message(&self) -> Option<String> {
        self.message.as_ref().map(|message| {
            let mut out = String::new();
            if self.title.is_none() {
                self.extend_with_emojis(&mut out);
            }
            if !out.is_empty() {
                out.push(' ');
            }

            out.push_str(message);
            out
        })
    }
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct OutgoingMessage {
    pub topic: String,
    pub message: Option<String>,
    #[serde(default = "Default::default")]
    pub time: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub attachment: Option<Attachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MinMessage {
    pub id: String,
    pub topic: String,
    pub time: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub url: url::Url,
    #[serde(rename = "type")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub atype: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires: Option<usize>,
}

impl Attachment {
    pub fn is_image(&self) -> bool {
        let Some(ext) = self.name.split('.').last() else {
            return false;
        };
        ["jpeg", "jpg", "png", "webp", "gif"].contains(&ext)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FilterAction {
    Mute,
    Discard,
    MarkRead,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FilterRule {
    pub name: String,
    pub regex: String,
    pub action: FilterAction,
    /// Match only messages with this exact priority (1-5). None = any.
    #[serde(default)]
    pub priority: Option<i8>,
    /// Match only messages carrying all of these tags. Empty = any.
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Schedule {
    pub start_time: String, // "HH:MM"
    pub end_time: String,
    pub days: Vec<u8>, // 0-6 (Sun-Sat)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subscription {
    pub server: String,
    pub topic: String,
    pub display_name: String,
    pub muted: bool,
    pub archived: bool,
    pub reserved: bool,
    pub symbolic_icon: Option<String>,
    pub read_until: u64,
    /// Earliest server message timestamp we still want to skip when reconnecting.
    /// Separate from `read_until` so new subscriptions can fetch topic history while
    /// marking pre-existing messages as read.
    #[serde(default)]
    pub listen_since: u64,
    #[serde(default)]
    pub rules: Option<Vec<FilterRule>>,
    #[serde(default)]
    pub schedule: Option<Schedule>,
}

impl Subscription {
    pub fn build_url(server: &str, topic: &str, since: u64) -> Result<url::Url, crate::Error> {
        let mut url = url::Url::parse(server)?;
        url.path_segments_mut()
            .map_err(|_| url::ParseError::RelativeUrlWithCannotBeABaseBase)?
            .pop_if_empty()
            .push(topic)
            .push("json");
        url.query_pairs_mut()
            .append_pair("since", &since.to_string());
        Ok(url)
    }
    pub fn build_auth_url(server: &str, topic: &str) -> Result<url::Url, crate::Error> {
        let mut url = url::Url::parse(server)?;
        url.path_segments_mut()
            .map_err(|_| url::ParseError::RelativeUrlWithCannotBeABaseBase)?
            .pop_if_empty()
            .push(topic)
            .push("auth");
        Ok(url)
    }
    pub fn validate(self) -> Result<Self, crate::Error> {
        let mut errs = vec![];
        if let Err(e) = validate_topic(&self.topic) {
            errs.push(e);
        };
        if let Err(e) = Self::build_url(&self.server, &self.topic, 0) {
            errs.push(e);
        };
        if !errs.is_empty() {
            return Err(Error::InvalidSubscription(errs));
        }
        Ok(self)
    }
    pub fn builder(topic: String) -> SubscriptionBuilder {
        SubscriptionBuilder::new(topic)
    }
}

#[derive(Clone)]
pub struct SubscriptionBuilder {
    server: String,
    topic: String,
    muted: bool,
    archived: bool,
    reserved: bool,
    symbolic_icon: Option<String>,
    display_name: String,
    read_until: u64,
    listen_since: u64,
    rules: Option<Vec<FilterRule>>,
    schedule: Option<Schedule>,
}

impl SubscriptionBuilder {
    pub fn new(topic: String) -> Self {
        Self {
            server: DEFAULT_SERVER.to_string(),
            topic,
            muted: false,
            archived: false,
            reserved: false,
            symbolic_icon: None,
            display_name: String::new(),
            read_until: 0,
            listen_since: 0,
            rules: None,
            schedule: None,
        }
    }

    pub fn server(mut self, server: String) -> Self {
        self.server = server;
        self
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    pub fn archived(mut self, archived: bool) -> Self {
        self.archived = archived;
        self
    }

    pub fn reserved(mut self, reserved: bool) -> Self {
        self.reserved = reserved;
        self
    }

    pub fn symbolic_icon(mut self, symbolic_icon: Option<String>) -> Self {
        self.symbolic_icon = symbolic_icon;
        self
    }

    pub fn display_name(mut self, display_name: String) -> Self {
        self.display_name = display_name;
        self
    }

    pub fn read_until(mut self, read_until: u64) -> Self {
        self.read_until = read_until;
        self
    }

    pub fn listen_since(mut self, listen_since: u64) -> Self {
        self.listen_since = listen_since;
        self
    }

    pub fn rules(mut self, rules: Option<Vec<FilterRule>>) -> Self {
        self.rules = rules;
        self
    }

    pub fn schedule(mut self, schedule: Option<Schedule>) -> Self {
        self.schedule = schedule;
        self
    }

    pub fn build(self) -> Result<Subscription, Error> {
        let res = Subscription {
            server: self.server,
            topic: self.topic,
            muted: self.muted,
            archived: self.archived,
            reserved: self.reserved,
            symbolic_icon: self.symbolic_icon,
            display_name: self.display_name,
            read_until: self.read_until,
            listen_since: self.listen_since,
            rules: self.rules,
            schedule: self.schedule,
        };
        res.validate()
    }
}

fn default_method() -> String {
    "POST".to_string()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action")]
pub enum Action {
    #[serde(rename = "view")]
    View {
        label: String,
        url: String,
        #[serde(default)]
        clear: bool,
    },
    #[serde(rename = "http")]
    Http {
        label: String,
        url: String,
        #[serde(default = "default_method")]
        method: String,
        #[serde(default)]
        headers: HashMap<String, String>,
        #[serde(default)]
        body: String,
        #[serde(default)]
        clear: bool,
    },
    #[serde(rename = "broadcast")]
    Broadcast {
        label: String,
        intent: Option<String>,
        #[serde(default)]
        extras: HashMap<String, String>,
        #[serde(default)]
        clear: bool,
    },
}

impl Action {
    /// URL this action opens or targets, if it has one.
    pub fn url(&self) -> Option<&str> {
        match self {
            Action::View { url, .. } | Action::Http { url, .. } => Some(url),
            Action::Broadcast { .. } => None,
        }
    }
}

/// Resolve what a notification activation should do.
///
/// `action_key` is the portal action key: empty for a click on the
/// notification body, otherwise the serialized [`Action`] JSON attached to a
/// button. Returns the URL to open, or `None` when there is nothing to open
/// and the caller should fall back to presenting the window.
pub fn resolve_activation(action_key: &str, stored_click: Option<&str>) -> Option<String> {
    if action_key.is_empty() {
        return stored_click
            .filter(|url| !url.is_empty())
            .map(str::to_string);
    }
    serde_json::from_str::<Action>(action_key)
        .ok()
        .and_then(|action| action.url().map(str::to_string))
        .filter(|url| !url.is_empty())
}

/// Default capacity for [`ClickUrlMap`].
pub const DEFAULT_CLICK_URL_CAPACITY: usize = 128;

/// Bounded `notification_id -> click URL` map.
///
/// Eviction is insertion-order (FIFO): once `capacity` entries are held, the
/// oldest entry is dropped to make room for a new one. Re-setting an existing
/// id replaces its value and refreshes its position; setting `None` (or an
/// empty URL) clears the entry so a stale click URL never outlives the
/// notification it belonged to.
#[derive(Clone, Debug)]
pub struct ClickUrlMap {
    capacity: usize,
    entries: HashMap<String, String>,
    order: VecDeque<String>,
}

impl ClickUrlMap {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn set(&mut self, id: impl Into<String>, click_url: Option<String>) {
        let id = id.into();
        self.remove(&id);
        let Some(url) = click_url.filter(|url| !url.is_empty()) else {
            return;
        };
        while self.entries.len() >= self.capacity {
            match self.order.pop_front() {
                Some(oldest) => {
                    self.entries.remove(&oldest);
                }
                None => break,
            }
        }
        self.order.push_back(id.clone());
        self.entries.insert(id, url);
    }

    pub fn get(&self, id: &str) -> Option<&str> {
        self.entries.get(id).map(String::as_str)
    }

    pub fn remove(&mut self, id: &str) -> Option<String> {
        self.order.retain(|key| key != id);
        self.entries.remove(id)
    }
}

impl Default for ClickUrlMap {
    fn default() -> Self {
        Self::new(DEFAULT_CLICK_URL_CAPACITY)
    }
}

#[derive(Debug, PartialEq, Copy, Clone, Default)]
pub enum Status {
    #[default]
    Down,
    Degraded,
    Up,
}

impl From<u8> for Status {
    fn from(item: u8) -> Self {
        match item {
            0 => Status::Down,
            1 => Status::Degraded,
            2 => Status::Up,
            _ => Status::Down,
        }
    }
}

impl From<Status> for u8 {
    fn from(item: Status) -> Self {
        match item {
            Status::Down => 0,
            Status::Degraded => 1,
            Status::Up => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AuthKind {
    /// Username/password (HTTP Basic) authentication.
    #[default]
    Basic,
    /// Access token (HTTP Bearer) authentication.
    Bearer,
}

impl From<&crate::credentials::Credential> for AuthKind {
    fn from(value: &crate::credentials::Credential) -> Self {
        match value {
            crate::credentials::Credential::Basic { .. } => AuthKind::Basic,
            crate::credentials::Credential::Bearer { .. } => AuthKind::Bearer,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Account {
    pub server: String,
    pub username: Option<String>,
    pub auth_kind: AuthKind,
}

pub struct Notification {
    pub title: String,
    pub body: String,
    pub actions: Vec<Action>,
    /// Stable id for desktop [`NotificationProxy`] (portal): one slot per subscription so new
    /// messages replace the previous portal notification instead of growing shell badge counters.
    pub portal_id: Option<String>,
    /// URL to open when the notification body is clicked (ntfy `click` field).
    pub click: Option<String>,
}

pub trait NotificationProxy: Sync + Send {
    fn send(&self, n: Notification) -> anyhow::Result<()>;
}

pub trait NetworkMonitorProxy: Sync + Send {
    fn listen(&self) -> Pin<Box<dyn Stream<Item = ()>>>;
}

pub struct NullNotifier {}

impl NullNotifier {
    pub fn new() -> Self {
        Self {}
    }
}
impl NotificationProxy for NullNotifier {
    fn send(&self, _n: Notification) -> anyhow::Result<()> {
        Ok(())
    }
}

pub struct NullNetworkMonitor {}

impl NullNetworkMonitor {
    pub fn new() -> Self {
        Self {}
    }
}

impl NetworkMonitorProxy for NullNetworkMonitor {
    fn listen(&self) -> Pin<Box<dyn Stream<Item = ()>>> {
        Box::pin(futures::stream::empty())
    }
}

#[cfg(test)]
mod markdown_tests {
    use super::ReceivedMessage;

    // JSON captured live from ntfy.sh (see issue #25): markdown is flagged by
    // content_type, not a `markdown` boolean.
    #[test]
    fn detects_markdown_from_content_type() {
        let md = r#"{"id":"a","topic":"t","time":1,"event":"message","message":"**b**","content_type":"text/markdown"}"#;
        let msg: ReceivedMessage = serde_json::from_str(md).unwrap();
        assert!(msg.is_markdown());

        let plain = r#"{"id":"b","topic":"t","time":1,"event":"message","message":"hi"}"#;
        let msg: ReceivedMessage = serde_json::from_str(plain).unwrap();
        assert!(!msg.is_markdown());

        let other = r#"{"id":"c","topic":"t","time":1,"event":"message","message":"hi","content_type":"text/plain"}"#;
        let msg: ReceivedMessage = serde_json::from_str(other).unwrap();
        assert!(!msg.is_markdown());
    }

    #[test]
    fn build_url_handles_trailing_slashes_and_subpaths() {
        use super::Subscription;

        for (server, expected) in [
            (
                "https://ntfy.example.com",
                "https://ntfy.example.com/alerts/json?since=0",
            ),
            (
                "https://ntfy.example.com/",
                "https://ntfy.example.com/alerts/json?since=0",
            ),
            (
                "https://example.com/ntfy",
                "https://example.com/ntfy/alerts/json?since=0",
            ),
            (
                "https://example.com/ntfy/",
                "https://example.com/ntfy/alerts/json?since=0",
            ),
        ] {
            let url = Subscription::build_url(server, "alerts", 0).unwrap();
            assert_eq!(url.as_str(), expected);
        }

        let auth_url = Subscription::build_auth_url("https://example.com/ntfy/", "alerts").unwrap();
        assert_eq!(auth_url.as_str(), "https://example.com/ntfy/alerts/auth");
    }
}

#[cfg(test)]
mod activation_tests {
    use super::{resolve_activation, ClickUrlMap, ReceivedMessage};

    #[test]
    fn click_round_trip_is_optional() {
        let plain = r#"{"id":"a","topic":"t","time":1}"#;
        let msg: ReceivedMessage = serde_json::from_str(plain).unwrap();
        assert!(msg.click.is_none());
        let out = serde_json::to_string(&msg).unwrap();
        assert!(!out.contains("click"));

        let with_click = r#"{"id":"a","topic":"t","time":1,"click":"https://example.com/x"}"#;
        let msg: ReceivedMessage = serde_json::from_str(with_click).unwrap();
        assert_eq!(msg.click.as_deref(), Some("https://example.com/x"));
        let out = serde_json::to_string(&msg).unwrap();
        assert!(out.contains(r#""click":"https://example.com/x""#));
        let back: ReceivedMessage = serde_json::from_str(&out).unwrap();
        assert_eq!(back.click, msg.click);
    }

    #[test]
    fn resolve_activation_uses_stored_click_for_body_click() {
        assert_eq!(
            resolve_activation("", Some("https://example.com/body")).as_deref(),
            Some("https://example.com/body")
        );
        assert_eq!(resolve_activation("", None), None);
        assert_eq!(resolve_activation("", Some("")), None);
    }

    #[test]
    fn resolve_activation_parses_action_buttons() {
        let view = r#"{"action":"view","label":"Open","url":"https://example.com/v"}"#;
        assert_eq!(
            resolve_activation(view, Some("https://example.com/body")).as_deref(),
            Some("https://example.com/v")
        );

        let http =
            r#"{"action":"http","label":"Ping","url":"https://example.com/h","method":"POST"}"#;
        assert_eq!(
            resolve_activation(http, None).as_deref(),
            Some("https://example.com/h")
        );

        let broadcast = r#"{"action":"broadcast","label":"Copy","intent":"copy"}"#;
        assert_eq!(
            resolve_activation(broadcast, Some("https://example.com/body")),
            None
        );

        assert_eq!(
            resolve_activation("not json", Some("https://example.com/body")),
            None
        );
        let empty_url = r#"{"action":"view","label":"Open","url":""}"#;
        assert_eq!(resolve_activation(empty_url, None), None);
    }

    #[test]
    fn click_url_map_evicts_oldest_when_full() {
        let mut map = ClickUrlMap::new(2);
        map.set("n1", Some("https://example.com/1".to_string()));
        map.set("n2", Some("https://example.com/2".to_string()));
        assert_eq!(map.len(), 2);

        map.set("n3", Some("https://example.com/3".to_string()));
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("n1"), None);
        assert_eq!(map.get("n2"), Some("https://example.com/2"));
        assert_eq!(map.get("n3"), Some("https://example.com/3"));
    }

    #[test]
    fn click_url_map_replaces_refreshes_and_clears() {
        let mut map = ClickUrlMap::new(2);
        map.set("n1", Some("https://example.com/1".to_string()));
        map.set("n2", Some("https://example.com/2".to_string()));
        // Re-setting n1 replaces its value and makes it newest, so n2 evicts next.
        map.set("n1", Some("https://example.com/1b".to_string()));
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("n1"), Some("https://example.com/1b"));

        map.set("n3", Some("https://example.com/3".to_string()));
        assert_eq!(map.get("n2"), None);
        assert_eq!(map.get("n1"), Some("https://example.com/1b"));
        assert_eq!(map.get("n3"), Some("https://example.com/3"));

        // A message with no click on a reused id clears the stale entry.
        map.set("n1", None);
        assert_eq!(map.get("n1"), None);
        map.set("n3", Some(String::new()));
        assert_eq!(map.get("n3"), None);
        assert!(map.is_empty());
    }

    #[test]
    fn click_url_map_capacity_is_at_least_one() {
        let mut map = ClickUrlMap::new(0);
        assert_eq!(map.capacity(), 1);
        map.set("a", Some("https://example.com/a".to_string()));
        map.set("b", Some("https://example.com/b".to_string()));
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("a"), None);
        assert_eq!(map.get("b"), Some("https://example.com/b"));
    }
}
