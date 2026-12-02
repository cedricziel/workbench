use serde_json::{json, Map, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use uuid::Uuid;
use workbench_core::Factory;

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
            "instructions": "Create a project, submit attempts to it, and poll the attempts until they deploy."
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
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match name {
        "create_project" => {
            let Ok(object) = arguments(&args) else {
                return Ok(tool_error("arguments must be a JSON object"));
            };
            if let Err(err) = only_keys(object, &["name"]) {
                return Ok(err);
            }
            let name = match object.get("name") {
                None => None,
                Some(Value::String(name)) => Some(name.clone()),
                Some(_) => return Ok(tool_error("`name` must be a string")),
            };
            match factory.create_project(name.as_deref()).await {
                Ok(project) => Ok(tool_result(json!(project), false)),
                Err(err) => Ok(tool_error(err.to_string())),
            }
        }
        "list_projects" => {
            let Ok(object) = arguments(&args) else {
                return Ok(tool_error("arguments must be a JSON object"));
            };
            if let Err(err) = only_keys(object, &[]) {
                return Ok(err);
            }
            match factory.list_projects().await {
                Ok(projects) => Ok(tool_result(json!(projects), false)),
                Err(err) => Ok(tool_error(err.to_string())),
            }
        }
        "get_project" => {
            let Ok(object) = arguments(&args) else {
                return Ok(tool_error("arguments must be a JSON object"));
            };
            if let Err(err) = only_keys(object, &["id"]) {
                return Ok(err);
            }
            let id = match uuid_arg(object, "id") {
                Ok(id) => id,
                Err(err) => return Ok(err),
            };
            match factory.get_project(id).await {
                Ok(project) => Ok(tool_result(json!(project), false)),
                Err(err) => Ok(tool_error(err.to_string())),
            }
        }
        "submit_attempt" => {
            let Ok(object) = arguments(&args) else {
                return Ok(tool_error("arguments must be a JSON object"));
            };
            if let Err(err) = only_keys(object, &["project_id", "prompt"]) {
                return Ok(err);
            }
            let project_id = match uuid_arg(object, "project_id") {
                Ok(id) => id,
                Err(err) => return Ok(err),
            };
            let Some(prompt) = object
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|prompt| !prompt.is_empty())
            else {
                return Ok(tool_error("`prompt` must be a non-empty string"));
            };
            match factory.submit_attempt(project_id, prompt).await {
                Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                Err(err) => Ok(tool_error(err.to_string())),
            }
        }
        "list_attempts" => {
            let Ok(object) = arguments(&args) else {
                return Ok(tool_error("arguments must be a JSON object"));
            };
            if let Err(err) = only_keys(object, &["id"]) {
                return Ok(err);
            }
            let id = match uuid_arg(object, "id") {
                Ok(id) => id,
                Err(err) => return Ok(err),
            };
            match factory.list_attempts(id).await {
                Ok(attempts) => Ok(tool_result(json!(attempts), false)),
                Err(err) => Ok(tool_error(err.to_string())),
            }
        }
        "get_attempt" => {
            let Ok(object) = arguments(&args) else {
                return Ok(tool_error("arguments must be a JSON object"));
            };
            if let Err(err) = only_keys(object, &["id"]) {
                return Ok(err);
            }
            let id = match uuid_arg(object, "id") {
                Ok(id) => id,
                Err(err) => return Ok(err),
            };
            match factory.get_attempt(id).await {
                Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                Err(err) => Ok(tool_error(err.to_string())),
            }
        }
        other => Err((-32602, format!("unknown tool: {other}"))),
    }
}

fn arguments(args: &Value) -> std::result::Result<&Map<String, Value>, ()> {
    args.as_object().ok_or(())
}

/// Rejects properties outside the tool's declared schema.
fn only_keys(object: &Map<String, Value>, allowed: &[&str]) -> std::result::Result<(), Value> {
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(unknown) => Err(tool_error(format!("unexpected argument `{unknown}`"))),
        None => Ok(()),
    }
}

fn uuid_arg(object: &Map<String, Value>, key: &str) -> std::result::Result<Uuid, Value> {
    let Some(raw) = object.get(key).and_then(Value::as_str) else {
        return Err(tool_error(format!("`{key}` must be a UUID string")));
    };
    Uuid::parse_str(raw).map_err(|_| tool_error(format!("`{key}` must be a UUID")))
}

fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    })
}

fn tool_error(message: impl Into<String>) -> Value {
    tool_result(json!({ "error": message.into() }), true)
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
                "name": "create_project",
                "description": "Create a project with a git repository and a stable app URL. Returns the project JSON.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Optional display name; the slug is derived from it." }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "list_projects",
                "description": "List all projects, newest first.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
            },
            {
                "name": "get_project",
                "description": "Fetch one project by UUID.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Project UUID." }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "submit_attempt",
                "description": "Start a build attempt on a project. Returns the queued attempt; poll it with get_attempt.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project_id": { "type": "string", "description": "Project UUID to build." },
                        "prompt": { "type": "string", "description": "What to build." }
                    },
                    "required": ["project_id", "prompt"],
                    "additionalProperties": false
                }
            },
            {
                "name": "list_attempts",
                "description": "List a project's attempts, newest first.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Project UUID." }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "get_attempt",
                "description": "Fetch one attempt, including stage, logs, error, and deployment.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Attempt UUID returned by submit_attempt." }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            }
        ]
    })
}
