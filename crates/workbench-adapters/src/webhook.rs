//! Forgejo and GitHub webhook adapters: header/signature handling and payload
//! normalization into `workbench_core::webhook`.

use serde_json::Value;
use workbench_core::webhook::{
    sha256_hex, verify_hmac_sha256_hex, Forge, RepoRef, WebhookEvent, WebhookEventKind,
    WebhookProvider, WebhookRequest,
};
use workbench_core::{Error, ForgejoWebhookConfig, GithubConfig, Result};

const FORGEJO_SIGNATURE_HEADERS: [&str; 2] = ["x-forgejo-signature", "x-gitea-signature"];
const FORGEJO_EVENT_HEADERS: [&str; 2] = ["x-forgejo-event", "x-gitea-event"];
const FORGEJO_DELIVERY_HEADERS: [&str; 2] = ["x-forgejo-delivery", "x-gitea-delivery"];
const GITHUB_SIGNATURE_HEADER: &str = "x-hub-signature-256";

pub struct ForgejoWebhook {
    owner: String,
    secret: String,
}

impl ForgejoWebhook {
    pub fn new(config: &ForgejoWebhookConfig) -> Self {
        Self {
            owner: config.owner().to_string(),
            secret: config.secret().to_string(),
        }
    }
}

impl WebhookProvider for ForgejoWebhook {
    fn forge(&self) -> Forge {
        Forge::Forgejo
    }

    fn owner(&self) -> &str {
        &self.owner
    }

    fn verify(&self, request: &WebhookRequest) -> Result<()> {
        let signature = one_of(request, &FORGEJO_SIGNATURE_HEADERS)?
            .ok_or_else(|| Error::Webhook("missing Forgejo signature header".into()))?;
        let signature = signature.strip_prefix("sha256=").unwrap_or(signature);
        if verify_hmac_sha256_hex(&self.secret, &request.body, signature) {
            Ok(())
        } else {
            Err(Error::Webhook("invalid Forgejo signature".into()))
        }
    }

    fn normalize(&self, request: &WebhookRequest) -> Result<WebhookEvent> {
        let event = one_of(request, &FORGEJO_EVENT_HEADERS)?
            .ok_or_else(|| Error::Webhook("missing Forgejo event header".into()))?
            .to_string();
        let delivery_id = one_of(request, &FORGEJO_DELIVERY_HEADERS)?
            .map(str::to_string)
            .unwrap_or_else(|| content_delivery_id(Forge::Forgejo, &event, &request.body));
        normalize_payload(Forge::Forgejo, &event, delivery_id, &request.body)
    }
}

pub struct GithubWebhook {
    owner: String,
    secret: String,
}

impl GithubWebhook {
    pub fn new(config: &GithubConfig) -> Self {
        Self {
            owner: config.owner().to_string(),
            secret: config.webhook_secret().to_string(),
        }
    }
}

impl WebhookProvider for GithubWebhook {
    fn forge(&self) -> Forge {
        Forge::Github
    }

    fn owner(&self) -> &str {
        &self.owner
    }

    fn verify(&self, request: &WebhookRequest) -> Result<()> {
        let header = request
            .unique_header(GITHUB_SIGNATURE_HEADER)?
            .ok_or_else(|| Error::Webhook("missing GitHub signature header".into()))?;
        let signature = header
            .strip_prefix("sha256=")
            .ok_or_else(|| Error::Webhook("unsupported GitHub signature scheme".into()))?;
        if verify_hmac_sha256_hex(&self.secret, &request.body, signature) {
            Ok(())
        } else {
            Err(Error::Webhook("invalid GitHub signature".into()))
        }
    }

    fn normalize(&self, request: &WebhookRequest) -> Result<WebhookEvent> {
        let event = request
            .unique_header("x-github-event")?
            .ok_or_else(|| Error::Webhook("missing GitHub event header".into()))?
            .to_string();
        let delivery_id = request
            .unique_header("x-github-delivery")?
            .map(str::to_string)
            .unwrap_or_else(|| content_delivery_id(Forge::Github, &event, &request.body));
        normalize_payload(Forge::Github, &event, delivery_id, &request.body)
    }
}

/// Reads the one present header among aliases; conflicting aliases are an
/// error so a request cannot smuggle two different signatures.
fn one_of<'a>(request: &'a WebhookRequest, names: &[&str]) -> Result<Option<&'a str>> {
    let mut found = Vec::new();
    for name in names {
        if let Some(value) = request.unique_header(name)? {
            found.push(value);
        }
    }
    match found.as_slice() {
        [] => Ok(None),
        [value] => Ok(Some(value)),
        _ => Err(Error::Webhook(
            "conflicting provider header values".to_string(),
        )),
    }
}

