use crate::domain::{Attempt, AttemptId, Project, ProjectId};
use serde_json::{json, Value};

/// A domain change published by [`crate::Factory`] after it has been persisted.
///
/// The set is additive: new variants keep their own dot-separated name and are
/// forwarded by the event stream without transport changes.
#[derive(Debug, Clone)]
pub enum Event {
    ProjectCreated(Project),
    ProjectUpdated(Project),
    ProjectDeleted(Project),
    AttemptQueued(Attempt),
    AttemptUpdated(Attempt),
    /// A structural board change. The payload names the project to refetch.
    BoardUpdated {
        project_id: ProjectId,
    },
    DeploymentActivated {
        project_id: ProjectId,
        attempt_id: AttemptId,
        url: String,
    },
}

impl Event {
    /// SSE `event:` name. Dot-separated and versionless.
    pub fn name(&self) -> &'static str {
        match self {
            Event::ProjectCreated(_) => "project.created",
            Event::ProjectUpdated(_) => "project.updated",
            Event::ProjectDeleted(_) => "project.deleted",
            Event::AttemptQueued(_) => "attempt.queued",
            Event::AttemptUpdated(_) => "attempt.updated",
            Event::BoardUpdated { .. } => "board.updated",
            Event::DeploymentActivated { .. } => "deployment.activated",
        }
    }

    /// SSE `data:` payload. Entity events reuse the HTTP API JSON unchanged.
    pub fn payload(&self) -> Value {
        match self {
            Event::ProjectCreated(project)
            | Event::ProjectUpdated(project)
            | Event::ProjectDeleted(project) => {
                serde_json::to_value(project).expect("project serializes to JSON")
            }
            Event::AttemptQueued(attempt) | Event::AttemptUpdated(attempt) => {
                serde_json::to_value(attempt).expect("attempt serializes to JSON")
            }
            Event::BoardUpdated { project_id } => json!({ "project_id": project_id }),
            Event::DeploymentActivated {
                project_id,
                attempt_id,
                url,
            } => json!({
                "project_id": project_id,
                "attempt_id": attempt_id,
                "url": url,
            }),
        }
    }
}

/// An event plus the process-local sequence assigned when it was published.
#[derive(Debug, Clone)]
pub struct PublishedEvent {
    pub seq: u64,
    pub event: Event,
}

impl PublishedEvent {
    pub fn name(&self) -> &'static str {
        self.event.name()
    }

    pub fn payload(&self) -> Value {
        self.event.payload()
    }
}
