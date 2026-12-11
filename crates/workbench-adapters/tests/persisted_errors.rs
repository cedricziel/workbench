//! The real repository adapter wired into the factory: what a failed attempt
//! persists must be self-authored, never git's stderr.

use async_trait::async_trait;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use workbench_adapters::{ForgejoClient, LocalRepository, OpenAiChatModel};
use workbench_core::testing::{
    FakeAgent, FakeBuilder, FakeCheckRunner, FakeDeployer, FakeRepository,
};
use workbench_core::{
    test_support::TestDatabase, AgentDefinition, AgentRunner, Attempt, BoardStore, ChatDelta,
    ChatMessage, ChatModel, ChatRole, ChatToolCall, ChatTurn, Checkout, CheckoutRequest,
    DeliveryStatus, EventStore, Factory, Forge, ForgeClient, ForgejoConfig, ModelConfig, Paths,
    PostgresStore, Project, RepoRef, Result, RunInput, RunStatus, Skill, Stage, Store,
    ToolDefinition, Trigger, WebhookEvent, WebhookEventKind, Workspace,
};

async fn wait_terminal(store: &dyn Store, id: uuid::Uuid) -> Attempt {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let attempt = store.get_attempt(id).await.unwrap().unwrap();
            if attempt.stage.is_terminal() {
                return attempt;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("attempt did not reach a terminal stage")
}

#[tokio::test]
async fn a_failed_clone_persists_a_self_authored_error_and_log() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().join("data"));
    paths.create_all().unwrap();
    let db = TestDatabase::start().await;
    let store = Arc::new(PostgresStore::connect(db.url()).await.unwrap());
    let board: Arc<dyn BoardStore> = store.clone();
    let factory = Arc::new(Factory::new(
        store.clone(),
        board,
        Arc::new(LocalRepository::new(dir.path().join("repos"))),
        FakeAgent::new(),
        Arc::new(workbench_adapters::TemplateSpecWriter),
        FakeBuilder::new(),
        FakeDeployer::new(),
        store.clone(),
        Arc::new(FakeCheckRunner),
        None,
        paths,
        Arc::new(workbench_adapters::PassthroughCustomerTranslator),
    ));

    let org = store
        .create_org(Some("Test"), "test", "test")
        .await
        .unwrap();
    let project = Project::with_org(
        org.id,
        &org.slug,
        "notes",
        "notes",
        "https://127.0.0.1:1/sk-ant-api03-XXXXXXXX.git",
        workbench_core::RepositoryOrigin::Managed,
    );
    store.insert_project(project.clone()).await.unwrap();
    let submitted = factory
        .submit_attempt(project.id, "add a page")
        .await
        .unwrap();
    let attempt = wait_terminal(store.as_ref(), submitted.id).await;

    assert_eq!(attempt.stage, Stage::Failed);
    let error = attempt.error.expect("a failed attempt records its error");
    let last_log = attempt
        .logs
        .last()
        .expect("a failed attempt logs")
        .message
        .clone();
    let sentence = "the project repository could not be cloned (git exited ";
    for persisted in [&error, &last_log] {
        assert!(persisted.contains(sentence), "{persisted}");
        for forbidden in ["127.0.0.1", "sk-ant", "http", "git clone failed"] {
            assert!(!persisted.contains(forbidden), "{forbidden}: {persisted}");
        }
    }
}

/// A host and port that refuse connections: bound once, then released.
async fn refused_host() -> (String, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (format!("http://127.0.0.1:{port}"), port)
}

fn assert_no_address(text: &str, port: u16) {
    for forbidden in ["127.0.0.1", "http", "{", &port.to_string()] {
        assert!(!text.contains(forbidden), "{forbidden}: {text}");
    }
}

struct StubWorkspace;

#[async_trait]
impl Workspace for StubWorkspace {
    async fn prepare(&self, _request: &CheckoutRequest, dir: &Path) -> Result<Checkout> {
        tokio::fs::create_dir_all(dir).await?;
        Ok(Checkout {
            head_sha: "abc123".to_string(),
            diff: String::new(),
        })
    }
}

fn webhook_event() -> WebhookEvent {
    WebhookEvent {
        provider: Forge::Forgejo,
        kind: WebhookEventKind::PullRequest,
        delivery_id: "delivery-1".to_string(),
        event: "pull_request".to_string(),
        action: "opened".to_string(),
        actor: "alice".to_string(),
        repository: RepoRef {
            owner: "acme".to_string(),
            name: "app-web".to_string(),
            full_name: "acme/app-web".to_string(),
            html_url: String::new(),
        },
        number: Some(7),
        title: Some("Add search".to_string()),
        body: None,
        url: None,
        head_sha: Some("abc123".to_string()),
        base_ref: Some("main".to_string()),
        reference: None,
    }
}

/// Asks for one comment, then records everything the runner hands back.
#[derive(Default)]
struct CommentingModel {
    seen: Mutex<Vec<Vec<ChatMessage>>>,
}

