//! What a client may see of the forge.
//!
//! The stored clone URL of a Forgejo repository is built from
//! `WORKBENCH_FORGEJO_HOST`, which is the address the workbench container can
//! reach, often an RFC1918 address and an internal port. That address must
//! never reach a client. [`PublicView`] is the one place that knows how to
//! turn the internal form into something presentable, and it works on values
//! on their way out, so the stored URL (which cloning needs) is never rewritten.
//!
//! The internal host can never appear in the output because every method
//! either rebuilds the reference from the repository path (`owner/repo`) plus
//! the optional public host, or removes the internal base URL, authority, and
//! host from text before returning it.

use crate::config::ForgejoConfig;
use crate::domain::Project;
use crate::event::Event;
use serde_json::Value;

/// Placeholder for an internal address that appears outside a URL.
const REDACTED_FORGE: &str = "[forge]";

#[derive(Debug, Clone)]
struct InternalForge {
    /// `http://192.168.178.6:30142`, no trailing slash.
    base: String,
    /// `192.168.178.6:30142`.
    authority: String,
    host: String,
    port: Option<String>,
}

impl InternalForge {
    fn parse(base: &str) -> Option<Self> {
        let base = base.trim_end_matches('/');
        let authority = base.split_once("://")?.1.split('/').next()?;
        if authority.is_empty() {
            return None;
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
                (host, Some(port.to_string()))
            }
            _ => (authority, None),
        };
        Some(Self {
            base: base.to_string(),
            authority: authority.to_string(),
            host: host.to_string(),
            port,
        })
    }
}

/// Derives the repository references and redacts the internal forge address
/// in everything that is serialized toward a client.
///
/// The default view has no forge, so it passes every value through unchanged:
/// local mode keeps its `file://` repository URLs.
#[derive(Debug, Clone, Default)]
pub struct PublicView {
    internal: Option<InternalForge>,
    public_host: Option<String>,
}

impl PublicView {
    /// Builds the view from the Forgejo configuration, if there is one.
    pub fn new(forgejo: Option<&ForgejoConfig>) -> Self {
        match forgejo {
            Some(forgejo) => Self::forgejo(forgejo.host(), forgejo.public_host()),
            None => Self::default(),
        }
    }

    /// A view for a forge reached at `internal_host`, shown to clients at
    /// `public_host` when one is configured.
    pub fn forgejo(internal_host: &str, public_host: Option<&str>) -> Self {
        Self {
            internal: InternalForge::parse(internal_host),
            public_host: public_host.map(|host| host.trim_end_matches('/').to_string()),
        }
    }

    /// Whether there is an internal forge address to hide. Local mode has none.
    pub fn hides_forge(&self) -> bool {
        self.internal.is_some()
    }

    /// The path (`owner/repo.git`) of a repository on the internal forge.
    fn internal_path<'a>(&self, repository_url: &'a str) -> Option<&'a str> {
        let internal = self.internal.as_ref()?;
        let path = repository_url
            .strip_prefix(internal.base.as_str())?
            .strip_prefix('/')?
            .trim_matches('/');
        (!path.is_empty()).then_some(path)
    }

    /// The repository reference a client may see, in the same slot as the
    /// stored `repository_url`: `{public_host}/{owner}/{repo}.git` when a public
    /// host is configured, otherwise the host-free `owner/repo`. URLs that are
    /// not on the internal forge, such as `file://` paths, are returned as is.
    pub fn repository_reference(&self, repository_url: &str) -> String {
        match (self.internal_path(repository_url), &self.public_host) {
            (Some(path), Some(public)) => format!("{public}/{path}"),
            (Some(path), None) => strip_git_suffix(path).to_string(),
            (None, _) => self.scrub(repository_url),
        }
    }

    /// The host-free `owner/repo` name of a repository, for human sentences
    /// such as attempt log lines. Non-forge URLs are returned as is.
    pub fn repository_name(&self, repository_url: &str) -> String {
        match self.internal_path(repository_url) {
            Some(path) => strip_git_suffix(path).to_string(),
            None => self.scrub(repository_url),
        }
    }

    /// A copy of `project` that is safe to serialize toward a client. The
    /// domain value is untouched, so the stored clone URL stays as it is.
    pub fn project(&self, project: &Project) -> Project {
        let mut visible = project.clone();
        visible.repository_url = self.repository_reference(&project.repository_url);
        visible
    }

    pub fn projects(&self, projects: &[Project]) -> Vec<Project> {
        projects
            .iter()
            .map(|project| self.project(project))
            .collect()
    }

    /// Replaces the internal forge address in free text, such as attempt log
    /// lines and error messages, including ones stored before this view
    /// existed. The internal base URL becomes the public host or disappears
    /// so that `http://host:port/owner/repo.git` reads `owner/repo.git`.
    pub fn scrub(&self, text: &str) -> String {
        let Some(internal) = &self.internal else {
            return text.to_string();
        };
        if !text.contains(&internal.host) {
            return text.to_string();
        }
        let (prefix, bare) = match self.public_host.as_deref() {
            Some(public) => (format!("{public}/"), public),
            None => (String::new(), REDACTED_FORGE),
        };
        let mut out = text.replace(&format!("{}/", internal.base), &prefix);
        out = out.replace(&internal.base, bare);
        out = out.replace(&internal.authority, REDACTED_FORGE);
        if let Some(port) = &internal.port {
            out = out.replace(&format!("{} port {port}", internal.host), REDACTED_FORGE);
        }
        // A single-label host such as `forgejo` is an ordinary word, so only
        // dotted names and addresses are redacted when they stand alone.
        let distinctive = internal.host.contains('.') || internal.host.contains(':');
        let inside_public = self
            .public_host
            .as_deref()
            .is_some_and(|public| public.contains(&internal.host));
        if distinctive && !inside_public {
            out = out.replace(&internal.host, REDACTED_FORGE);
        }
        out
    }

    /// [`PublicView::scrub`] over every string in a JSON value.
    pub fn scrub_value(&self, value: &mut Value) {
        if self.internal.is_none() {
            return;
        }
        match value {
            Value::String(text) => *text = self.scrub(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.scrub_value(item)),
            Value::Object(fields) => fields.values_mut().for_each(|item| self.scrub_value(item)),
            _ => {}
        }
    }

    /// The SSE `data:` payload of `event`, safe to send to a client.
    pub fn event_payload(&self, event: &Event) -> Value {
        let mut payload = match event {
            Event::ProjectCreated(project) => Event::ProjectCreated(self.project(project)),
            Event::ProjectUpdated(project) => Event::ProjectUpdated(self.project(project)),
            Event::ProjectDeleted(project) => Event::ProjectDeleted(self.project(project)),
            other => other.clone(),
        }
        .payload();
        self.scrub_value(&mut payload);
        payload
    }
}

