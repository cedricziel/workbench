use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use uuid::Uuid;
use workbench_core::{BuildRequest, Factory};

/// MCP stdio transport: one JSON-RPC message per line, responses on stdout,
/// logs on stderr. Any MCP client can drive the factory through these tools.
pub async fn serve_stdio(factory: Arc<Factory>) -> anyhow::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = BufWriter::new(tokio::io::stdout());

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = handle_line(&factory, &line).await {
            let mut bytes = serde_json::to_vec(&response)?;
            bytes.push(b'\n');
            out.write_all(&bytes).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

pub async fn handle_line(factory: &Arc<Factory>, line: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(line) {
        Ok(message) => handle_message(factory, message).await,
        Err(_) => Some(error_response(
            Value::Null,
            -32700,
            "parse error: expected a JSON-RPC message",
        )),
    }
}

pub async fn handle_message(factory: &Arc<Factory>, message: Value) -> Option<Value> {
    // Notifications carry no id and must not be answered.
    let id = message.get("id").cloned()?;
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": {
                "name": "workbench",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": "Submit build requests to the software factory and poll them until deployed."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools()),
        "tools/call" => {
            call_tool(
                factory,
                message.get("params").cloned().unwrap_or(Value::Null),
            )
            .await
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    };

    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_response(id, code, &message),
    })
}

type ToolResult = std::result::Result<Value, (i64, String)>;

async fn call_tool(factory: &Arc<Factory>, params: Value) -> ToolResult {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "missing tool name".to_string()))?;
    let args = params.get("arguments").cloned().unwrap_or(Value::Null);

    match name {
        "submit_request" => {
            let Some(prompt) = args
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|prompt| !prompt.is_empty())
            else {
                return Ok(tool_result(
                    json!({ "error": "`prompt` must be a non-empty string" }),
                    true,
                ));
            };
            let app_name = args.get("name").and_then(Value::as_str).map(str::to_string);

            match factory
                .submit(BuildRequest {
                    prompt: prompt.to_string(),
                    name: app_name,
                })
                .await
            {
                Ok(job) => Ok(tool_result(json!(job), false)),
                Err(err) => Ok(tool_result(json!({ "error": err.to_string() }), true)),
            }
        }
        "get_request" => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or_default();
            let Ok(id) = Uuid::parse_str(id) else {
                return Ok(tool_result(json!({ "error": "`id` must be a UUID" }), true));
            };
            match factory.store().get(id).await {
                Ok(Some(job)) => Ok(tool_result(json!(job), false)),
                Ok(None) => Ok(tool_result(
                    json!({ "error": format!("job not found: {id}") }),
                    true,
                )),
                Err(err) => Ok(tool_result(json!({ "error": err.to_string() }), true)),
            }
        }
        "list_requests" => match factory.store().list().await {
            Ok(jobs) => Ok(tool_result(json!(jobs), false)),
            Err(err) => Ok(tool_result(json!({ "error": err.to_string() }), true)),
        },
        other => Err((-32602, format!("unknown tool: {other}"))),
    }
}

fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