fn content_delivery_id(forge: Forge, event: &str, body: &[u8]) -> String {
    let mut input = Vec::with_capacity(forge.as_str().len() + event.len() + body.len() + 2);
    input.extend_from_slice(forge.as_str().as_bytes());
    input.push(b'\n');
    input.extend_from_slice(event.as_bytes());
    input.push(b'\n');
    input.extend_from_slice(body);
    format!("sha256:{}", sha256_hex(&input))
}

fn normalize_payload(
    forge: Forge,
    event: &str,
    delivery_id: String,
    body: &[u8],
) -> Result<WebhookEvent> {
    let payload: Value = serde_json::from_slice(body)
        .map_err(|_| Error::Webhook("payload is not valid JSON".to_string()))?;
    let repository = repository(&payload)
        .ok_or_else(|| Error::Webhook("payload has no repository identity".to_string()))?;
    let action = string(&payload, &["action"]).unwrap_or_default();
    let actor = string(&payload, &["sender", "login"])
        .or_else(|| string(&payload, &["sender", "username"]))
        .unwrap_or_else(|| "unknown".to_string());

    let (kind, number, title, body_text, url, head_sha, base_ref, reference) = match (forge, event)
    {
        (_, "pull_request") => {
            let pull_request = payload.get("pull_request");
            (
                WebhookEventKind::PullRequest,
                number(&payload, &["number"])
                    .or_else(|| pull_request.and_then(|value| number(value, &["number"]))),
                pull_request.and_then(|value| string(value, &["title"])),
                pull_request.and_then(|value| string(value, &["body"])),
                pull_request.and_then(|value| string(value, &["html_url"])),
                pull_request.and_then(|value| string(value, &["head", "sha"])),
                pull_request.and_then(|value| string(value, &["base", "ref"])),
                pull_request.and_then(|value| string(value, &["head", "ref"])),
            )
        }
        (_, "issues") => {
            let issue = payload.get("issue");
            (
                WebhookEventKind::Issue,
                number(&payload, &["number"])
                    .or_else(|| issue.and_then(|value| number(value, &["number"]))),
                issue.and_then(|value| string(value, &["title"])),
                issue.and_then(|value| string(value, &["body"])),
                issue.and_then(|value| string(value, &["html_url"])),
                None,
                None,
                None,
            )
        }
        (_, "issue_comment") => {
            let issue = payload.get("issue");
            let comment = payload.get("comment");
            (
                WebhookEventKind::IssueComment,
                number(&payload, &["number"])
                    .or_else(|| issue.and_then(|value| number(value, &["number"]))),
                issue.and_then(|value| string(value, &["title"])),
                comment.and_then(|value| string(value, &["body"])),
                comment.and_then(|value| string(value, &["html_url"])),
                None,
                None,
                None,
            )
        }
        (Forge::Forgejo, "pull_request_comment")
        | (Forge::Github, "pull_request_review_comment") => {
            let pull_request = payload.get("pull_request");
            let issue = payload.get("issue");
            let comment = payload.get("comment");
            (
                WebhookEventKind::PullRequestComment,
                pull_request
                    .and_then(|value| number(value, &["number"]))
                    .or_else(|| issue.and_then(|value| number(value, &["number"])))
                    .or_else(|| {
                        comment
                            .and_then(|value| string(value, &["pull_request_url"]))
                            .and_then(|url| url.rsplit('/').next()?.parse().ok())
                    }),
                pull_request
                    .and_then(|value| string(value, &["title"]))
                    .or_else(|| issue.and_then(|value| string(value, &["title"]))),
                comment.and_then(|value| string(value, &["body"])),
                comment.and_then(|value| string(value, &["html_url"])),
                pull_request.and_then(|value| string(value, &["head", "sha"])),
                pull_request.and_then(|value| string(value, &["base", "ref"])),
                pull_request.and_then(|value| string(value, &["head", "ref"])),
            )
        }
        (_, "push") => (
            WebhookEventKind::Push,
            None,
            None,
            None,
            (!repository.html_url.is_empty()).then(|| repository.html_url.clone()),
            string(&payload, &["after"]),
            None,
            string(&payload, &["ref"]),
        ),
        _ => (
            WebhookEventKind::Unsupported,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ),
    };

    Ok(WebhookEvent {
        provider: forge,
        kind,
        delivery_id,
        event: event.to_string(),
        action,
        actor,
        repository,
        number,
        title,
        body: body_text,
        url,
        head_sha,
        base_ref,
        reference,
    })
}

