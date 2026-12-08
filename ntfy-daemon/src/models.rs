use std::collections::HashMap;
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