fn tools() -> Value {
    json!({
        "tools": [
            {
                "name": "submit_request",
                "description": "Submit a build request to the factory. Returns the queued job; poll it with get_request.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "prompt": { "type": "string", "description": "What to build." },
                        "name": { "type": "string", "description": "Optional short app name/slug." }
                    },
                    "required": ["prompt"],
                    "additionalProperties": false
                }
            },
            {
                "name": "get_request",
                "description": "Fetch one build job, including stage, logs, and deployment URL.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Job UUID returned by submit_request." }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "list_requests",
                "description": "List build jobs, newest first.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
            }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    use workbench_core::Stage;

    /// Generous default because CI containers can be much slower than a dev
    /// machine; override with `WORKBENCH_TEST_TIMEOUT_SECS` when needed.
    const DEFAULT_TEST_TIMEOUT_SECS: u64 = 60;
    const TEST_POLL_INTERVAL: Duration = Duration::from_millis(50);

    fn test_timeout() -> Duration {
        let secs = std::env::var("WORKBENCH_TEST_TIMEOUT_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_TEST_TIMEOUT_SECS);
        Duration::from_secs(secs)
    }

    async fn wait_for_deployed<F, Fut>(job_id: &str, mut observe: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = (Stage, Option<String>)>,
    {
        let timeout = test_timeout();
        let started = Instant::now();
        loop {
            let (stage, error) = observe().await;
            match stage {
                Stage::Deployed => return,
                Stage::Failed => panic!(
                    "job {job_id} failed after {:?}: {}",
                    started.elapsed(),
                    error.unwrap_or_default()
                ),
                _ => {}
            }
            if started.elapsed() >= timeout {
                panic!(
                    "job {job_id} did not reach deployed within {timeout:?} \
                     (elapsed: {:?}, last observed stage: {stage:?})",
                    started.elapsed()
                );
            }
            tokio::time::sleep(TEST_POLL_INTERVAL).await;
        }
    }

    fn test_factory() -> (Arc<Factory>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let factory =
            crate::build_factory(&PathBuf::from(dir.path())).expect("factory should build");
        (factory, dir)
    }

    async fn tool_call(factory: &Arc<Factory>, name: &str, args: Value) -> Value {
        let response = handle_message(
            factory,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        )
        .await
        .unwrap();
        assert_eq!(response["jsonrpc"], "2.0");
        response["result"].clone()
    }

    #[tokio::test]
    async fn initialize_and_list_tools() {
        let (factory, _dir) = test_factory();

        let init = handle_message(
            &factory,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test" } }
            }),
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "workbench");

        let list = handle_message(
            &factory,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .await
        .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["submit_request", "get_request", "list_requests"]);
    }

    #[tokio::test]
    async fn notifications_are_not_answered() {
        let (factory, _dir) = test_factory();
        let response = handle_message(
            &factory,
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert!(response.is_none());
    }

    #[tokio::test]
    async fn submit_request_builds_and_deploys() {
        let (factory, _dir) = test_factory();
        let result = tool_call(
            &factory,
            "submit_request",
            json!({ "prompt": "a landing page for a coffee shop", "name": "coffee" }),
        )
        .await;
        assert_eq!(result["isError"], false);

        let job: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        let id = job["id"].as_str().unwrap().to_string();

        wait_for_deployed(&id, || {
            let (factory, id) = (factory.clone(), id.clone());
            async move {
                let current = tool_call(&factory, "get_request", json!({ "id": id })).await;
                let job: Value =
                    serde_json::from_str(current["content"][0]["text"].as_str().unwrap()).unwrap();
                let stage = serde_json::from_value(job["stage"].clone()).unwrap();
                let error = job["error"].as_str().map(str::to_owned);
                (stage, error)
            }
        })
        .await;

        let current = tool_call(&factory, "get_request", json!({ "id": id })).await;
        let job: Value =
            serde_json::from_str(current["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(job["deployment"]["url"].as_str().unwrap().contains(&id));
    }

    #[tokio::test]
    async fn invalid_prompt_is_a_tool_error() {
        let (factory, _dir) = test_factory();
        let result = tool_call(&factory, "submit_request", json!({ "prompt": "   " })).await;
        assert_eq!(result["isError"], true);
    }

    #[tokio::test]
    async fn unknown_tool_is_a_protocol_error() {
        let (factory, _dir) = test_factory();
        let response = handle_message(
            &factory,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "nope", "arguments": {} }
            }),
        )
        .await
        .unwrap();
        assert_eq!(response["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn pipeline_reaches_deployed() {
        let (factory, _dir) = test_factory();
        let job = factory
            .submit(BuildRequest {
                prompt: "hello".into(),
                name: Some("hello".into()),
            })
            .await
            .unwrap();
        wait_for_deployed(&job.id.to_string(), || {
            let factory = factory.clone();
            async move {
                let current = factory.store().get(job.id).await.unwrap().unwrap();
                (current.stage, current.error)
            }
        })
        .await;
    }
}
