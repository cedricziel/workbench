use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use uuid::Uuid;
use workbench_core::{Attempt, Factory, ToolDefinition};

/// One tool surface shared by the stdio transport, the HTTP transport, and the
/// conversational orchestrator. Framing lives in the transport, never here.
#[derive(Clone)]
pub struct Toolset {
    factory: Arc<Factory>,
}

pub type ToolResult = std::result::Result<Value, (i64, String)>;

impl Toolset {
    pub fn new(factory: Arc<Factory>) -> Self {
        Self { factory }
    }

    pub fn tools(&self) -> Value {
        tools()
    }

    /// The same inventory, typed for the chat model.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools()
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|tool| serde_json::from_value(tool.clone()).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Dispatches one tool call. `Err` is a protocol-level error such as an
    /// unknown tool; invalid arguments are returned as `isError` results.
    pub async fn call(&self, name: &str, args: Value) -> ToolResult {
        let Ok(object) = arguments(&args) else {
            return Ok(tool_error("arguments must be a JSON object"));
        };

        match name {
            "create_project" => {
                if let Err(err) = only_keys(object, &["name"]) {
                    return Ok(err);
                }
                let name = match object.get("name") {
                    None => None,
                    Some(Value::String(name)) => Some(name.clone()),
                    Some(_) => return Ok(tool_error("`name` must be a string")),
                };
                match self.factory.create_project(name.as_deref()).await {
                    Ok(project) => Ok(tool_result(json!(project), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_projects" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_projects().await {
                    Ok(projects) => Ok(tool_result(json!(projects), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_project" => {
                if let Err(err) = only_keys(object, &["id", "slug"]) {
                    return Ok(err);
                }
                match (object.get("id"), object.get("slug")) {
                    (Some(_), Some(_)) => Ok(tool_error("provide exactly one of `id` or `slug`")),
                    (None, None) => Ok(tool_error("provide `id` or `slug`")),
                    (Some(_), None) => {
                        let id = match uuid_arg(object, "id") {
                            Ok(id) => id,
                            Err(err) => return Ok(err),
                        };
                        match self.factory.get_project(id).await {
                            Ok(project) => Ok(tool_result(json!(project), false)),
                            Err(err) => Ok(tool_error(err.to_string())),
                        }
                    }
                    (None, Some(Value::String(slug))) => {
                        match self.factory.get_project_by_slug(slug).await {
                            Ok(Some(project)) => Ok(tool_result(json!(project), false)),
                            Ok(None) => Ok(tool_error(format!("project not found: {slug}"))),
                            Err(err) => Ok(tool_error(err.to_string())),
                        }
                    }
                    (None, Some(_)) => Ok(tool_error("`slug` must be a string")),
                }
            }
            "submit_attempt" => {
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
                match self.factory.submit_attempt(project_id, prompt).await {
                    Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_attempts" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.list_attempts(id).await {
                    Ok(attempts) => Ok(tool_result(json!(attempts), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_attempt" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_attempt(id).await {
                    Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "wait_for_attempt" => {
                if let Err(err) = only_keys(object, &["id", "timeout_ms"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let timeout_ms = match object.get("timeout_ms") {
                    None => 60_000,
                    Some(Value::Number(number)) => match number.as_i64() {
                        Some(value) => value.clamp(0, 300_000) as u64,
                        None => return Ok(tool_error("`timeout_ms` must be an integer")),
                    },
                    Some(_) => return Ok(tool_error("`timeout_ms` must be an integer")),
                };
                match self.wait_for_attempt(id, timeout_ms).await {
                    Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            other => Err((-32602, format!("unknown tool: {other}"))),
        }
    }

    /// Long-polls until the attempt is terminal or `timeout_ms` elapses,
    /// whichever comes first. A timeout is not an error.
    async fn wait_for_attempt(&self, id: Uuid, timeout_ms: u64) -> workbench_core::Result<Attempt> {
        let timeout = Duration::from_millis(timeout_ms);
        let started = Instant::now();
        loop {
            let attempt = self.factory.get_attempt(id).await?;
            if attempt.stage.is_terminal() {
                return Ok(attempt);
            }
            let elapsed = started.elapsed();
            if elapsed >= timeout {
                return Ok(attempt);
            }
            let remaining = timeout - elapsed;
            tokio::time::sleep(remaining.min(Duration::from_millis(250))).await;
        }
    }

    pub async fn handle_message(&self, message: Value) -> Option<Value> {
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
                "instructions": "Call create_project (or find an existing project with list_projects or get_project by id or slug), then submit_attempt, then wait_for_attempt until the attempt is terminal, and report the deployment URL."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tools()),
            "tools/call" => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or((-32602, "missing tool name".to_string()));
                match name {
                    Ok(name) => {
                        let args = params
                            .get("arguments")
                            .cloned()
                            .unwrap_or_else(|| json!({}));
                        self.call(name, args).await
                    }
                    Err(err) => Err(err),
                }
            }
            _ => Err((-32601, format!("method not found: {method}"))),
        };

        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => error_response(id, code, &message),
        })
    }

    pub async fn handle_line(&self, line: &str) -> Option<Value> {
        match serde_json::from_str::<Value>(line) {
            Ok(message) => self.handle_message(message).await,
            Err(_) => Some(error_response(
                Value::Null,
                -32700,
                "parse error: expected a JSON-RPC message",
            )),
        }
    }
}

/// MCP stdio transport: one JSON-RPC message per line, responses on stdout,
/// logs on stderr. Any MCP client can drive the factory through these tools.
pub async fn serve_stdio(factory: Arc<Factory>) -> anyhow::Result<()> {
    let toolset = Toolset::new(factory);
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = BufWriter::new(tokio::io::stdout());

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = toolset.handle_line(&line).await {
            let mut bytes = serde_json::to_vec(&response)?;
            bytes.push(b'\n');
            out.write_all(&bytes).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

pub async fn handle_line(factory: &Arc<Factory>, line: &str) -> Option<Value> {
    Toolset::new(Arc::clone(factory)).handle_line(line).await
}

pub async fn handle_message(factory: &Arc<Factory>, message: Value) -> Option<Value> {
    Toolset::new(Arc::clone(factory))
        .handle_message(message)
        .await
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

/// Successful results carry the JSON as text (for clients that only read
/// text) and as `structuredContent` (for typed clients). MCP requires
/// `structuredContent` to be an object, so array results are wrapped.
fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    if is_error {
        return json!({
            "content": [{ "type": "text", "text": text }],
            "isError": true,
        });
    }
    let structured = match value {
        Value::Object(_) => value,
        other => json!({ "items": other }),
    };
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": false,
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

fn annotations(read_only: bool) -> Value {
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": false,
        "openWorldHint": false,
    })
}

fn tools() -> Value {
    json!({
        "tools": [
            {
                "name": "create_project",
                "description": "Create a project with a git repository and a stable app URL. Returns the project JSON.",
                "annotations": annotations(false),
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
                "annotations": annotations(true),
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
            },
            {
                "name": "get_project",
                "description": "Fetch one project by UUID or slug.",
                "annotations": annotations(true),
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Project UUID." },
                        "slug": { "type": "string", "description": "Project slug, e.g. coffee-shop." }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "submit_attempt",
                "description": "Start a build attempt on a project. Returns the queued attempt; wait for it with wait_for_attempt.",
                "annotations": annotations(false),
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
                "annotations": annotations(true),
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
                "annotations": annotations(true),
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Attempt UUID returned by submit_attempt." }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "wait_for_attempt",
                "description": "Wait for an attempt to finish. Returns its latest state when it reaches a terminal stage or the timeout elapses; a timeout is not an error.",
                "annotations": annotations(true),
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Attempt UUID returned by submit_attempt." },
                        "timeout_ms": { "type": "integer", "minimum": 0, "maximum": 300000, "description": "Maximum wait in milliseconds; defaults to 60000." }
                    },
                    "required": ["id"],
                    "additionalProperties": false
                }
            }
        ]
    })
}
