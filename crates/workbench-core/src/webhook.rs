//! Provider-neutral webhook events, signature verification, and delivery
//! records. Provider adapters live in `workbench-adapters`; this module owns the
//! shape every surface and the store share.

use crate::{Error, Result};
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

/// Source-control provider that produced a delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Forge {
    Forgejo,
    Github,
}

impl Forge {
    pub fn as_str(self) -> &'static str {
        match self {
            Forge::Forgejo => "forgejo",
            Forge::Github => "github",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "forgejo" => Some(Forge::Forgejo),
            "github" => Some(Forge::Github),
            _ => None,
        }
    }
}

/// Normalized event kind. Provider-specific names are mapped by the adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookEventKind {
    PullRequest,
    Issue,
    IssueComment,
    PullRequestComment,
    Push,
    Unsupported,
}

impl WebhookEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            WebhookEventKind::PullRequest => "pull_request",
            WebhookEventKind::Issue => "issue",
            WebhookEventKind::IssueComment => "issue_comment",
            WebhookEventKind::PullRequestComment => "pull_request_comment",
            WebhookEventKind::Push => "push",
            WebhookEventKind::Unsupported => "unsupported",
        }
    }

    /// Parses only the kind a trigger may name; `unsupported` is not a trigger
    /// event.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pull_request" => Some(WebhookEventKind::PullRequest),
            "issue" => Some(WebhookEventKind::Issue),
            "issue_comment" => Some(WebhookEventKind::IssueComment),
            "pull_request_comment" => Some(WebhookEventKind::PullRequestComment),
            "push" => Some(WebhookEventKind::Push),
            _ => None,
        }
    }
}

/// Repository identity from a verified payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
    pub full_name: String,
    pub html_url: String,
}

/// One verified, provider-neutral delivery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookEvent {
    pub provider: Forge,
    pub kind: WebhookEventKind,
    /// Provider delivery id, from a header or a content hash.
    pub delivery_id: String,
    /// Raw provider event name, kept for the audit trail.
    pub event: String,
    pub action: String,
    pub actor: String,
    pub repository: RepoRef,
    pub number: Option<u64>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    pub head_sha: Option<String>,
    pub base_ref: Option<String>,
    /// Pushed or checked-out ref, when the payload names one.
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Received,
    Ignored,
    Queued,
    Failed,
}

impl DeliveryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            DeliveryStatus::Received => "received",
            DeliveryStatus::Ignored => "ignored",
            DeliveryStatus::Queued => "queued",
            DeliveryStatus::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "received" => Some(DeliveryStatus::Received),
            "ignored" => Some(DeliveryStatus::Ignored),
            "queued" => Some(DeliveryStatus::Queued),
            "failed" => Some(DeliveryStatus::Failed),
            _ => None,
        }
    }
}

/// Stored outcome of one webhook delivery. The raw payload stays in the store
/// and is never part of this response shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delivery {
    pub id: Uuid,
    pub provider: Forge,
    pub provider_delivery_id: String,
    pub event: String,
    pub action: String,
    pub repository: String,
    pub number: Option<u64>,
    pub actor: String,
    pub status: DeliveryStatus,
    pub reason: Option<String>,
    pub run_id: Option<Uuid>,
    pub received_at: DateTime<Utc>,
}

impl Delivery {
    pub fn new(event: &WebhookEvent) -> Self {
        Self {
            id: Uuid::new_v4(),
            provider: event.provider,
            provider_delivery_id: event.delivery_id.clone(),
            event: event.event.clone(),
            action: event.action.clone(),
            repository: event.repository.full_name.clone(),
            number: event.number,
            actor: event.actor.clone(),
            status: DeliveryStatus::Received,
            reason: None,
            run_id: None,
            received_at: Utc::now(),
        }
    }
}

/// HTTP response for an accepted delivery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookReceipt {
    pub id: Uuid,
    pub delivery_id: String,
    pub status: DeliveryStatus,
    pub run_id: Option<Uuid>,
    pub reason: Option<String>,
}

impl From<&Delivery> for WebhookReceipt {
    fn from(delivery: &Delivery) -> Self {
        Self {
            id: delivery.id,
            delivery_id: delivery.provider_delivery_id.clone(),
            status: delivery.status,
            run_id: delivery.run_id,
            reason: delivery.reason.clone(),
        }
    }
}

/// Raw request handed to a provider adapter. Header names are lowercased and
/// duplicate values are preserved so a repeated signature header is detectable.
#[derive(Debug, Clone)]
pub struct WebhookRequest {
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl WebhookRequest {
    pub fn new(
        headers: impl IntoIterator<Item = (String, String)>,
        body: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            headers: headers
                .into_iter()
                .map(|(name, value)| (name.to_ascii_lowercase(), value))
                .collect(),
            body: body.into(),
        }
    }