fn strip_git_suffix(path: &str) -> &str {
    path.strip_suffix(".git").unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Attempt;

    const INTERNAL: &str = "http://192.168.178.6:30142";
    const PUBLIC: &str = "https://code.example.test";
    const CLONE: &str = "http://192.168.178.6:30142/workbench/workbench-demo.git";

    fn assert_no_internal(text: &str) {
        for needle in ["192.168.178.6", "30142"] {
            assert!(!text.contains(needle), "{needle} leaked: {text}");
        }
    }

    #[test]
    fn reference_uses_the_public_host_when_set() {
        let view = PublicView::forgejo(INTERNAL, Some(PUBLIC));
        assert_eq!(
            view.repository_reference(CLONE),
            "https://code.example.test/workbench/workbench-demo.git"
        );
    }

    #[test]
    fn reference_is_host_free_without_a_public_host() {
        let view = PublicView::forgejo(INTERNAL, None);
        assert_eq!(view.repository_reference(CLONE), "workbench/workbench-demo");
        assert_eq!(view.repository_name(CLONE), "workbench/workbench-demo");
    }

    #[test]
    fn name_never_carries_a_host_even_with_a_public_host() {
        let view = PublicView::forgejo(INTERNAL, Some(PUBLIC));
        assert_eq!(view.repository_name(CLONE), "workbench/workbench-demo");
    }

    #[test]
    fn file_urls_and_local_mode_are_untouched() {
        let forge = PublicView::forgejo(INTERNAL, Some(PUBLIC));
        let local = PublicView::default();
        for view in [&forge, &local] {
            assert_eq!(
                view.repository_reference("file:///data/repos/demo.git"),
                "file:///data/repos/demo.git"
            );
            assert_eq!(
                view.repository_name("file:///data/repos/demo.git"),
                "file:///data/repos/demo.git"
            );
        }
        assert_eq!(local.scrub(CLONE), CLONE);
    }

    #[test]
    fn project_copy_hides_the_host_and_leaves_the_original_alone() {
        let project = Project::new("demo", "Demo", CLONE);
        for public in [Some(PUBLIC), None] {
            let view = PublicView::forgejo(INTERNAL, public);
            let visible = serde_json::to_string(&view.project(&project)).unwrap();
            assert_no_internal(&visible);
        }
        assert_eq!(project.repository_url, CLONE);
    }

    #[test]
    fn scrub_removes_the_address_from_free_text() {
        let view = PublicView::forgejo(INTERNAL, Some(PUBLIC));
        let scrubbed = view.scrub(&format!(
            "committed and pushed to {CLONE}; fatal: unable to access \
             'http://192.168.178.6:30142/x.git/': Failed to connect to 192.168.178.6 port 30142"
        ));
        assert_no_internal(&scrubbed);
        assert!(scrubbed.contains("https://code.example.test/workbench/workbench-demo.git"));

        let host_free = PublicView::forgejo(INTERNAL, None).scrub(CLONE);
        assert_eq!(host_free, "workbench/workbench-demo.git");
    }

    #[test]
    fn scrub_leaves_unrelated_text_and_single_label_hosts_alone() {
        let view = PublicView::forgejo("http://forgejo:3000", None);
        let text = "the forgejo docs describe it";
        assert_eq!(view.scrub(text), text);
        assert_eq!(view.scrub("http://forgejo:3000/a/b.git"), "a/b.git");
    }

    #[test]
    fn events_are_rewritten_for_projects_and_scrubbed_for_attempts() {
        let view = PublicView::forgejo(INTERNAL, Some(PUBLIC));
        let project = Project::new("demo", "Demo", CLONE);
        let payload = view.event_payload(&Event::ProjectCreated(project.clone()));
        assert_eq!(
            payload["repository_url"],
            "https://code.example.test/workbench/workbench-demo.git"
        );

        let mut attempt = Attempt::new(&project, "build it");
        attempt.log(format!("committed and pushed to {CLONE}"));
        attempt.error = Some(format!("clone failed at {INTERNAL}"));
        let payload = view.event_payload(&Event::AttemptUpdated(attempt));
        assert_no_internal(&payload.to_string());
    }
}
