//! One registry of factory operations and the OpenAPI / MCP views derived from
//! it. Adding an operation here publishes it to both surfaces, and the server
//! contract test proves the HTTP route and MCP tool exist.

use serde_json::{json, Map, Value};

/// One MCP tool advertised for an operation.
pub struct McpTool {
    pub name: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    /// JSON Schema object literal; parsed when a surface asks for the tool.
    pub input_schema: &'static str,
}

/// One operation the factory exposes over HTTP and MCP.
pub struct Operation {
    pub id: &'static str,
    pub summary: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    /// Component schema name for the JSON request body, when there is one.
    pub request: Option<&'static str>,
    /// Component schema name for the JSON success response.
    pub response: &'static str,
    pub status: u16,
    pub mcp: McpTool,
}

pub const OPERATIONS: &[Operation] = &[
    Operation {
        id: "get_health",
        summary: "Report factory status and live project/attempt counts.",
        method: "GET",
        path: "/api/health",
        request: None,
        response: "Health",
        status: 200,
        mcp: McpTool {
            name: "get_health",
            description: "Report factory status and live project/attempt counts.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "create_project",
        summary: "Create a project with a repository and a stable app URL.",
        method: "POST",
        path: "/api/projects",
        request: Some("CreateProject"),
        response: "Project",
        status: 201,
        mcp: McpTool {
            name: "create_project",
            description: "Create a project with a git repository and a stable app URL. Returns the project JSON.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string","description":"Optional display name; the slug is derived from it."}},"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "list_projects",
        summary: "List live projects, newest first.",
        method: "GET",
        path: "/api/projects",
        request: None,
        response: "ProjectList",
        status: 200,
        mcp: McpTool {
            name: "list_projects",
            description: "List all live projects, newest first.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "get_project",
        summary: "Read one live project by UUID.",
        method: "GET",
        path: "/api/projects/{id}",
        request: None,
        response: "Project",
        status: 200,
        mcp: McpTool {
            name: "get_project",
            description: "Fetch one live project by UUID or slug.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."},"slug":{"type":"string","description":"Project slug, e.g. coffee-shop."}},"oneOf":[{"required":["id"]},{"required":["slug"]}],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "update_project",
        summary: "Rename a live project's display name.",
        method: "PATCH",
        path: "/api/projects/{id}",
        request: Some("UpdateProject"),
        response: "Project",
        status: 200,
        mcp: McpTool {
            name: "update_project",
            description: "Rename a live project. The slug and deployment URL do not change.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."},"name":{"type":"string","description":"New display name."}},"required":["id","name"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "delete_project",
        summary: "Soft-delete a live project, hiding it while keeping its data.",
        method: "DELETE",
        path: "/api/projects/{id}",
        request: None,
        response: "Project",
        status: 200,
        mcp: McpTool {
            name: "delete_project",
            description: "Soft-delete a project. It disappears from reads and its app URL stops serving; records, repository, and deployments remain on disk.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."}},"required":["id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "submit_attempt",
        summary: "Start a build attempt on a live project.",
        method: "POST",
        path: "/api/projects/{id}/attempts",
        request: Some("SubmitAttempt"),
        response: "Attempt",
        status: 201,
        mcp: McpTool {
            name: "submit_attempt",
            description: "Start a build attempt on a project. Returns the queued attempt; wait for it with wait_for_attempt.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","description":"Project UUID to build."},"prompt":{"type":"string","description":"What to build."}},"required":["project_id","prompt"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "list_attempts",
        summary: "List a live project's attempts, newest first.",
        method: "GET",
        path: "/api/projects/{id}/attempts",
        request: None,
        response: "AttemptList",
        status: 200,
        mcp: McpTool {
            name: "list_attempts",
            description: "List a project's attempts, newest first.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."}},"required":["id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "get_attempt",
        summary: "Read one attempt with its stage, logs, error, and deployment.",
        method: "GET",
        path: "/api/attempts/{id}",
        request: None,
        response: "Attempt",
        status: 200,
        mcp: McpTool {
            name: "get_attempt",
            description: "Fetch one attempt, including stage, logs, error, and deployment.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Attempt UUID returned by submit_attempt."}},"required":["id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "get_overview",
        summary: "Summarize live work across every project.",
        method: "GET",
        path: "/api/overview",
        request: None,
        response: "Overview",
        status: 200,
        mcp: McpTool {
            name: "get_overview",
            description: "Summarize every live project's board: stage counts, running cards, and cards that need attention.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "get_board",
        summary: "Read a project's board with ordered stages and work items.",
        method: "GET",
        path: "/api/projects/{id}/board",
        request: None,
        response: "Board",
        status: 200,
        mcp: McpTool {
            name: "get_board",
            description: "Read a project's board: ordered stages, ordered items, and each item's latest attempt.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."}},"required":["id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "create_stage",
        summary: "Add a stage to a project's board.",
        method: "POST",
        path: "/api/projects/{id}/stages",
        request: Some("CreateStage"),
        response: "BoardStage",
        status: 201,
        mcp: McpTool {
            name: "create_stage",
            description: "Add a board stage. Position defaults to the end; a success target must stay inside the project and must not close a cycle.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","description":"Project UUID."},"name":{"type":"string","description":"Stage name."},"auto_start":{"type":"boolean","description":"Start work when an item enters this stage."},"on_success_stage_id":{"type":["string","null"],"description":"Stage to move successful items to."},"max_retries":{"type":"integer","minimum":0,"description":"Automatic retry budget; defaults to 3."},"position":{"type":"integer","minimum":0,"description":"Insert index; defaults to the end."}},"required":["project_id","name"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "update_stage",
        summary: "Change a stage's name, order, or policy.",
        method: "PATCH",
        path: "/api/projects/{id}/stages/{stage_id}",
        request: Some("UpdateStage"),
        response: "BoardStage",
        status: 200,
        mcp: McpTool {
            name: "update_stage",
            description: "Update a board stage's name, position, auto-start flag, success target, or retry budget. A success target that closes a cycle is refused.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"stage_id":{"type":"string"},"name":{"type":"string"},"position":{"type":"integer","minimum":0},"auto_start":{"type":"boolean"},"on_success_stage_id":{"type":["string","null"]},"max_retries":{"type":"integer","minimum":0}},"required":["project_id","stage_id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "delete_stage",
        summary: "Delete an empty stage from a project's board.",
        method: "DELETE",
        path: "/api/projects/{id}/stages/{stage_id}",
        request: None,
        response: "Deleted",
        status: 200,
        mcp: McpTool {
            name: "delete_stage",
            description: "Delete a board stage. It must be empty and must not be the project's last stage.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"stage_id":{"type":"string"}},"required":["project_id","stage_id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "create_work_item",
        summary: "Create a work item on a project's board.",
        method: "POST",
        path: "/api/projects/{id}/work-items",
        request: Some("CreateWorkItem"),
        response: "WorkItem",
        status: 201,
        mcp: McpTool {
            name: "create_work_item",
            description: "Create a board card. Creating it in an auto-start stage queues an attempt.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"board_stage_id":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"priority":{"type":"string","enum":["low","normal","high","urgent"]},"labels":{"type":"array","items":{"type":"string"}},"assignee":{"type":["string","null"]},"position":{"type":"integer","minimum":0}},"required":["project_id","board_stage_id","title"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "get_work_item",
        summary: "Read one work item and its attempt history.",
        method: "GET",
        path: "/api/projects/{id}/work-items/{item_id}",
        request: None,
        response: "WorkItemDetail",
        status: 200,
        mcp: McpTool {
            name: "get_work_item",
            description: "Read a board card and all of its linked attempts, newest first.",
            read_only: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "update_work_item",
        summary: "Edit a work item's fields.",
        method: "PATCH",
        path: "/api/projects/{id}/work-items/{item_id}",
        request: Some("UpdateWorkItem"),
        response: "WorkItem",
        status: 200,
        mcp: McpTool {
            name: "update_work_item",
            description: "Edit a board card's title, description, priority, labels, or assignee. Moving it is a separate operation.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"priority":{"type":"string","enum":["low","normal","high","urgent"]},"labels":{"type":"array","items":{"type":"string"}},"assignee":{"type":["string","null"]}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "move_work_item",
        summary: "Move a work item to a stage and position.",
        method: "POST",
        path: "/api/projects/{id}/work-items/{item_id}/move",
        request: Some("MoveWorkItem"),
        response: "WorkItem",
        status: 200,
        mcp: McpTool {
            name: "move_work_item",
            description: "Move a board card. Entering an auto-start stage queues an attempt; the manual move resets the retry budget.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"},"board_stage_id":{"type":"string"},"position":{"type":"integer","minimum":0}},"required":["project_id","item_id","board_stage_id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "delete_work_item",
        summary: "Delete a work item with no active attempt.",
        method: "DELETE",
        path: "/api/projects/{id}/work-items/{item_id}",
        request: None,
        response: "Deleted",
        status: 200,
        mcp: McpTool {
            name: "delete_work_item",
            description: "Delete a board card. It must have no queued or running attempt.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        },
    },
    Operation {
        id: "start_work_item",
        summary: "Start an attempt from a work item.",
        method: "POST",
        path: "/api/projects/{id}/work-items/{item_id}/start",
        request: None,
        response: "Attempt",
        status: 201,
        mcp: McpTool {
            name: "start_work_item",
            description: "Start a linked attempt from a board card. Uses the description, or the title when the description is empty.",
            read_only: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        },
    },
];

fn schema(raw: &str) -> Value {
    serde_json::from_str(raw).expect("registry schema literals are valid JSON")
}

fn paths(path: &str) -> Vec<String> {
    path.split('/')
        .filter_map(|segment| {
            segment
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
                .map(str::to_string)
        })
        .collect()
}

fn tag(path: &str) -> &'static str {
    if path.starts_with("/api/attempts") {
        "attempts"
    } else if path == "/api/health" {
        "system"
    } else {
        "projects"
    }
}

fn response_schema(name: &str) -> Value {
    json!({ "$ref": format!("#/components/schemas/{name}") })
}

fn operation_object(operation: &Operation) -> Value {
    let parameters: Vec<Value> = paths(operation.path)
        .into_iter()
        .map(|name| {
            json!({
                "name": name,
                "in": "path",
                "required": true,
                "schema": { "type": "string" },
            })
        })
        .collect();

    let mut object = json!({
        "operationId": operation.id,
        "summary": operation.summary,
        "tags": [tag(operation.path)],
        "parameters": parameters,
        "responses": {
            operation.status.to_string(): {
                "description": "Successful response.",
                "content": {
                    "application/json": {
                        "schema": response_schema(operation.response),
                    }
                }
            },
            "default": {
                "description": "Error response.",
                "content": {
                    "application/json": {
                        "schema": response_schema("Error"),
                    }
                }
            }
        }
    });

    if let Some(request) = operation.request {
        object["requestBody"] = json!({
            "required": true,
            "content": {
                "application/json": {
                    "schema": response_schema(request),
                }
            }
        });
    }

    object
}

/// OpenAPI 3.1 document derived from [`OPERATIONS`].
pub fn openapi() -> Value {
    let mut document_paths = Map::new();
    for operation in OPERATIONS {
        let entry = document_paths
            .entry(operation.path.to_string())
            .or_insert_with(|| json!({}));
        entry[operation.method.to_ascii_lowercase()] = operation_object(operation);
    }

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Workbench API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Manage projects and build attempts. The same operations are available as MCP tools at /mcp.",
        },
        "paths": Value::Object(document_paths),
        "components": {
            "schemas": component_schemas(),
        },
    })
}

/// MCP `tools/list` payload derived from [`OPERATIONS`]. The MCP-only
/// `wait_for_attempt` helper is appended by the server.
pub fn mcp_tools() -> Value {
    let tools: Vec<Value> = OPERATIONS
        .iter()
        .map(|operation| {
            json!({
                "name": operation.mcp.name,
                "description": operation.mcp.description,
                "annotations": {
                    "readOnlyHint": operation.mcp.read_only,
                    "destructiveHint": false,
                    "openWorldHint": false,
                },
                "inputSchema": schema(operation.mcp.input_schema),
            })
        })
        .collect();
    json!({ "tools": tools })
}

fn component_schemas() -> Value {
    json!({
        "Error": {
            "type": "object",
            "required": ["error"],
            "properties": {
                "error": { "type": "string" }
            }
        },
        "Health": {
            "type": "object",
            "required": ["status", "projects", "attempts"],
            "properties": {
                "status": { "type": "string", "enum": ["ok"] },
                "projects": { "type": "integer", "minimum": 0 },
                "attempts": { "type": "integer", "minimum": 0 }
            }
        },
        "Project": {
            "type": "object",
            "required": [
                "id", "slug", "name", "repository_url", "url",
                "created_at", "updated_at", "deleted_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "repository_url": { "type": "string" },
                "url": { "type": "string" },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" },
                "deleted_at": {
                    "type": ["string", "null"],
                    "format": "date-time"
                }
            }
        },
        "ProjectList": {
            "type": "array",
            "items": response_schema("Project")
        },
        "LogLine": {
            "type": "object",
            "required": ["at", "message"],
            "properties": {
                "at": { "type": "string", "format": "date-time" },
                "message": { "type": "string" }
            }
        },
        "Deployment": {
            "type": "object",
            "required": ["url", "target", "adapter"],
            "properties": {
                "url": { "type": "string" },
                "target": { "type": "string" },
                "adapter": { "type": "string" }
            }
        },
        "Attempt": {
            "type": "object",
            "required": [
                "id", "project_id", "name", "prompt", "stage", "logs",
                "deployment", "error", "work_item_id", "origin_stage_id",
                "created_at", "updated_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "project_id": { "type": "string", "format": "uuid" },
                "name": { "type": "string" },
                "prompt": { "type": "string" },
                "stage": {
                    "type": "string",
                    "enum": [
                        "queued", "generating", "building", "deploying",
                        "deployed", "failed"
                    ]
                },
                "logs": {
                    "type": "array",
                    "items": response_schema("LogLine")
                },
                "deployment": {
                    "type": ["object", "null"],
                    "properties": {
                        "url": { "type": "string" },
                        "target": { "type": "string" },
                        "adapter": { "type": "string" }
                    }
                },
                "error": { "type": ["string", "null"] },
                "work_item_id": {
                    "type": ["string", "null"],
                    "format": "uuid"
                },
                "origin_stage_id": {
                    "type": ["string", "null"],
                    "format": "uuid"
                },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "AttemptList": {
            "type": "array",
            "items": response_schema("Attempt")
        },
        "BoardStage": {
            "type": "object",
            "required": [
                "id", "project_id", "name", "position", "auto_start",
                "on_success_stage_id", "max_retries", "created_at", "updated_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "project_id": { "type": "string", "format": "uuid" },
                "name": { "type": "string" },
                "position": { "type": "integer", "minimum": 0 },
                "auto_start": { "type": "boolean" },
                "on_success_stage_id": {
                    "type": ["string", "null"],
                    "format": "uuid"
                },
                "max_retries": { "type": "integer", "minimum": 0 },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "WorkItem": {
            "type": "object",
            "required": [
                "id", "project_id", "board_stage_id", "title", "description",
                "priority", "labels", "assignee", "position", "retry_count",
                "created_at", "updated_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "project_id": { "type": "string", "format": "uuid" },
                "board_stage_id": { "type": "string", "format": "uuid" },
                "title": { "type": "string" },
                "description": { "type": "string" },
                "priority": {
                    "type": "string",
                    "enum": ["low", "normal", "high", "urgent"]
                },
                "labels": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "assignee": { "type": ["string", "null"] },
                "position": { "type": "integer", "minimum": 0 },
                "retry_count": { "type": "integer", "minimum": 0 },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "BoardItem": {
            "allOf": [
                response_schema("WorkItem"),
                {
                    "type": "object",
                    "required": ["latest_attempt"],
                    "properties": {
                        "latest_attempt": {
                            "type": ["object", "null"],
                            "allOf": [response_schema("Attempt")]
                        }
                    }
                }
            ]
        },
        "BoardStageColumn": {
            "allOf": [
                response_schema("BoardStage"),
                {
                    "type": "object",
                    "required": ["items"],
                    "properties": {
                        "items": {
                            "type": "array",
                            "items": response_schema("BoardItem")
                        }
                    }
                }
            ]
        },
        "Board": {
            "type": "object",
            "required": ["project_id", "stages"],
            "properties": {
                "project_id": { "type": "string", "format": "uuid" },
                "stages": {
                    "type": "array",
                    "items": response_schema("BoardStageColumn")
                }
            }
        },
        "WorkItemDetail": {
            "allOf": [
                response_schema("WorkItem"),
                {
                    "type": "object",
                    "required": ["attempts"],
                    "properties": {
                        "attempts": {
                            "type": "array",
                            "items": response_schema("Attempt")
                        }
                    }
                }
            ]
        },
        "StageCount": {
            "type": "object",
            "required": ["stage_id", "name", "count"],
            "properties": {
                "stage_id": { "type": "string", "format": "uuid" },
                "name": { "type": "string" },
                "count": { "type": "integer", "minimum": 0 }
            }
        },
        "ProjectOverview": {
            "type": "object",
            "required": [
                "id", "slug", "name", "url", "stages", "running",
                "needs_attention"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "url": { "type": "string" },
                "stages": {
                    "type": "array",
                    "items": response_schema("StageCount")
                },
                "running": { "type": "integer", "minimum": 0 },
                "needs_attention": { "type": "integer", "minimum": 0 }
            }
        },
        "Overview": {
            "type": "object",
            "required": ["projects"],
            "properties": {
                "projects": {
                    "type": "array",
                    "items": response_schema("ProjectOverview")
                }
            }
        },
        "Deleted": {
            "type": "object",
            "required": ["deleted"],
            "properties": {
                "deleted": { "type": "boolean" }
            }
        },
        "CreateProject": {
            "type": "object",
            "properties": {
                "name": { "type": "string" }
            },
            "additionalProperties": false
        },
        "UpdateProject": {
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        },
        "SubmitAttempt": {
            "type": "object",
            "required": ["prompt"],
            "properties": {
                "prompt": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        },
        "CreateStage": {
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "minLength": 1 },
                "auto_start": { "type": "boolean" },
                "on_success_stage_id": { "type": ["string", "null"] },
                "max_retries": { "type": "integer", "minimum": 0 },
                "position": { "type": "integer", "minimum": 0 }
            },
            "additionalProperties": false
        },
        "UpdateStage": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "minLength": 1 },
                "position": { "type": "integer", "minimum": 0 },
                "auto_start": { "type": "boolean" },
                "on_success_stage_id": { "type": ["string", "null"] },
                "max_retries": { "type": "integer", "minimum": 0 }
            },
            "additionalProperties": false
        },
        "CreateWorkItem": {
            "type": "object",
            "required": ["board_stage_id", "title"],
            "properties": {
                "board_stage_id": { "type": "string", "format": "uuid" },
                "title": { "type": "string", "minLength": 1 },
                "description": { "type": "string" },
                "priority": {
                    "type": "string",
                    "enum": ["low", "normal", "high", "urgent"]
                },
                "labels": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "assignee": { "type": ["string", "null"] },
                "position": { "type": "integer", "minimum": 0 }
            },
            "additionalProperties": false
        },
        "UpdateWorkItem": {
            "type": "object",
            "properties": {
                "title": { "type": "string", "minLength": 1 },
                "description": { "type": "string" },
                "priority": {
                    "type": "string",
                    "enum": ["low", "normal", "high", "urgent"]
                },
                "labels": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "assignee": { "type": ["string", "null"] }
            },
            "additionalProperties": false
        },
        "MoveWorkItem": {
            "type": "object",
            "required": ["board_stage_id"],
            "properties": {
                "board_stage_id": { "type": "string", "format": "uuid" },
                "position": { "type": "integer", "minimum": 0 }
            },
            "additionalProperties": false
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn operation_ids_methods_paths_and_tools_are_unique() {
        let mut ids = HashSet::new();
        let mut routes = HashSet::new();
        let mut tools = HashSet::new();
        for operation in OPERATIONS {
            assert!(ids.insert(operation.id), "duplicate id {}", operation.id);
            assert!(
                routes.insert((operation.method, operation.path)),
                "duplicate route {} {}",
                operation.method,
                operation.path
            );
            assert!(
                tools.insert(operation.mcp.name),
                "duplicate tool {}",
                operation.mcp.name
            );
            assert!(operation.id.starts_with(|c: char| c.is_ascii_lowercase()));
            assert!(matches!(
                operation.method,
                "GET" | "POST" | "PATCH" | "DELETE"
            ));
            assert!(operation.path.starts_with("/api/"));
            assert!(operation.status >= 200 && operation.status < 300);
        }
    }

    #[test]
    fn openapi_lists_every_operation_and_resolves_every_ref() {
        let document = openapi();
        assert_eq!(document["openapi"], "3.1.0");

        let schemas = document["components"]["schemas"]
            .as_object()
            .expect("components.schemas object");
        for operation in OPERATIONS {
            let entry = &document["paths"][operation.path];
            let method = operation.method.to_ascii_lowercase();
            assert!(
                entry.get(&method).is_some(),
                "missing {} {}",
                operation.method,
                operation.path
            );
            assert_eq!(entry[&method]["operationId"], operation.id);

            let mut refs = Vec::new();
            if let Some(request) = operation.request {
                refs.push(request.to_string());
            }
            refs.push(operation.response.to_string());
            for name in refs {
                assert!(schemas.contains_key(&name), "missing schema {name}");
            }

            let expected_params = paths(operation.path).len();
            assert_eq!(
                entry[&method]["parameters"].as_array().unwrap().len(),
                expected_params
            );
            for parameter in entry[&method]["parameters"].as_array().unwrap() {
                assert_eq!(parameter["in"], "path");
                assert_eq!(parameter["required"], true);
            }

            assert!(entry[&method]["responses"]
                .get(operation.status.to_string())
                .is_some());
            if let Some(request) = operation.request {
                assert_eq!(
                    entry[&method]["requestBody"]["content"]["application/json"]["schema"]["$ref"],
                    format!("#/components/schemas/{request}")
                );
            }
        }
    }

    #[test]
    fn mcp_tools_match_the_registry() {
        let tools = mcp_tools();
        let tools = tools["tools"].as_array().unwrap();
        assert_eq!(tools.len(), OPERATIONS.len());
        for (tool, operation) in tools.iter().zip(OPERATIONS) {
            assert_eq!(tool["name"], operation.mcp.name);
            assert_eq!(tool["description"], operation.mcp.description);
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            assert_eq!(tool["annotations"]["readOnlyHint"], operation.mcp.read_only);
            assert_eq!(tool["annotations"]["destructiveHint"], false);
            assert_eq!(tool["annotations"]["openWorldHint"], false);
        }
    }
}