    /// Returns the single value for a header, `None` when absent, and an error
    /// when the header was sent more than once.
    pub fn unique_header(&self, name: &str) -> Result<Option<&str>> {
        let mut values = self
            .headers
            .iter()
            .filter(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str());
        let first = values.next();
        if values.next().is_some() {
            return Err(Error::Webhook(format!("duplicate `{name}` header")));
        }
        Ok(first)
    }
}

/// Verifies and parses deliveries for one provider.
pub trait WebhookProvider: Send + Sync {
    fn forge(&self) -> Forge;
    /// The organization or owner deliveries must belong to.
    fn owner(&self) -> &str;
    /// Constant-time HMAC check over the raw body.
    fn verify(&self, request: &WebhookRequest) -> Result<()>;
    /// Returns a normalized event or a parse error for a signed body that is
    /// not valid for its declared kind.
    fn normalize(&self, request: &WebhookRequest) -> Result<WebhookEvent>;
}

/// Hex HMAC-SHA256 of `body`. Used by adapters to verify, and by tests and
/// tooling to sign fixtures.
pub fn hmac_sha256_hex(secret: &str, body: &[u8]) -> String {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(body);
    to_hex(mac.finalize().into_bytes().as_slice())
}

/// Constant-time verification of a hex HMAC-SHA256 signature.
pub fn verify_hmac_sha256_hex(secret: &str, body: &[u8], signature_hex: &str) -> bool {
    let Some(expected) = from_hex(signature_hex.trim()) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&expected).is_ok()
}

/// Hex SHA-256 of `body`. Used for a delivery id when the provider sends none.
pub fn sha256_hex(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    to_hex(digest.as_slice())
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

fn from_hex(value: &str) -> Option<Vec<u8>> {
    let bytes = value.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
    }
    Some(out)
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(headers: &[(&str, &str)], body: &str) -> WebhookRequest {
        WebhookRequest::new(
            headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string())),
            body.as_bytes(),
        )
    }

    #[test]
    fn hmac_matches_the_rfc_4231_vector() {
        assert_eq!(
            hmac_sha256_hex("Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn signature_verification_is_hex_and_constant_time_checked() {
        let signature = hmac_sha256_hex("secret", b"payload");
        assert!(verify_hmac_sha256_hex("secret", b"payload", &signature));
        assert!(verify_hmac_sha256_hex(
            "secret",
            b"payload",
            &signature.to_ascii_uppercase()
        ));
        assert!(!verify_hmac_sha256_hex("other", b"payload", &signature));
        assert!(!verify_hmac_sha256_hex("secret", b"tampered", &signature));
        assert!(!verify_hmac_sha256_hex("secret", b"payload", "not-hex"));
        assert!(!verify_hmac_sha256_hex("secret", b"payload", ""));
    }

    #[test]
    fn sha256_hex_matches_the_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn duplicate_headers_are_rejected() {
        let request = request(
            &[
                ("x-forgejo-signature", "one"),
                ("X-Forgejo-Signature", "two"),
            ],
            "{}",
        );
        assert!(request.unique_header("x-forgejo-signature").is_err());
        assert_eq!(request.unique_header("x-gitea-signature").unwrap(), None);
    }

    #[test]
    fn statuses_and_kinds_round_trip_through_wire_values() {
        for status in [
            DeliveryStatus::Received,
            DeliveryStatus::Ignored,
            DeliveryStatus::Queued,
            DeliveryStatus::Failed,
        ] {
            assert_eq!(DeliveryStatus::parse(status.as_str()), Some(status));
            assert_eq!(
                serde_json::to_value(status).unwrap(),
                serde_json::json!(status.as_str())
            );
        }
        for kind in [
            WebhookEventKind::PullRequest,
            WebhookEventKind::Issue,
            WebhookEventKind::IssueComment,
            WebhookEventKind::PullRequestComment,
            WebhookEventKind::Push,
            WebhookEventKind::Unsupported,
        ] {
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind.as_str())
            );
        }
    }

    #[test]
    fn forge_round_trips_and_rejects_unknown_values() {
        for forge in [Forge::Forgejo, Forge::Github] {
            assert_eq!(Forge::parse(forge.as_str()), Some(forge));
            assert_eq!(serde_json::to_value(forge).unwrap(), forge.as_str());
        }
        assert_eq!(Forge::parse("gitlab"), None);
    }
}