fn repository(payload: &Value) -> Option<RepoRef> {
    let repository = payload.get("repository")?;
    let owner = string(repository, &["owner", "login"])
        .or_else(|| string(repository, &["owner", "username"]))?;
    let name = string(repository, &["name"])?;
    let full_name = string(repository, &["full_name"]).unwrap_or_else(|| format!("{owner}/{name}"));
    let html_url = string(repository, &["html_url"]).unwrap_or_default();
    Some(RepoRef {
        owner,
        name,
        full_name,
        html_url,
    })
}

fn value_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(value, |current, key| current.get(*key))
}

fn string(value: &Value, path: &[&str]) -> Option<String> {
    value_at(value, path)
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn number(value: &Value, path: &[&str]) -> Option<u64> {
    value_at(value, path).and_then(|value| {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use workbench_core::webhook::{hmac_sha256_hex, DeliveryStatus};

    fn forgejo() -> ForgejoWebhook {
        ForgejoWebhook::new(&ForgejoWebhookConfig::new("acme", "forgejo-secret"))
    }

    fn github() -> GithubWebhook {
        GithubWebhook::new(&GithubConfig::new(
            "acme",
            "gh-token",
            "github-secret",
            "https://api.github.com",
            "https://github.com",
        ))
    }

    fn forgejo_request(event: &str, delivery: &str, payload: &Value) -> WebhookRequest {
        let body = payload.to_string();
        let signature = hmac_sha256_hex("forgejo-secret", body.as_bytes());
        WebhookRequest::new(
            [
                ("X-Forgejo-Event".to_string(), event.to_string()),
                ("X-Forgejo-Delivery".to_string(), delivery.to_string()),
                ("X-Forgejo-Signature".to_string(), signature),
                ("Content-Type".to_string(), "application/json".to_string()),
            ],
            body,
        )
    }

    fn github_request(event: &str, delivery: &str, payload: &Value) -> WebhookRequest {
        let body = payload.to_string();
        let signature = format!(
            "sha256={}",
            hmac_sha256_hex("github-secret", body.as_bytes())
        );
        WebhookRequest::new(
            [
                ("X-GitHub-Event".to_string(), event.to_string()),
                ("X-GitHub-Delivery".to_string(), delivery.to_string()),
                ("X-Hub-Signature-256".to_string(), signature),
            ],
            body,
        )
    }

    fn pull_request_payload() -> Value {
        json!({
            "action": "opened",
            "number": 7,
            "pull_request": {
                "number": 7,
                "title": "Add search",
                "body": "Adds a search box.",
                "html_url": "https://code.example.test/acme/widgets/pulls/7",
                "head": { "sha": "abc123", "ref": "feature/search" },
                "base": { "ref": "main" }
            },
            "repository": {
                "name": "widgets",
                "full_name": "acme/widgets",
                "html_url": "https://code.example.test/acme/widgets",
                "owner": { "login": "acme" }
            },
            "sender": { "login": "alice" }
        })
    }

    #[test]
    fn forgejo_pull_request_is_normalized() {
        let request = forgejo_request("pull_request", "delivery-1", &pull_request_payload());
        forgejo().verify(&request).unwrap();
        let event = forgejo().normalize(&request).unwrap();
        assert_eq!(event.provider, Forge::Forgejo);
        assert_eq!(event.kind, WebhookEventKind::PullRequest);
        assert_eq!(event.event, "pull_request");
        assert_eq!(event.action, "opened");
        assert_eq!(event.delivery_id, "delivery-1");
        assert_eq!(event.actor, "alice");
        assert_eq!(event.repository.owner, "acme");
        assert_eq!(event.repository.full_name, "acme/widgets");
        assert_eq!(event.number, Some(7));
        assert_eq!(event.title.as_deref(), Some("Add search"));
        assert_eq!(event.head_sha.as_deref(), Some("abc123"));
        assert_eq!(event.base_ref.as_deref(), Some("main"));
    }

    #[test]
    fn gitea_header_aliases_are_accepted() {
        let payload = pull_request_payload();
        let body = payload.to_string();
        let signature = hmac_sha256_hex("forgejo-secret", body.as_bytes());
        let request = WebhookRequest::new(
            [
                ("X-Gitea-Event".to_string(), "pull_request".to_string()),
                ("X-Gitea-Signature".to_string(), signature),
            ],
            body,
        );
        forgejo().verify(&request).unwrap();
        let event = forgejo().normalize(&request).unwrap();
        assert_eq!(event.kind, WebhookEventKind::PullRequest);
        assert!(event.delivery_id.starts_with("sha256:"));
    }

    #[test]
    fn tampered_or_wrongly_signed_bodies_are_rejected() {
        let mut request = forgejo_request("pull_request", "delivery-1", &pull_request_payload());
        request.body.extend_from_slice(b" ");
        assert!(forgejo().verify(&request).is_err());

        let other = GithubWebhook::new(&GithubConfig::new(
            "acme",
            "gh-token",
            "other-secret",
            "https://api.github.com",
            "https://github.com",
        ));
        let request = github_request("pull_request", "delivery-2", &pull_request_payload());
        assert!(other.verify(&request).is_err());
    }

    #[test]
    fn duplicate_signature_headers_are_rejected() {
        let payload = pull_request_payload();
        let body = payload.to_string();
        let signature = hmac_sha256_hex("forgejo-secret", body.as_bytes());
        let request = WebhookRequest::new(
            [
                ("X-Forgejo-Signature".to_string(), signature.clone()),
                ("X-Gitea-Signature".to_string(), signature),
                ("X-Forgejo-Event".to_string(), "pull_request".to_string()),
            ],
            body,
        );
        assert!(forgejo().verify(&request).is_err());
    }

    #[test]
    fn github_requires_the_sha256_prefix_and_normalizes() {
        let request = github_request("pull_request", "delivery-2", &pull_request_payload());
        github().verify(&request).unwrap();
        let event = github().normalize(&request).unwrap();
        assert_eq!(event.provider, Forge::Github);
        assert_eq!(event.kind, WebhookEventKind::PullRequest);
        assert_eq!(event.number, Some(7));

        let body = pull_request_payload().to_string();
        let raw = hmac_sha256_hex("github-secret", body.as_bytes());
        let request = WebhookRequest::new(
            [
                ("X-GitHub-Event".to_string(), "pull_request".to_string()),
                ("X-Hub-Signature-256".to_string(), raw),
            ],
            body,
        );
        assert!(github().verify(&request).is_err());
    }

    #[test]
    fn review_comments_normalize_to_the_pull_request_comment_kind() {
        let payload = json!({
            "action": "created",
            "comment": {
                "body": "This branch is stale.",
                "html_url": "https://github.com/acme/widgets/pull/7#discussion_r1",
                "pull_request_url": "https://api.github.com/repos/acme/widgets/pulls/7"
            },
            "pull_request": {
                "number": 7,
                "title": "Add search",
                "head": { "sha": "abc123", "ref": "feature/search" },
                "base": { "ref": "main" }
            },
            "repository": {
                "name": "widgets",
                "full_name": "acme/widgets",
                "html_url": "https://github.com/acme/widgets",
                "owner": { "login": "acme" }
            },
            "sender": { "login": "bob" }
        });
        let request = github_request("pull_request_review_comment", "delivery-3", &payload);
        let event = github().normalize(&request).unwrap();
        assert_eq!(event.kind, WebhookEventKind::PullRequestComment);
        assert_eq!(event.number, Some(7));
        assert_eq!(event.body.as_deref(), Some("This branch is stale."));
    }

    #[test]
    fn push_is_normalized_without_an_issue_number() {
        let payload = json!({
            "ref": "refs/heads/main",
            "after": "def456",
            "repository": {
                "name": "widgets",
                "full_name": "acme/widgets",
                "html_url": "https://code.example.test/acme/widgets",
                "owner": { "login": "acme" }
            },
            "sender": { "login": "alice" }
        });
        let request = forgejo_request("push", "delivery-4", &payload);
        let event = forgejo().normalize(&request).unwrap();
        assert_eq!(event.kind, WebhookEventKind::Push);
        assert_eq!(event.number, None);
        assert_eq!(event.head_sha.as_deref(), Some("def456"));
        assert_eq!(event.reference.as_deref(), Some("refs/heads/main"));
    }

    #[test]
    fn unsupported_events_normalize_to_unsupported() {
        let payload = json!({
            "repository": {
                "name": "widgets",
                "full_name": "acme/widgets",
                "owner": { "login": "acme" }
            }
        });
        let request = forgejo_request("wiki", "delivery-5", &payload);
        let event = forgejo().normalize(&request).unwrap();
        assert_eq!(event.kind, WebhookEventKind::Unsupported);
    }

    #[test]
    fn malformed_json_is_a_parse_error() {
        let body = "{not json";
        let signature = hmac_sha256_hex("forgejo-secret", body.as_bytes());
        let request = WebhookRequest::new(
            [
                ("X-Forgejo-Event".to_string(), "pull_request".to_string()),
                ("X-Forgejo-Signature".to_string(), signature),
            ],
            body,
        );
        assert!(forgejo().normalize(&request).is_err());
    }

    #[test]
    fn delivery_status_serializes_for_the_receipt() {
        assert_eq!(
            serde_json::to_value(DeliveryStatus::Ignored).unwrap(),
            json!("ignored")
        );
    }
}