#[async_trait]
impl ChatModel for CommentingModel {
    fn name(&self) -> &'static str {
        "commenting"
    }

    async fn chat(
        &self,
        messages: Vec<ChatMessage>,
        _tools: Vec<ToolDefinition>,
        _deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn> {
        let mut seen = self.seen.lock().unwrap();
        seen.push(messages);
        let tool_calls = if seen.len() == 1 {
            vec![ChatToolCall {
                id: "call-1".to_string(),
                name: "post_comment".to_string(),
                arguments: json!({ "body": "LGTM" }),
            }]
        } else {
            Vec::new()
        };
        Ok(ChatTurn {
            text: "done".to_string(),
            reasoning: String::new(),
            tool_calls,
        })
    }
}

#[tokio::test]
async fn a_comment_transport_failure_reaches_the_model_without_its_address() {
    let dir = tempfile::tempdir().unwrap();
    let (host, port) = refused_host().await;
    let model = Arc::new(CommentingModel::default());
    let mut forges: HashMap<Forge, Arc<dyn ForgeClient>> = HashMap::new();
    forges.insert(
        Forge::Forgejo,
        Arc::new(
            ForgejoClient::new(&ForgejoConfig::new(&host, "acme", "workbench-", "secret")).unwrap(),
        ),
    );
    let runner = AgentRunner::new(
        model.clone(),
        Arc::new(StubWorkspace),
        forges,
        dir.path().join("runs"),
        Duration::from_secs(10),
    );
    let input = RunInput {
        run_id: uuid::Uuid::new_v4(),
        agent: AgentDefinition::new(
            "commenter",
            "Comments",
            "Comment.",
            vec!["post_comment".to_string()],
            Vec::new(),
            None,
        ),
        skills: Vec::new(),
        event: webhook_event(),
        prompt: "Comment on #7".to_string(),
    };

    let mut logs = Vec::new();
    runner.execute(&input, &mut logs).await.unwrap();

    let seen = model.seen.lock().unwrap();
    let results: Vec<_> = seen
        .last()
        .expect("the model is asked again with the tool result")
        .iter()
        .filter(|message| message.role == ChatRole::Tool)
        .flat_map(|message| message.tool_results.iter())
        .collect();
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(results[0].is_error);
    assert_eq!(
        results[0].result,
        json!({ "error": "forge request failed: forgejo comment could not be reached" })
    );
    assert_no_address(results[0].result["error"].as_str().unwrap(), port);
}

#[tokio::test]
async fn a_model_transport_failure_persists_no_address_in_run_error_or_log() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().join("data"));
    paths.create_all().unwrap();
    let db = TestDatabase::start().await;
    let store = Arc::new(PostgresStore::connect(db.url()).await.unwrap());
    let board: Arc<dyn BoardStore> = store.clone();
    let event_store: Arc<dyn EventStore> = store.clone();
    let (host, port) = refused_host().await;
    let model = Arc::new(
        OpenAiChatModel::new(&ModelConfig::new(
            format!("{host}/v1"),
            "test-model",
            "secret",
            Duration::from_secs(5),
        ))
        .unwrap(),
    );
    let runner = Arc::new(AgentRunner::new(
        model,
        Arc::new(StubWorkspace),
        HashMap::new(),
        paths.runs_dir(),
        Duration::from_secs(10),
    ));
    let factory = Arc::new(
        Factory::new(
            store.clone(),
            board,
            FakeRepository::new(),
            FakeAgent::new(),
            Arc::new(workbench_adapters::TemplateSpecWriter),
            FakeBuilder::new(),
            FakeDeployer::new(),
            store.clone(),
            Arc::new(FakeCheckRunner),
            None,
            paths,
            Arc::new(workbench_adapters::PassthroughCustomerTranslator),
        )
        .with_events(event_store, Some(runner)),
    );
    factory
        .create_skill(Skill::new("rust", "Rust", "Prefer small functions."))
        .await
        .unwrap();
    factory
        .create_agent(AgentDefinition::new(
            "code-review",
            "Reviews",
            "Review the change.",
            vec!["read_file".to_string()],
            vec!["rust".to_string()],
            None,
        ))
        .await
        .unwrap();
    factory
        .create_trigger(Trigger::new(
            "review",
            "code-review",
            Forge::Forgejo,
            WebhookEventKind::PullRequest,
            vec!["opened".to_string()],
            Vec::new(),
            "Review {{full_name}} #{{number}}",
            true,
        ))
        .await
        .unwrap();

    let (receipt, _) = factory
        .receive_webhook(webhook_event(), "acme", "{}")
        .await
        .unwrap();
    assert_eq!(receipt.status, DeliveryStatus::Queued);
    let run_id = receipt.run_id.expect("run id");
    let run = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let run = factory.get_run(run_id).await.unwrap();
            if run.status.is_terminal() {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("run did not reach a terminal status");

    assert_eq!(run.status, RunStatus::Failed);
    let error = run.error.expect("a failed run records its error");
    let last_log = run.logs.last().expect("a failed run logs").message.clone();
    let sentence = "chat failed: model chat request could not be reached";
    assert_eq!(error, sentence);
    assert_eq!(last_log, format!("failed: {sentence}"));
    for persisted in [&error, &last_log] {
        assert_no_address(persisted, port);
    }
}
