use crate::model::{valid_route, Action, Activation, Notification, Source};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// URI scheme used in toast activation arguments. Registering it is Setup's
/// job (per-user, reversible); clicking only ever opens an app screen.
pub const ACTIVATION_SCHEME: &str = "lyfeos-notify";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    path: PathBuf,
    alt: String,
    uri: String,
}

impl Thumbnail {
    pub fn new(path: impl Into<PathBuf>, alt: impl Into<String>) -> Result<Self, DeliveryError> {
        let path = path.into();
        let alt = alt.into();
        if alt.trim().is_empty() || alt.chars().count() > 128 || alt.chars().any(char::is_control) {
            return Err(DeliveryError(
                "thumbnail alt text must contain 1-128 non-control characters".to_owned(),
            ));
        }
        let text = path
            .to_str()
            .ok_or_else(|| DeliveryError("thumbnail path is not valid UTF-8".to_owned()))?;
        if text.is_empty()
            || text.chars().any(char::is_control)
            || text.starts_with("\\\\")
            || text.starts_with("//")
            || text.split(['/', '\\']).any(|component| component == "..")
        {
            return Err(DeliveryError(
                "thumbnail path must be a local absolute path without parent components".to_owned(),
            ));
        }
        let bytes = text.as_bytes();
        let windows = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        let unix = text.starts_with('/');
        if !windows && !unix {
            return Err(DeliveryError(
                "thumbnail path must be a local absolute path".to_owned(),
            ));
        }
        if windows && text[2..].contains(':') {
            return Err(DeliveryError(
                "thumbnail path contains an invalid colon or alternate data stream".to_owned(),
            ));
        }
        let normalized = if windows {
            text.replace('\\', "/")
        } else {
            text.to_owned()
        };
        let encoded = percent_encode(&normalized, windows);
        let uri = if windows {
            format!("file:///{encoded}")
        } else {
            format!("file://{encoded}")
        };
        Ok(Self { path, alt, uri })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn alt(&self) -> &str {
        &self.alt
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery<'a> {
    pub id: u64,
    pub notification: &'a Notification,
    /// false: no popup or sound, straight to the notification center.
    pub popup: bool,
    pub thumbnail: Option<&'a Thumbnail>,
    pub silent: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NotifyOptions<'a> {
    pub thumbnail: Option<&'a Thumbnail>,
    pub silent: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryError(pub String);

impl fmt::Display for DeliveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DeliveryError {}

pub trait DeliveryBackend {
    fn show(&mut self, delivery: &Delivery<'_>) -> Result<(), DeliveryError>;
    /// Removes a shown notification from the notification center.
    fn withdraw(&mut self, id: u64, source: &Source) -> Result<(), DeliveryError>;
    /// Hands future notifications to the system, which shows them even when
    /// the app is closed. Replaces everything this `group` scheduled before.
    fn replace_schedule(
        &mut self,
        _group: &str,
        _items: &[Scheduled],
    ) -> Result<(), DeliveryError> {
        Err(DeliveryError("scheduling is not supported here".to_owned()))
    }
}

/// One notification for the system to show at `at_unix_ms`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scheduled {
    pub at_unix_ms: u64,
    pub notification: Notification,
}

/// Records deliveries in memory. For tests and headless runs.
#[derive(Clone, Debug, Default)]
pub struct FakeBackend {
    pub shown: Vec<(u64, Notification, bool)>,
    pub withdrawn: Vec<u64>,
    pub fail_next: Option<String>,
    pub thumbnails: Vec<(u64, PathBuf)>,
    pub silent: Vec<(u64, bool)>,
    pub scheduled: BTreeMap<String, Vec<Scheduled>>,
}

impl DeliveryBackend for FakeBackend {
    fn show(&mut self, delivery: &Delivery<'_>) -> Result<(), DeliveryError> {
        if let Some(message) = self.fail_next.take() {
            return Err(DeliveryError(message));
        }
        self.shown
            .push((delivery.id, delivery.notification.clone(), delivery.popup));
        self.silent.push((delivery.id, delivery.silent));
        if let Some(thumbnail) = delivery.thumbnail {
            self.thumbnails.push((delivery.id, thumbnail.path.clone()));
        }
        Ok(())
    }

    fn withdraw(&mut self, id: u64, _source: &Source) -> Result<(), DeliveryError> {
        self.withdrawn.push(id);
        Ok(())
    }

    fn replace_schedule(&mut self, group: &str, items: &[Scheduled]) -> Result<(), DeliveryError> {
        if let Some(message) = self.fail_next.take() {
            return Err(DeliveryError(message));
        }
        self.scheduled.insert(group.to_owned(), items.to_vec());
        Ok(())
    }
}

/// Toast tag (unique per notification, max 64 chars on Windows).
pub fn toast_tag(id: u64) -> String {
    format!("n{id}")
}

/// Activation argument for an `Open` action or a click on the toast body.
pub fn activation_uri(id: u64, source: &Source, route: &str) -> String {
    format!("{ACTIVATION_SCHEME}:open?id={id}&source={source}&route={route}")
}

/// Parses activation arguments. Only `open` is understood; any other verb is
/// ignored. A crafted URI can never approve anything.
pub fn parse_activation(uri: &str) -> Option<Activation> {
    let rest = uri
        .strip_prefix(ACTIVATION_SCHEME)?
        .strip_prefix(":open?")?;
    let (mut id, mut source, mut route) = (None, None, None);
    for pair in rest.split('&') {
        let (key, value) = pair.split_once('=')?;
        match key {
            "id" => id = value.parse::<u64>().ok(),
            "source" => source = Source::new(value).ok(),
            "route" => route = Some(value.to_owned()),
            _ => return None,
        }
    }
    let route = route.filter(|r| valid_route(r))?;
    Some(Activation::Open {
        id: id?,
        source: source?,
        route,
    })
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' => {}
            c => out.push(c),
        }
    }
    out
}

/// Builds the toast XML (ToastGeneric template). Pure, so it is tested on
/// every platform. Never sets `scenario="urgent"`: Windows Do Not Disturb
/// stays in charge.
pub fn toast_xml(delivery: &Delivery<'_>) -> String {
    let n = delivery.notification;
    let launch = activation_uri(delivery.id, &n.source, n.source.as_str());
    let mut xml = format!(
        "<toast launch=\"{}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>{}</text>",
        escape(&launch),
        escape(&n.title)
    );
    if !n.body.is_empty() {
        xml.push_str(&format!("<text>{}</text>", escape(&n.body)));
    }
    if let Some(thumbnail) = delivery.thumbnail {
        xml.push_str(&format!(
            "<image src=\"{}\" alt=\"{}\"/>",
            escape(&thumbnail.uri),
            escape(&thumbnail.alt)
        ));
    }
    xml.push_str(&format!(
        "<text placement=\"attribution\">{}</text></binding></visual>",
        escape(n.source.as_str())
    ));
    if !n.actions.is_empty() {
        xml.push_str("<actions>");
        for action in &n.actions {
            match action {
                Action::Open { label, route } => xml.push_str(&format!(
                    "<action content=\"{}\" arguments=\"{}\" activationType=\"protocol\"/>",
                    escape(label),
                    escape(&activation_uri(delivery.id, &n.source, route))
                )),
                Action::Dismiss => xml.push_str(
                    "<action content=\"\" arguments=\"dismiss\" activationType=\"system\"/>",
                ),
            }
        }
        xml.push_str("</actions>");
    }
    if !delivery.popup || delivery.silent {
        xml.push_str("<audio silent=\"true\"/>");
    }
    xml.push_str("</toast>");
    xml
}

fn percent_encode(value: &str, windows: bool) -> String {
    let mut output = String::new();
    for (index, byte) in value.bytes().enumerate() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/')
            || (windows && index == 1 && byte == b':')
        {
            output.push(char::from(byte));
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}
