use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::mpsc;
use workbench_core::{
    ChatDelta, ChatMessage, ChatModel, DiscoveryRevision, Error, GenerationRequest, Result,
    SpecWriter,
};

const SPEC_WRITER_PROMPT: &str = "You write the requirements section of SPEC.md for a software project. Return Markdown only. The deterministic Product intent section is already written and must not be repeated or contradicted. Translate the user's request into clear, testable functional requirements and constraints. Preserve the request's scope; do not invent features.";

/// Writes the model-authored requirements section using the configured chat model.
pub struct ModelSpecWriter {
    model: Arc<dyn ChatModel>,
}

impl ModelSpecWriter {
    /// Builds a writer over the server's configured chat model.
    pub fn new(model: Arc<dyn ChatModel>) -> Self {
        Self { model }
    }
}

#[async_trait]
impl SpecWriter for ModelSpecWriter {
    fn name(&self) -> &'static str {
        "model"
    }

    async fn write_spec(
        &self,
        revision: &DiscoveryRevision,
        request: &GenerationRequest,
    ) -> Result<String> {
        let intent = workbench_core::domain::render_product_intent(revision);
        let user = format!(
            "Project: {}\nRequest:\n{}\n\nPinned revision: {}\nProduct intent already in SPEC.md:\n{}",
            request.name.as_deref().unwrap_or("unnamed project"),
            request.prompt,
            revision.counter,
            intent
        );
        let (deltas, mut updates) = mpsc::channel::<ChatDelta>(1);
        let (turn, ()) = tokio::join!(
            self.model.chat(
                vec![
                    ChatMessage::system(SPEC_WRITER_PROMPT),
                    ChatMessage::user(user),
                ],
                Vec::new(),
                deltas,
            ),
            async { while updates.recv().await.is_some() {} }
        );
        let turn = turn?;
        let content = turn.text.trim();
        if content.is_empty() {
            return Err(Error::Agent(
                "model returned an empty requirements section".into(),
            ));
        }
        Ok(content.to_string())
    }
}

/// Keeps local installations without model credentials runnable.
pub struct TemplateSpecWriter;

#[async_trait]
impl SpecWriter for TemplateSpecWriter {
    fn name(&self) -> &'static str {
        "template"
    }

    async fn write_spec(
        &self,
        _revision: &DiscoveryRevision,
        request: &GenerationRequest,
    ) -> Result<String> {
        Ok(format!("## Request\n\n{}\n", request.prompt.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use chrono::Utc;
    use std::sync::Mutex;
    use workbench_core::{ChatMessage, ChatRole, ChatToolCall, ChatTurn, DiscoveryWorkingSet};

    #[derive(Default)]
    struct RecordingModel {
        messages: Mutex<Vec<ChatMessage>>,
        failure: bool,
    }

    #[async_trait]
    impl ChatModel for RecordingModel {
        fn name(&self) -> &'static str {
            "recording"
        }

        async fn chat(
            &self,
            messages: Vec<ChatMessage>,
            _tools: Vec<workbench_core::ToolDefinition>,
            deltas: mpsc::Sender<ChatDelta>,
        ) -> Result<ChatTurn> {
            *self.messages.lock().unwrap() = messages;
            if self.failure {
                return Err(Error::Chat("model unavailable".into()));
            }
            deltas
                .send(ChatDelta::Text("streamed".into()))
                .await
                .unwrap();
            deltas
                .send(ChatDelta::Text("more streamed content".into()))
                .await
                .unwrap();
            Ok(ChatTurn {
                text: "## Requirements\n\nThe page supports search.\n".into(),
                reasoning: String::new(),
                tool_calls: Vec::<ChatToolCall>::new(),
            })
        }
    }

    fn revision() -> DiscoveryRevision {
        DiscoveryRevision {
            id: uuid::Uuid::nil(),
            project_id: uuid::Uuid::nil(),
            counter: 4,
            snapshot: DiscoveryWorkingSet::default(),
            digest: "sha256:test".into(),
            persona_versions: Vec::new(),
            created_by: "owner".into(),
            created_at: Utc::now(),
            approved_by: None,
            approved_at: None,
        }
    }

    #[tokio::test]
    async fn uses_its_own_prompt_and_returns_model_markdown() {
        let model = Arc::new(RecordingModel::default());
        let writer = ModelSpecWriter::new(model.clone());
        let result = writer
            .write_spec(
                &revision(),
                &GenerationRequest {
                    prompt: "Add search".into(),
                    name: Some("Catalog".into()),
                },
            )
            .await
            .unwrap();

        assert_eq!(result, "## Requirements\n\nThe page supports search.");
        let messages = model.messages.lock().unwrap();
        assert_eq!(messages[0].role, ChatRole::System);
        assert!(messages[0].text.contains("Product intent section"));
        assert!(messages[1].text.contains("Add search"));
        assert!(messages[1].text.contains("Pinned revision: 4"));
    }

    #[tokio::test]
    async fn returns_model_failures() {
        let model = Arc::new(RecordingModel {
            failure: true,
            ..RecordingModel::default()
        });
        let error = ModelSpecWriter::new(model)
            .write_spec(
                &revision(),
                &GenerationRequest {
                    prompt: "Add search".into(),
                    name: None,
                },
            )
            .await
            .unwrap_err();

        assert!(error.to_string().contains("model unavailable"));
    }
}
