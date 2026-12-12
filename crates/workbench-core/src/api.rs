//! One registry of factory operations and the OpenAPI / MCP views derived from
//! it. Adding an operation here publishes every declared surface, and the
//! server contract test checks the HTTP and MCP inventories.

use serde_json::{json, Map, Value};
use std::collections::HashSet;

/// One MCP tool advertised for an operation.
pub struct McpTool {
    pub name: &'static str,
    /// Short human-readable label shown by MCP clients.
    pub title: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    /// JSON Schema object literal; parsed when a surface asks for the tool.
    pub input_schema: &'static str,
}

/// One operation the factory exposes over HTTP, MCP, or both.
pub struct Operation {
    pub id: &'static str,
    pub summary: &'static str,
    pub method: Option<&'static str>,
    pub path: Option<&'static str>,
    /// Component schema name for the JSON request body, when there is one.
    pub request: Option<&'static str>,
    /// Component schema name for the JSON success response.
    pub response: &'static str,
    pub success_statuses: &'static [u16],
    pub mcp: Option<McpTool>,
}

const fn http_operation(
    id: &'static str,
    summary: &'static str,
    method: &'static str,
    path: &'static str,
    request: Option<&'static str>,
    response: &'static str,
    statuses: &'static [u16],
) -> Operation {
    Operation {
        id,
        summary,
        method: Some(method),
        path: Some(path),
        request,
        response,
        success_statuses: statuses,
        mcp: None,
    }
}

const fn with_mcp(mut operation: Operation, tool: McpTool) -> Operation {
    operation.mcp = Some(tool);
    operation
}

pub const OPERATIONS: &[Operation] = &[
    Operation {
        id: "get_health",
        summary: "Report factory status, live project/attempt counts, and the build identity.",
        method: Some("GET"),
        path: Some("/api/health"),
        request: None,
        response: "Health",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_health",
            title: "Get health",
            description: "Report factory status, live project/attempt counts, and the build identity (version, commit, build time).",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "create_org",
        summary: "Create an org and make the caller its owner.",
        method: Some("POST"),
        path: Some("/api/orgs"),
        request: Some("CreateOrg"),
        response: "Org",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "create_org",
            title: "Create org",
            description: "Create an org and become its owner.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_orgs",
        summary: "List orgs the caller belongs to.",
        method: Some("GET"),
        path: Some("/api/orgs"),
        request: None,
        response: "OrgList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_orgs",
            title: "List orgs",
            description: "List orgs the caller belongs to, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_org",
        summary: "Read an org the caller belongs to.",
        method: Some("GET"),
        path: Some("/api/orgs/{org_id}"),
        request: None,
        response: "Org",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_org",
            title: "Get org",
            description: "Read an org by UUID.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"}},"required":["org_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_org",
        summary: "Rename an org.",
        method: Some("PATCH"),
        path: Some("/api/orgs/{org_id}"),
        request: Some("UpdateOrg"),
        response: "Org",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_org",
            title: "Update org",
            description: "Rename an org. Requires admin or owner.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"},"name":{"type":"string"}},"required":["org_id","name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_org",
        summary: "Soft-delete an empty org.",
        method: Some("DELETE"),
        path: Some("/api/orgs/{org_id}"),
        request: None,
        response: "Deleted",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_org",
            title: "Delete org",
            description: "Soft-delete an org with no live projects. Requires owner.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"}},"required":["org_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_members",
        summary: "List org memberships.",
        method: Some("GET"),
        path: Some("/api/orgs/{org_id}/members"),
        request: None,
        response: "MembershipList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_members",
            title: "List members",
            description: "List members of an org. Requires admin or owner.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"}},"required":["org_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_member",
        summary: "Change a member's role.",
        method: Some("PATCH"),
        path: Some("/api/orgs/{org_id}/members/{subject}"),
        request: Some("UpdateMember"),
        response: "Membership",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_member",
            title: "Update member",
            description: "Change a member role. Requires owner.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"},"subject":{"type":"string"},"role":{"type":"string","enum":["owner","admin","member"]}},"required":["org_id","subject","role"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "remove_member",
        summary: "Remove a member from an org.",
        method: Some("DELETE"),
        path: Some("/api/orgs/{org_id}/members/{subject}"),
        request: None,
        response: "Deleted",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "remove_member",
            title: "Remove member",
            description: "Remove a member. Requires admin, or owner when removing an admin or owner.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"},"subject":{"type":"string"}},"required":["org_id","subject"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "create_invite",
        summary: "Create a single-use org invite.",
        method: Some("POST"),
        path: Some("/api/orgs/{org_id}/invites"),
        request: Some("CreateInvite"),
        response: "CreatedInvite",
        success_statuses: &[201],
        mcp: None,
    },
    Operation {
        id: "list_invites",
        summary: "List org invites without token values.",
        method: Some("GET"),
        path: Some("/api/orgs/{org_id}/invites"),
        request: None,
        response: "InviteList",
        success_statuses: &[200],
        mcp: None,
    },
    Operation {
        id: "delete_invite",
        summary: "Revoke an unused org invite.",
        method: Some("DELETE"),
        path: Some("/api/orgs/{org_id}/invites/{invite_id}"),
        request: None,
        response: "Deleted",
        success_statuses: &[200],
        mcp: None,
    },
    Operation {
        id: "accept_invite",
        summary: "Redeem an org invite.",
        method: Some("POST"),
        path: Some("/api/invites/{token}/accept"),
        request: None,
        response: "Membership",
        success_statuses: &[201],
        mcp: None,
    },
    Operation {
        id: "create_token",
        summary: "Create a personal API token.",
        method: Some("POST"),
        path: Some("/api/tokens"),
        request: Some("CreateToken"),
        response: "CreatedApiToken",
        success_statuses: &[201],
        mcp: None,
    },
    Operation {
        id: "list_tokens",
        summary: "List personal API token metadata.",
        method: Some("GET"),
        path: Some("/api/tokens"),
        request: None,
        response: "ApiTokenList",
        success_statuses: &[200],
        mcp: None,
    },
    Operation {
        id: "delete_token",
        summary: "Revoke a personal API token.",
        method: Some("DELETE"),
        path: Some("/api/tokens/{id}"),
        request: None,
        response: "Deleted",
        success_statuses: &[200],
        mcp: None,
    },
    http_operation("list_workers", "List workers and token metadata.", "GET", "/api/operators/workers", None, "WorkerRecordList", &[200]),
    http_operation("create_worker", "Create a worker.", "POST", "/api/operators/workers", Some("CreateWorker"), "WorkerIdentity", &[201]),
    http_operation("issue_worker_token", "Issue a worker token.", "POST", "/api/operators/workers/{worker_id}/tokens", None, "CreatedWorkerToken", &[201]),
    http_operation("revoke_worker_token", "Revoke a worker token.", "DELETE", "/api/operators/workers/{worker_id}/tokens/{token_id}", None, "Deleted", &[200]),
    http_operation("worker_lease", "Lease the next eligible attempt for this worker.", "POST", "/api/workers/v1/leases", None, "WorkerLeaseResponse", &[200]),
    http_operation("worker_heartbeat", "Extend an active worker lease.", "POST", "/api/workers/v1/leases/{lease_id}/heartbeat", Some("WorkerLeaseRef"), "WorkerHeartbeatResponse", &[200]),
    http_operation("worker_report", "Report a validated attempt stage and log entry.", "POST", "/api/workers/v1/leases/{lease_id}/reports", Some("WorkerReport"), "WorkerReportResponse", &[200]),
    http_operation("worker_get_artifact", "Read artifact metadata for the active lease.", "GET", "/api/workers/v1/leases/{lease_id}/artifacts/{kind}", None, "AttemptArtifactMetadata", &[200]),
    http_operation("worker_put_artifact", "Upload a validated gzip archive for the active lease.", "PUT", "/api/workers/v1/leases/{lease_id}/artifacts/{kind}", None, "ArtifactMetadataAccepted", &[202]),
    http_operation("worker_release", "Release an active worker lease.", "DELETE", "/api/workers/v1/leases/{lease_id}", Some("WorkerLeaseRef"), "WorkerReleased", &[200]),
    Operation {
        id: "create_project",
        summary: "Create a project under an organization.",
        method: Some("POST"),
        path: Some("/api/orgs/{org_id}/projects"),
        request: Some("CreateProject"),
        response: "Project",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "create_project",
            title: "Create project",
            description: "Create a project in an organization. Returns the project JSON.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"},"name":{"type":"string","description":"Optional display name; the slug is derived from it."},"repository_url":{"type":"string","description":"Optional existing repository URL to attach instead of provisioning one."}},"required":["org_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_projects",
        summary: "List an organization's live projects, newest first.",
        method: Some("GET"),
        path: Some("/api/orgs/{org_id}/projects"),
        request: None,
        response: "ProjectList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_projects",
            title: "List projects",
            description: "List live projects in an organization, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"}},"required":["org_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_project",
        summary: "Read one live project by UUID.",
        method: Some("GET"),
        path: Some("/api/projects/{id}"),
        request: None,
        response: "Project",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_project",
            title: "Get project",
            description: "Fetch one live project by UUID or by org_id and slug.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."},"org_id":{"type":"string","format":"uuid"},"slug":{"type":"string","description":"Project slug, e.g. coffee-shop."}},"oneOf":[{"required":["id"]},{"required":["org_id","slug"]}],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_project",
        summary: "Rename a live project's display name.",
        method: Some("PATCH"),
        path: Some("/api/projects/{id}"),
        request: Some("UpdateProject"),
        response: "Project",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_project",
            title: "Update project",
            description: "Rename a live project. The slug and deployment URL do not change.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."},"name":{"type":"string","description":"New display name."}},"required":["id","name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_project",
        summary: "Soft-delete a live project, hiding it while keeping its data.",
        method: Some("DELETE"),
        path: Some("/api/projects/{id}"),
        request: None,
        response: "Project",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_project",
            title: "Delete project",
            description: "Soft-delete a project. It disappears from reads and its app URL stops serving; records, repository, and deployments remain on disk.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "submit_attempt",
        summary: "Start a build attempt on a live project.",
        method: Some("POST"),
        path: Some("/api/projects/{id}/attempts"),
        request: Some("SubmitAttempt"),
        response: "Attempt",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "submit_attempt",
            title: "Submit attempt",
            description: "Start a build attempt on a project. Returns the queued attempt; wait for it with wait_for_attempt.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","description":"Project UUID to build."},"prompt":{"type":"string","description":"What to build."}},"required":["project_id","prompt"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_attempts",
        summary: "List a live project's attempts, newest first.",
        method: Some("GET"),
        path: Some("/api/projects/{id}/attempts"),
        request: None,
        response: "AttemptList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_attempts",
            title: "List attempts",
            description: "List a project's attempts, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_attempt",
        summary: "Read one attempt with its stage, logs, error, and deployment.",
        method: Some("GET"),
        path: Some("/api/attempts/{id}"),
        request: None,
        response: "Attempt",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_attempt",
            title: "Get attempt",
            description: "Fetch one attempt, including stage, logs, error, and deployment.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Attempt UUID returned by submit_attempt."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_overview",
        summary: "Summarize live work across every project.",
        method: Some("GET"),
        path: Some("/api/overview"),
        request: None,
        response: "Overview",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_overview",
            title: "Get overview",
            description: "Summarize every live project's board: stage counts, running cards, and cards that need attention.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_board",
        summary: "Read a project's board with ordered stages and work items.",
        method: Some("GET"),
        path: Some("/api/projects/{id}/board"),
        request: None,
        response: "Board",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_board",
            title: "Get board",
            description: "Read a project's board: ordered stages, ordered items, and each item's latest attempt.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Project UUID."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "create_stage",
        summary: "Add a stage to a project's board.",
        method: Some("POST"),
        path: Some("/api/projects/{id}/stages"),
        request: Some("CreateStage"),
        response: "BoardStage",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "create_stage",
            title: "Create stage",
            description: "Add a board stage. Position defaults to the end; a success target must stay inside the project and must not close a cycle.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","description":"Project UUID."},"name":{"type":"string","description":"Stage name."},"auto_start":{"type":"boolean","description":"Start work when an item enters this stage."},"on_success_stage_id":{"type":["string","null"],"description":"Stage to move successful items to."},"max_retries":{"type":"integer","minimum":0,"description":"Automatic retry budget; defaults to 3."},"position":{"type":"integer","minimum":0,"description":"Insert index; defaults to the end."}},"required":["project_id","name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_stage",
        summary: "Change a stage's name, order, or policy.",
        method: Some("PATCH"),
        path: Some("/api/projects/{id}/stages/{stage_id}"),
        request: Some("UpdateStage"),
        response: "BoardStage",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_stage",
            title: "Update stage",
            description: "Update a board stage's name, position, auto-start flag, success target, or retry budget. A success target that closes a cycle is refused.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"stage_id":{"type":"string"},"name":{"type":"string"},"position":{"type":"integer","minimum":0},"auto_start":{"type":"boolean"},"on_success_stage_id":{"type":["string","null"]},"max_retries":{"type":"integer","minimum":0}},"required":["project_id","stage_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_stage",
        summary: "Delete an empty stage from a project's board.",
        method: Some("DELETE"),
        path: Some("/api/projects/{id}/stages/{stage_id}"),
        request: None,
        response: "Deleted",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_stage",
            title: "Delete stage",
            description: "Delete a board stage. It must be empty and must not be the project's last stage.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"stage_id":{"type":"string"}},"required":["project_id","stage_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "create_work_item",
        summary: "Create a work item on a project's board.",
        method: Some("POST"),
        path: Some("/api/projects/{id}/work-items"),
        request: Some("CreateWorkItem"),
        response: "WorkItem",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "create_work_item",
            title: "Create work item",
            description: "Create a board card. Creating it in an auto-start stage queues an attempt.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"board_stage_id":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"priority":{"type":"string","enum":["low","normal","high","urgent"]},"labels":{"type":"array","items":{"type":"string"}},"assignee":{"type":["string","null"]},"position":{"type":"integer","minimum":0}},"required":["project_id","board_stage_id","title"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_work_item",
        summary: "Read one work item and its attempt history.",
        method: Some("GET"),
        path: Some("/api/projects/{id}/work-items/{item_id}"),
        request: None,
        response: "WorkItemDetail",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_work_item",
            title: "Get work item",
            description: "Read a board card and all of its linked attempts, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_work_item",
        summary: "Edit a work item's fields.",
        method: Some("PATCH"),
        path: Some("/api/projects/{id}/work-items/{item_id}"),
        request: Some("UpdateWorkItem"),
        response: "WorkItem",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_work_item",
            title: "Update work item",
            description: "Edit a board card's title, description, priority, labels, or assignee. Moving it is a separate operation.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"priority":{"type":"string","enum":["low","normal","high","urgent"]},"labels":{"type":"array","items":{"type":"string"}},"assignee":{"type":["string","null"]}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "move_work_item",
        summary: "Move a work item to a stage and position.",
        method: Some("POST"),
        path: Some("/api/projects/{id}/work-items/{item_id}/move"),
        request: Some("MoveWorkItem"),
        response: "WorkItem",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "move_work_item",
            title: "Move work item",
            description: "Move a board card. Entering an auto-start stage queues an attempt; the manual move resets the retry budget.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"},"board_stage_id":{"type":"string"},"position":{"type":"integer","minimum":0}},"required":["project_id","item_id","board_stage_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_work_item",
        summary: "Delete a work item with no active attempt.",
        method: Some("DELETE"),
        path: Some("/api/projects/{id}/work-items/{item_id}"),
        request: None,
        response: "Deleted",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_work_item",
            title: "Delete work item",
            description: "Delete a board card. It must have no queued or running attempt.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "start_work_item",
        summary: "Start an attempt from a work item.",
        method: Some("POST"),
        path: Some("/api/projects/{id}/work-items/{item_id}/start"),
        request: None,
        response: "Attempt",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "start_work_item",
            title: "Start work item",
            description: "Start a linked attempt from a board card. Uses the description, or the title when the description is empty.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string"},"item_id":{"type":"string"}},"required":["project_id","item_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_deliveries",
        summary: "List webhook deliveries, newest first.",
        method: Some("GET"),
        path: Some("/api/deliveries"),
        request: None,
        response: "DeliveryList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_deliveries",
            title: "List deliveries",
            description: "List webhook deliveries, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_delivery",
        summary: "Read one webhook delivery with its status and run link.",
        method: Some("GET"),
        path: Some("/api/deliveries/{id}"),
        request: None,
        response: "Delivery",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_delivery",
            title: "Get delivery",
            description: "Fetch one webhook delivery, including its status, reason, and run id.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Delivery UUID."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_agents",
        summary: "List event-agent definitions.",
        method: Some("GET"),
        path: Some("/api/agents"),
        request: None,
        response: "AgentList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_agents",
            title: "List agents",
            description: "List agent definitions, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "create_agent",
        summary: "Create an event-agent definition.",
        method: Some("POST"),
        path: Some("/api/agents"),
        request: Some("CreateAgent"),
        response: "Agent",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "create_agent",
            title: "Create agent",
            description: "Create an agent definition with a system prompt, tools, and skills.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"},"description":{"type":"string"},"system_prompt":{"type":"string"},"tools":{"type":"array","items":{"type":"string"}},"skills":{"type":"array","items":{"type":"string"}},"max_turns":{"type":"integer","minimum":1,"maximum":16}},"required":["name","description","system_prompt","tools","skills"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_agent",
        summary: "Read one agent definition.",
        method: Some("GET"),
        path: Some("/api/agents/{name}"),
        request: None,
        response: "Agent",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_agent",
            title: "Get agent",
            description: "Fetch one agent definition by name.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_agent",
        summary: "Update an agent definition.",
        method: Some("PATCH"),
        path: Some("/api/agents/{name}"),
        request: Some("UpdateAgent"),
        response: "Agent",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_agent",
            title: "Update agent",
            description: "Update an agent's prompt, tools, skills, or turn budget.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"},"description":{"type":"string"},"system_prompt":{"type":"string"},"tools":{"type":"array","items":{"type":"string"}},"skills":{"type":"array","items":{"type":"string"}},"max_turns":{"type":"integer","minimum":1,"maximum":16}},"required":["name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_agent",
        summary: "Delete an unreferenced agent definition.",
        method: Some("DELETE"),
        path: Some("/api/agents/{name}"),
        request: None,
        response: "Agent",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_agent",
            title: "Delete agent",
            description: "Delete an agent that no trigger references.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_skills",
        summary: "List reusable skills.",
        method: Some("GET"),
        path: Some("/api/skills"),
        request: None,
        response: "SkillList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_skills",
            title: "List skills",
            description: "List skills, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "create_skill",
        summary: "Create a reusable skill.",
        method: Some("POST"),
        path: Some("/api/skills"),
        request: Some("CreateSkill"),
        response: "Skill",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "create_skill",
            title: "Create skill",
            description: "Create a skill with a description and Markdown body.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"},"description":{"type":"string"},"body":{"type":"string"}},"required":["name","description","body"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_skill",
        summary: "Read one skill.",
        method: Some("GET"),
        path: Some("/api/skills/{name}"),
        request: None,
        response: "Skill",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_skill",
            title: "Get skill",
            description: "Fetch one skill by name.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "read_skill_file",
        summary: "Read one file of a skill.",
        method: Some("GET"),
        path: Some("/api/skills/{name}/file"),
        request: None,
        response: "SkillFileContent",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "read_skill_file",
            title: "Read skill file",
            description: "Read one file of a skill by its path relative to the skill directory, such as SKILL.md or references/tools.md. Absolute paths and `..` are refused.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"},"path":{"type":"string","description":"Relative file path, e.g. SKILL.md."}},"required":["name","path"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_skill",
        summary: "Update a skill.",
        method: Some("PATCH"),
        path: Some("/api/skills/{name}"),
        request: Some("UpdateSkill"),
        response: "Skill",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_skill",
            title: "Update skill",
            description: "Update a skill's description or body.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"},"description":{"type":"string"},"body":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_skill",
        summary: "Delete an unreferenced skill.",
        method: Some("DELETE"),
        path: Some("/api/skills/{name}"),
        request: None,
        response: "Skill",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_skill",
            title: "Delete skill",
            description: "Delete a skill that no agent references.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_triggers",
        summary: "List event-to-agent triggers.",
        method: Some("GET"),
        path: Some("/api/triggers"),
        request: None,
        response: "TriggerList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_triggers",
            title: "List triggers",
            description: "List triggers in matching order.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "create_trigger",
        summary: "Create an event-to-agent trigger.",
        method: Some("POST"),
        path: Some("/api/triggers"),
        request: Some("CreateTrigger"),
        response: "Trigger",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "create_trigger",
            title: "Create trigger",
            description: "Map a provider event and action to an agent and prompt template.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"name":{"type":"string"},"agent":{"type":"string"},"provider":{"type":"string","enum":["forgejo","github"]},"event":{"type":"string","enum":["pull_request","issue","issue_comment","pull_request_comment","push"]},"actions":{"type":"array","items":{"type":"string"}},"repositories":{"type":"array","items":{"type":"string"}},"prompt":{"type":"string"},"enabled":{"type":"boolean"}},"required":["name","agent","provider","event","prompt"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_trigger",
        summary: "Read one trigger.",
        method: Some("GET"),
        path: Some("/api/triggers/{id}"),
        request: None,
        response: "Trigger",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_trigger",
            title: "Get trigger",
            description: "Fetch one trigger by UUID.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "update_trigger",
        summary: "Update a trigger.",
        method: Some("PATCH"),
        path: Some("/api/triggers/{id}"),
        request: Some("UpdateTrigger"),
        response: "Trigger",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "update_trigger",
            title: "Update trigger",
            description: "Update a trigger's event, agent, actions, repositories, prompt, or flag.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"},"name":{"type":"string"},"agent":{"type":"string"},"provider":{"type":"string","enum":["forgejo","github"]},"event":{"type":"string","enum":["pull_request","issue","issue_comment","pull_request_comment","push"]},"actions":{"type":"array","items":{"type":"string"}},"repositories":{"type":"array","items":{"type":"string"}},"prompt":{"type":"string"},"enabled":{"type":"boolean"}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_trigger",
        summary: "Delete a trigger.",
        method: Some("DELETE"),
        path: Some("/api/triggers/{id}"),
        request: None,
        response: "Trigger",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_trigger",
            title: "Delete trigger",
            description: "Delete one trigger by UUID.",
            read_only: false,
            destructive: true,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_runs",
        summary: "List event-agent runs.",
        method: Some("GET"),
        path: Some("/api/runs"),
        request: None,
        response: "RunList",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_runs",
            title: "List runs",
            description: "List runs, newest first.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_run",
        summary: "Read one event-agent run.",
        method: Some("GET"),
        path: Some("/api/runs/{id}"),
        request: None,
        response: "Run",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_run",
            title: "Get run",
            description: "Fetch one run with its status, logs, and output.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "open_workspace",
        summary: "Open the editable checkout for a thread's project.",
        method: Some("POST"),
        path: Some("/api/workspaces"),
        request: Some("OpenWorkspace"),
        response: "CodeWorkspace",
        success_statuses: &[201],
        mcp: Some(McpTool {
            name: "open_workspace",
            title: "Open workspace",
            description: "Open an editable checkout of the thread's project repository. Idempotent while the workspace is open. Use the returned id with the other workspace tools.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"thread_id":{"type":"string","description":"Conversation thread UUID."}},"required":["thread_id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "close_workspace",
        summary: "Close a workspace and remove its checkout.",
        method: Some("DELETE"),
        path: Some("/api/workspaces/{id}"),
        request: None,
        response: "CodeWorkspace",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "close_workspace",
            title: "Close workspace",
            description: "Close a workspace and remove its checkout. Closing an already closed workspace succeeds.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"CodeWorkspace UUID."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "list_workspace_files",
        summary: "List files in a workspace checkout.",
        method: Some("GET"),
        path: Some("/api/workspaces/{id}/files"),
        request: None,
        response: "CodeWorkspaceListing",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "list_workspace_files",
            title: "List workspace files",
            description: "List files and directories under a path in the workspace checkout. The path is relative to the checkout root and defaults to the root.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"},"path":{"type":"string","description":"Relative directory path; defaults to the root."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "read_workspace_file",
        summary: "Read a UTF-8 text file from a workspace.",
        method: Some("GET"),
        path: Some("/api/workspaces/{id}/file"),
        request: None,
        response: "CodeWorkspaceFile",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "read_workspace_file",
            title: "Read workspace file",
            description: "Read a text file from the workspace checkout. Binary, oversized, and out-of-checkout paths are refused.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"},"path":{"type":"string","description":"Relative file path."}},"required":["id","path"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "write_workspace_file",
        summary: "Write a text file into a workspace.",
        method: Some("PUT"),
        path: Some("/api/workspaces/{id}/file"),
        request: Some("WriteWorkspaceFile"),
        response: "CodeWorkspaceWriteResult",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "write_workspace_file",
            title: "Write workspace file",
            description: "Write a text file into the workspace checkout, creating parent directories. Refuses paths outside the checkout, .git, symlinks, and oversized content.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"},"path":{"type":"string"},"content":{"type":"string"}},"required":["id","path","content"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "delete_workspace_file",
        summary: "Delete a file or empty directory from a workspace.",
        method: Some("DELETE"),
        path: Some("/api/workspaces/{id}/file"),
        request: None,
        response: "CodeWorkspaceDeletion",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "delete_workspace_file",
            title: "Delete workspace file",
            description: "Delete a file or empty directory from the workspace checkout.",
            read_only: false,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"},"path":{"type":"string"}},"required":["id","path"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "get_workspace_diff",
        summary: "Show the workspace changes against its base commit.",
        method: Some("GET"),
        path: Some("/api/workspaces/{id}/diff"),
        request: None,
        response: "RepoDiff",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "get_workspace_diff",
            title: "Workspace diff",
            description: "Show modified and untracked paths and a capped unified diff for the workspace checkout. Does not commit or discard anything.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "run_workspace_check",
        summary: "Run one bounded check in a workspace.",
        method: Some("POST"),
        path: Some("/api/workspaces/{id}/checks"),
        request: Some("RunWorkspaceCheck"),
        response: "CheckResult",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "run_workspace_check",
            title: "Run workspace check",
            description: "Run one of fmt, clippy, or test in the workspace checkout. Returns the exit code and a capped output tail; build output goes outside the checkout.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"},"check":{"type":"string","enum":["fmt","clippy","test"]}},"required":["id","check"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "publish_workspace",
        summary: "Publish the workspace as a pull request.",
        method: Some("POST"),
        path: Some("/api/workspaces/{id}/publish"),
        request: Some("PublishWorkspace"),
        response: "PublishedWorkspace",
        success_statuses: &[200],
        mcp: Some(McpTool {
            name: "publish_workspace",
            title: "Publish workspace",
            description: "Commit the workspace, push a workbench/ branch, and open or reuse a pull request against main. Never pushes main and never deploys.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string"},"title":{"type":"string"},"body":{"type":"string","description":"Optional pull request body."}},"required":["id","title"],"additionalProperties":false}"#,
        }),
    },
    Operation {
        id: "wait_for_attempt",
        summary: "Wait for an attempt to finish.",
        method: None,
        path: None,
        request: None,
        response: "Attempt",
        success_statuses: &[],
        mcp: Some(McpTool {
            name: "wait_for_attempt",
            title: "Wait for attempt",
            description: "Wait for an attempt to finish. Returns its latest state when it reaches a terminal stage or the timeout elapses; a timeout is not an error.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"id":{"type":"string","description":"Attempt UUID returned by submit_attempt."},"timeout_ms":{"type":"integer","minimum":0,"maximum":300000,"description":"Maximum wait in milliseconds; defaults to 60000."}},"required":["id"],"additionalProperties":false}"#,
        }),
    },
    with_mcp(http_operation(
        "list_personas", "List or search personas in an org.", "GET",
        "/api/orgs/{org_id}/personas", None, "PersonaList", &[200],
    ), McpTool {
            name: "search_personas",
            title: "Search personas",
            description: "Search the persona library of the organization that owns the supplied project, by name or role. Archived personas are excluded unless explicitly requested.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","format":"uuid"},"query":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":50},"include_archived":{"type":"boolean"}},"required":["project_id"],"additionalProperties":false}"#,
        },
    ),
    http_operation(
        "create_persona", "Create an org persona.", "POST",
        "/api/orgs/{org_id}/personas", Some("PersonaContent"), "Persona", &[201],
    ),
    http_operation(
        "get_persona", "Read an org persona.", "GET",
        "/api/orgs/{org_id}/personas/{id}", None, "Persona", &[200],
    ),
    http_operation(
        "update_persona", "Update an org persona at its current version.", "PATCH",
        "/api/orgs/{org_id}/personas/{id}", Some("UpdatePersona"), "Persona", &[200],
    ),
    http_operation(
        "archive_persona", "Archive an unused org persona.", "DELETE",
        "/api/orgs/{org_id}/personas/{id}", None, "Persona", &[200],
    ),
    http_operation(
        "get_persona_version", "Read an immutable persona version.", "GET",
        "/api/orgs/{org_id}/personas/{id}/versions/{version}", None, "PersonaVersion", &[200],
    ),
    http_operation(
        "get_roster", "Read a project's persona roster.", "GET",
        "/api/projects/{id}/roster", None, "RosterList", &[200],
    ),
    http_operation(
        "attach_persona", "Attach or re-pin an org persona.", "POST",
        "/api/projects/{id}/roster", Some("AttachPersona"), "RosterEntry", &[200, 201],
    ),
    http_operation(
        "detach_persona", "Detach a persona with no live references.", "DELETE",
        "/api/projects/{id}/roster/{persona_id}", None, "Deleted", &[200],
    ),
    http_operation(
        "list_stories", "List a project's live user stories.", "GET",
        "/api/projects/{id}/stories", None, "UserStoryList", &[200],
    ),
    http_operation(
        "create_story", "Create a project user story.", "POST",
        "/api/projects/{id}/stories", Some("UserStoryContent"), "UserStory", &[201],
    ),
    http_operation(
        "update_story", "Patch a project user story.", "PATCH",
        "/api/projects/{id}/stories/{story_id}", Some("UserStoryPatch"), "UserStory", &[200],
    ),
    http_operation(
        "archive_story", "Archive a project user story.", "DELETE",
        "/api/projects/{id}/stories/{story_id}", None, "Deleted", &[200],
    ),
    http_operation(
        "list_jobs", "List a project's live jobs.", "GET",
        "/api/projects/{id}/jobs", None, "JobList", &[200],
    ),
    http_operation(
        "create_job", "Create a project job.", "POST",
        "/api/projects/{id}/jobs", Some("JobContent"), "Job", &[201],
    ),
    http_operation(
        "update_job", "Patch a project job.", "PATCH",
        "/api/projects/{id}/jobs/{job_id}", Some("JobPatch"), "Job", &[200],
    ),
    http_operation(
        "archive_job", "Archive a project job.", "DELETE",
        "/api/projects/{id}/jobs/{job_id}", None, "Deleted", &[200],
    ),
    with_mcp(http_operation(
        "get_discovery", "Read a project's working set and revision summaries.", "GET",
        "/api/projects/{id}/discovery", None, "DiscoveryView", &[200],
    ), McpTool {
            name: "get_discovery",
            title: "Get discovery",
            description: "Read a project's roster, stories, jobs, digest, and revision summaries.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","format":"uuid"}},"required":["project_id"],"additionalProperties":false}"#,
        },
    ),
    http_operation(
        "list_discovery_revisions", "List immutable discovery revisions.", "GET",
        "/api/projects/{id}/discovery/revisions", None, "DiscoveryRevisionList", &[200],
    ),
    http_operation(
        "get_discovery_revision", "Read one immutable discovery revision.", "GET",
        "/api/projects/{id}/discovery/revisions/{counter}", None, "DiscoveryRevision", &[200],
    ),
    http_operation(
        "approve_discovery_revision", "Approve the current discovery working set.", "POST",
        "/api/projects/{id}/discovery/revisions", None, "DiscoveryRevision", &[200, 201],
    ),
    with_mcp(http_operation(
        "get_decision_inbox", "Read open decisions and changes since the caller last saw them.", "GET",
        "/api/orgs/{org_id}/decision-inbox", None, "DecisionInbox", &[200],
    ), McpTool {
        name: "get_decision_inbox",
        title: "Get decision inbox",
        description: "Read open decisions and changes since the caller last saw them. This read does not mark decisions seen for a member.",
        read_only: true,
        destructive: false,
        idempotent: true,
        input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"}},"required":["org_id"],"additionalProperties":false}"#,
    }),
    http_operation(
        "get_workflow_policy", "Read an organization's workflow gate policy.", "GET",
        "/api/orgs/{org_id}/workflow-policy", None, "WorkflowPolicy", &[200],
    ),
    http_operation(
        "update_workflow_policy", "Update an organization's workflow gate policy.", "PATCH",
        "/api/orgs/{org_id}/workflow-policy", Some("WorkflowPolicyPatch"), "WorkflowPolicy", &[200],
    ),
    with_mcp(http_operation(
        "get_workflow_gates", "Read effective workflow gates for a project.", "GET",
        "/api/projects/{id}/workflow-gates", None, "WorkflowSettings", &[200],
    ), McpTool {
        name: "get_workflow_gates",
        title: "Get workflow gates",
        description: "Read the organization policy, project overrides, locks, and effective settings for a project you can access.",
        read_only: true,
        destructive: false,
        idempotent: true,
        input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","format":"uuid"}},"required":["project_id"],"additionalProperties":false}"#,
    }),
    http_operation(
        "update_project_workflow_gates", "Update project workflow gate overrides.", "PATCH",
        "/api/projects/{id}/workflow-gates", Some("ProjectWorkflowGatePatch"), "WorkflowSettings", &[200],
    ),
    with_mcp(http_operation(
        "get_decision_history", "Read an organization's decision and append-only answer history.", "GET",
        "/api/orgs/{org_id}/decisions/{decision_id}/history", None, "DecisionHistory", &[200],
    ), McpTool {
        name: "get_decision_history",
        title: "Get decision history",
        description: "Read one decision and its append-only answer history from an organization you belong to.",
        read_only: true,
        destructive: false,
        idempotent: true,
        input_schema: r#"{"type":"object","properties":{"org_id":{"type":"string","format":"uuid"},"decision_id":{"type":"string","format":"uuid"}},"required":["org_id","decision_id"],"additionalProperties":false}"#,
    }),
    http_operation(
        "answer_decision", "Record a member answer for one open decision.", "POST",
        "/api/orgs/{org_id}/decisions/{decision_id}/answer", Some("AnswerDecision"), "DecisionAnswerResult", &[200],
    ),
    http_operation(
        "answer_decisions", "Atomically approve or acknowledge a homogeneous batch of up to 50 decisions.", "POST",
        "/api/orgs/{org_id}/decision-answers", Some("AnswerDecisions"), "DecisionAnswerEventList", &[200],
    ),
    with_mcp(http_operation(
        "write_discovery_batch", "Apply an ordered discovery batch atomically.", "POST",
        "/api/projects/{id}/discovery/operations", Some("DiscoveryBatch"), "DiscoveryBatchResult", &[200],
    ), McpTool {
            name: "write_discovery",
            title: "Write discovery",
            description: "Apply an ordered batch of discovery changes atomically to a project.",
            read_only: false,
            destructive: false,
            idempotent: false,
            input_schema: r#"{"type":"object","properties":{"project_id":{"type":"string","format":"uuid"},"operations":{"type":"array","items":{"type":"object","properties":{"type":{"type":"string","enum":["create_persona","update_persona","archive_persona","attach_persona","detach_persona","create_story","update_story","archive_story","create_job","update_job","archive_job"]},"arguments":{"type":"object"}},"required":["type","arguments"],"additionalProperties":false}}},"required":["project_id","operations"],"additionalProperties":false}"#,
        },
    ),
    http_operation("list_customer_contacts", "List project customer contacts.", "GET", "/api/projects/{id}/customer-contacts", None, "CustomerContactList", &[200]),
    http_operation("create_customer_contact", "Create a project customer contact.", "POST", "/api/projects/{id}/customer-contacts", Some("CustomerContactInput"), "CustomerContact", &[201]),
    http_operation("update_customer_contact", "Update a project customer contact.", "PATCH", "/api/projects/{id}/customer-contacts/{contact_id}", Some("CustomerContactInput"), "CustomerContact", &[200]),
    http_operation("list_customer_sheets", "List project customer sheets without link credentials.", "GET", "/api/projects/{id}/customer-sheets", None, "CustomerSheetList", &[200]),
    http_operation("create_customer_sheet", "Create a customer sheet and issue its one-time link.", "POST", "/api/projects/{id}/customer-sheets", Some("CustomerSheetInput"), "CreatedCustomerSheet", &[201]),
    with_mcp(http_operation("read_customer_sheet", "Read customer sheet metadata without its link token.", "GET", "/api/projects/{id}/customer-sheets/{sheet_id}", None, "CustomerSheet", &[200]), McpTool { name:"read_customer_sheet", title:"Read customer sheet", description:"Read customer sheet metadata and captured decisions without exposing its link token.", read_only:true, destructive:false, idempotent:true, input_schema:r#"{"type":"object","properties":{"project_id":{"type":"string","format":"uuid"},"sheet_id":{"type":"string","format":"uuid"}},"required":["project_id","sheet_id"],"additionalProperties":false}"# }),
    http_operation("replace_customer_sheet_link", "Replace a customer sheet link.", "POST", "/api/projects/{id}/customer-sheets/{sheet_id}/link", None, "CustomerSheetLink", &[200]),
    http_operation("revoke_customer_sheet_link", "Revoke a customer sheet link.", "POST", "/api/projects/{id}/customer-sheets/{sheet_id}/revoke", None, "Deleted", &[200]),
    http_operation("get_customer_intake_profile", "Read the project customer intake profile.", "GET", "/api/projects/{id}/customer-intake/profile", None, "CustomerIntakeProfile", &[200]),
    http_operation("set_customer_intake_profile", "Set the project customer intake profile.", "PUT", "/api/projects/{id}/customer-intake/profile", Some("CustomerIntakeProfileInput"), "CustomerIntakeProfile", &[200]),
    http_operation("list_customer_intakes", "List project customer intake summaries without uploaded data.", "GET", "/api/projects/{id}/customer-intakes", None, "CustomerIntakeResultList", &[200]),
    with_mcp(http_operation("get_customer_intake", "Read a customer intake summary.", "GET", "/api/projects/{id}/customer-intakes/{intake_id}", None, "CustomerIntakeResult", &[200]), McpTool { name:"get_customer_intake", title:"Read customer intake", description:"Read the bounded summary of a customer CSV intake. File bytes and cell values are never returned.", read_only:true, destructive:false, idempotent:true, input_schema:r#"{"type":"object","properties":{"project_id":{"type":"string","format":"uuid"},"intake_id":{"type":"string","format":"uuid"}},"required":["project_id","intake_id"],"additionalProperties":false}"# }),
    http_operation("read_public_customer_sheet", "Read a customer sheet through its link.", "GET", "/customer/sheets/{token}", None, "CustomerSheet", &[200]),
    http_operation("answer_public_customer_decision", "Answer a decision on a customer sheet.", "POST", "/customer/sheets/{token}/decisions/{decision_id}/answer", Some("CustomerAnswer"), "CustomerSheet", &[200]),
    http_operation("submit_public_customer_intake", "Submit CSV intake through a customer link.", "POST", "/customer/sheets/{token}/intake", None, "CustomerIntakeResult", &[200]),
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
    if path.starts_with("/api/workers/v1") {
        "workers"
    } else if path.starts_with("/api/attempts") {
        "attempts"
    } else if path.starts_with("/api/deliveries") {
        "deliveries"
    } else if path.starts_with("/api/orgs")
        || path.starts_with("/api/invites")
        || path.starts_with("/api/tokens")
    {
        "orgs"
    } else if path.starts_with("/api/agents") {
        "agents"
    } else if path.starts_with("/api/skills") {
        "skills"
    } else if path.starts_with("/api/triggers") {
        "triggers"
    } else if path.starts_with("/api/runs") {
        "runs"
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
    let path = operation.path.expect("HTTP operations have a path");
    let mut parameters: Vec<Value> = paths(path)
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
    if operation.id == "worker_get_artifact" {
        parameters.extend([
            json!({"name":"attempt_id","in":"query","required":true,"schema":{"type":"string","format":"uuid"}}),
            json!({"name":"fencing_value","in":"query","required":true,"schema":{"type":"integer","minimum":1}}),
        ]);
    }

    let mut responses = Map::new();
    for status in operation.success_statuses {
        let is_customer_page = operation.id.starts_with("read_public_customer_")
            || operation.id.starts_with("answer_public_customer_")
            || operation.id.starts_with("submit_public_customer_");
        let content = if is_customer_page {
            json!({ "text/html": { "schema": { "type": "string" } } })
        } else {
            json!({ "application/json": { "schema": response_schema(operation.response) } })
        };
        let headers = if is_customer_page {
            json!({ "Referrer-Policy": { "schema": { "type": "string", "const": "no-referrer" } } })
        } else {
            json!({})
        };
        responses.insert(
            status.to_string(),
            json!({
                "description": "Successful response.",
                "headers": headers,
                "content": content,
            }),
        );
    }
    if operation
        .path
        .is_some_and(|path| path.starts_with("/customer/sheets/"))
    {
        responses.insert("429".into(), json!({
            "description": "Customer link request limit exceeded.",
            "headers": {"Retry-After": {"required": true, "schema": {"type": "integer", "minimum": 1}}},
            "content": {"application/json": {"schema": response_schema("Error")}}
        }));
    }
    responses.insert(
        "default".into(),
        json!({
            "description": "Error response.",
            "content": {
                "application/json": {
                    "schema": response_schema(if operation.id == "answer_decisions" {
                        "DecisionBulkError"
                    } else {
                        "Error"
                    }),
                }
            }
        }),
    );

    let mut object = json!({
        "operationId": operation.id,
        "summary": operation.summary,
        "tags": [tag(path)],
        "parameters": parameters,
        "responses": Value::Object(responses),
    });

    if operation.id == "submit_public_customer_intake" {
        object["requestBody"] = json!({
            "required": true,
            "content": { "text/csv": { "schema": { "type": "string", "format": "binary", "maxLength": 2097152 } } }
        });
    } else if operation.id == "answer_public_customer_decision" {
        object["requestBody"] = json!({
            "required": true,
            "content": {
                "application/json": { "schema": response_schema("CustomerAnswer") },
                "application/x-www-form-urlencoded": { "schema": response_schema("CustomerAnswer") }
            }
        });
    } else if operation.id == "worker_put_artifact" {
        object["requestBody"] = json!({
            "required": true,
            "content": { "application/gzip": { "schema": { "type": "string", "format": "binary" } } }
        });
        let parameters = object["parameters"]
            .as_array_mut()
            .expect("parameters array");
        for (name, description) in [
            (
                "x-workbench-attempt-id",
                "Attempt associated with the current lease.",
            ),
            ("x-workbench-fencing-value", "Current lease fencing value."),
            (
                "x-workbench-sha256",
                "Lowercase SHA-256 digest of the compressed request body.",
            ),
        ] {
            parameters.push(json!({"name":name,"in":"header","required":true,"description":description,"schema":{"type":"string"}}));
        }
    } else if let Some(request) = operation.request {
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
        let (Some(method), Some(path)) = (operation.method, operation.path) else {
            continue;
        };
        let entry = document_paths
            .entry(path.to_string())
            .or_insert_with(|| json!({}));
        entry[method.to_ascii_lowercase()] = operation_object(operation);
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

/// MCP `tools/list` payload derived from [`OPERATIONS`]. Every tool carries a
/// self-contained output schema and the catalog carries caching hints.
pub fn mcp_tools() -> Value {
    mcp_tools_from(OPERATIONS)
}

fn mcp_tools_from(operations: &[Operation]) -> Value {
    let mut names = HashSet::new();
    let tools: Vec<Value> = operations
        .iter()
        .filter_map(|operation| {
            let mcp = operation.mcp.as_ref()?;
            if !names.insert(mcp.name) {
                return None;
            }
            Some(json!({
                "name": mcp.name,
                "title": mcp.title,
                "description": mcp.description,
                "annotations": {
                    "readOnlyHint": mcp.read_only,
                    "destructiveHint": mcp.destructive,
                    "idempotentHint": mcp.idempotent,
                    "openWorldHint": false,
                },
                "inputSchema": schema(mcp.input_schema),
                "outputSchema": inline_schema(operation.response),
            }))
        })
        .collect();
    json!({ "tools": tools, "ttlMs": 300_000, "cacheScope": "public" })
}

/// One component schema by name, without the surrounding document.
pub fn component_schema(name: &str) -> Option<Value> {
    component_schemas().get(name).cloned()
}

/// A response schema with every `#/components/schemas/*` reference rewritten to
/// a local `$defs` entry, so it is valid as a tool `outputSchema`.
pub fn inline_schema(name: &str) -> Value {
    let schemas = component_schemas();
    let schemas = schemas
        .as_object()
        .expect("component schemas are a JSON object");
    let root = schemas
        .get(name)
        .cloned()
        .unwrap_or_else(|| json!({ "type": "object" }));
    let mut defs = Map::new();
    let mut stack = Vec::new();
    let mut inlined = inline_refs(root, schemas, &mut defs, &mut stack)
        .expect("registry response schemas are acyclic");
    if !defs.is_empty() {
        if let Value::Object(object) = &mut inlined {
            object.insert("$defs".into(), Value::Object(defs));
        }
    }
    inlined
}

fn inline_refs(
    value: Value,
    schemas: &Map<String, Value>,
    defs: &mut Map<String, Value>,
    stack: &mut Vec<String>,
) -> std::result::Result<Value, String> {
    match value {
        Value::Object(mut object) => {
            if let Some(Value::String(reference)) = object.get("$ref").cloned() {
                if let Some(name) = reference.strip_prefix("#/components/schemas/") {
                    let name = name.to_string();
                    if stack.contains(&name) {
                        return Err(format!("cyclic schema reference: {name}"));
                    }
                    if !defs.contains_key(&name) {
                        let target = schemas
                            .get(&name)
                            .cloned()
                            .ok_or_else(|| format!("missing component schema: {name}"))?;
                        stack.push(name.clone());
                        let resolved = inline_refs(target, schemas, defs, stack)?;
                        stack.pop();
                        defs.insert(name.clone(), resolved);
                    }
                    object.insert("$ref".into(), Value::String(format!("#/$defs/{name}")));
                } else if !reference.starts_with('#') {
                    return Err(format!("external $ref is not allowed: {reference}"));
                }
            }
            for value in object.values_mut() {
                *value = inline_refs(std::mem::take(value), schemas, defs, stack)?;
            }
            Ok(Value::Object(object))
        }
        Value::Array(items) => items
            .into_iter()
            .map(|item| inline_refs(item, schemas, defs, stack))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map(Value::Array),
        other => Ok(other),
    }
}

fn component_schemas() -> Value {
    let mut schemas = json!({
        "Error": {
            "type": "object",
            "required": ["error"],
            "properties": {
                "error": { "type": "string" }
            }
        },
        "DecisionInbox": { "type":"object", "required":["groups","answered_since_last_look"], "properties":{"groups":{"type":"array","items":{"$ref":"#/components/schemas/DecisionInboxGroup"}},"answered_since_last_look":{"type":"array","items":{"$ref":"#/components/schemas/AnsweredSinceLastLook"}}} },
        "DecisionBulkFailure": { "type":"object", "required":["id","reason"], "properties":{"id":{"type":"string","format":"uuid"},"reason":{"type":"string"}} },
        "DecisionBulkError": { "type":"object", "required":["error"], "properties":{"error":{"type":"string"},"failures":{"type":"array","items":{"$ref":"#/components/schemas/DecisionBulkFailure"}}} },
        "AnsweredSinceLastLook": { "type":"object", "required":["id","project_id","project_slug","project_name","question","kind","answered_by","answered_at"], "properties":{"id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"project_slug":{"type":"string"},"project_name":{"type":"string"},"question":{"type":"string"},"kind":{"type":"string"},"answered_by":{"type":"string"},"answered_at":{"type":"string","format":"date-time"}} },
        "DecisionInboxGroup": { "type":"object", "required":["blocking","kind","decisions"], "properties":{"blocking":{"type":"string","enum":["blocks-work","blocks-release","informational"]},"kind":{"type":"string","enum":["direction","wording-drift","default-applied","spec-mismatch","spec-conflict"]},"decisions":{"type":"array","items":{"$ref":"#/components/schemas/DecisionInboxItem"}}} },
        "DecisionGate": { "type":"object", "required":["name","attempt_id","attempt_stage"], "properties":{"name":{"type":"string","enum":["spec","preview","operator-review","promote"]},"attempt_id":{"type":"string","format":"uuid"},"attempt_stage":{"type":["string","null"],"enum":["queued","specifying","generating","building","deploying","awaiting_spec","awaiting_preview","awaiting_operator_review","awaiting_promote","deployed","failed",null]}} },
        "DecisionInboxItem": { "type":"object", "required":["id","project_id","project_slug","project_name","question","kind","blocking","audience","gate","options","default_applied","answer_state","evidence","source_attempt_ids","affected_work_item_ids","created_at","updated_at","changed"], "properties":{"id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"project_slug":{"type":"string"},"project_name":{"type":"string"},"question":{"type":"string"},"kind":{"type":"string"},"blocking":{"type":"string"},"audience":{"type":"string"},"gate":{"anyOf":[{"$ref":"#/components/schemas/DecisionGate"},{"type":"null"}]},"options":{"type":"array","items":{"type":"object"}},"default_applied":{"type":["string","null"]},"answer_state":{"type":"string","enum":["open","answered"]},"evidence":{"type":"array","items":{"type":"object"}},"source_attempt_ids":{"type":"array","items":{"type":"string","format":"uuid"}},"affected_work_item_ids":{"type":"array","items":{"type":"string","format":"uuid"}},"created_at":{"type":"string","format":"date-time"},"updated_at":{"type":"string","format":"date-time"},"changed":{"type":"boolean"}} },
        "DecisionEvidenceDetail": { "type":"object", "required":["attempt_id","evidence","created_at"], "properties":{"attempt_id":{"type":"string","format":"uuid"},"evidence":{"type":"object"},"created_at":{"type":"string","format":"date-time"}} },
        "DecisionAffectedWorkItem": { "type":"object", "required":["id","title"], "properties":{"id":{"type":"string","format":"uuid"},"title":{"type":"string"}} },
        "DecisionDetail": { "type":"object", "required":["id","project_id","project_slug","project_name","title","question","kind","evidence","options","default_applied","blocking","audience","gate","answer_state","answer","answered_by","answered_at","dedupe_key","previous_decision_id","affected_work_items","created_at","updated_at"], "properties":{"id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"project_slug":{"type":"string"},"project_name":{"type":"string"},"title":{"type":"string"},"question":{"type":"string"},"kind":{"type":"string"},"evidence":{"type":"array","items":{"$ref":"#/components/schemas/DecisionEvidenceDetail"}},"options":{"type":"array","items":{"type":"object"}},"default_applied":{"type":["string","null"]},"blocking":{"type":"string"},"audience":{"type":"string"},"gate":{"anyOf":[{"$ref":"#/components/schemas/DecisionGate"},{"type":"null"}]},"answer_state":{"type":"string","enum":["open","answered"]},"answer":{"type":["string","null"]},"answered_by":{"type":["string","null"]},"answered_at":{"type":["string","null"],"format":"date-time"},"dedupe_key":{"type":"string"},"previous_decision_id":{"type":["string","null"],"format":"uuid"},"affected_work_items":{"type":"array","items":{"$ref":"#/components/schemas/DecisionAffectedWorkItem"}},"created_at":{"type":"string","format":"date-time"},"updated_at":{"type":"string","format":"date-time"}} },
        "BoardItemReference": { "type":"object", "required":["type","id"], "properties":{"type":{"const":"board_item"},"id":{"type":"string","format":"uuid"}}, "additionalProperties":false },
        "DiscoveryEntityReference": { "type":"object", "required":["type","kind","id"], "properties":{"type":{"const":"discovery_entity"},"kind":{"type":"string","enum":["persona","story","job"]},"id":{"type":"string","format":"uuid"}}, "additionalProperties":false },
        "NoActionReference": { "type":"object", "required":["type"], "properties":{"type":{"const":"no_action"}}, "additionalProperties":false },
        "DecisionProducedReference": { "oneOf":[{"$ref":"#/components/schemas/BoardItemReference"},{"$ref":"#/components/schemas/DiscoveryEntityReference"},{"$ref":"#/components/schemas/NoActionReference"}], "discriminator":{"propertyName":"type","mapping":{"board_item":"#/components/schemas/BoardItemReference","discovery_entity":"#/components/schemas/DiscoveryEntityReference","no_action":"#/components/schemas/NoActionReference"}} },
        "DecisionWorkItemDraft": { "type":"object", "required":["title","description"], "properties":{"title":{"type":"string","minLength":1},"description":{"type":"string"}}, "additionalProperties":false },
        "DecisionAnswerSupersedes": { "type":"object", "required":["event_id","produced"], "properties":{"event_id":{"type":"string","format":"uuid"},"produced":{"type":"array","items":{"$ref":"#/components/schemas/DecisionProducedReference"}}},"additionalProperties":false },
        "DecisionAnswerEvent": { "type":"object", "required":["id","org_id","project_id","decision_id","subject","answer","action","normalized_input","produced","supersedes","created_at"], "properties":{"id":{"type":"string","format":"uuid"},"org_id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"decision_id":{"type":"string","format":"uuid"},"subject":{"type":"string"},"answer":{"type":"string"},"action":{"type":"string","enum":["spec_change","code_fix","clarification","discovery_batch","none"]},"normalized_input":{},"produced":{"type":"array","items":{"$ref":"#/components/schemas/DecisionProducedReference"}},"supersedes":{"anyOf":[{"$ref":"#/components/schemas/DecisionAnswerSupersedes"},{"type":"null"}]},"created_at":{"type":"string","format":"date-time"}} },
        "DecisionAnswerEventList": { "type":"array", "items":{"$ref":"#/components/schemas/DecisionAnswerEvent"} },
        "DecisionAnswerResult": { "type":"object", "required":["id","org_id","project_id","decision_id","subject","answer","action","normalized_input","produced","supersedes","created_at","attempt"], "properties":{"id":{"type":"string","format":"uuid"},"org_id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"decision_id":{"type":"string","format":"uuid"},"subject":{"type":"string"},"answer":{"type":"string"},"action":{"type":"string","enum":["spec_change","code_fix","clarification","discovery_batch","none"]},"normalized_input":{},"produced":{"type":"array","items":{"$ref":"#/components/schemas/DecisionProducedReference"}},"supersedes":{"anyOf":[{"$ref":"#/components/schemas/DecisionAnswerSupersedes"},{"type":"null"}]},"created_at":{"type":"string","format":"date-time"},"attempt":{"anyOf":[{"$ref":"#/components/schemas/Attempt"},{"type":"null"}]}} },
        "DecisionHistory": { "type":"object", "required":["decision","events"], "properties":{"decision":{"$ref":"#/components/schemas/DecisionDetail"},"events":{"$ref":"#/components/schemas/DecisionAnswerEventList"}} },
        "AnswerDecision": { "type":"object", "required":["answer"], "additionalProperties":false, "properties":{"answer":{"type":"string","minLength":1,"maxLength":4000},"action":{"type":["string","null"],"enum":["spec_change","code_fix","discovery_batch","none",null]},"work_items":{"type":"array","maxItems":50,"items":{"$ref":"#/components/schemas/DecisionWorkItemDraft"}},"operations":{"type":"array","maxItems":50,"items":{"$ref":"#/components/schemas/DiscoveryBatchOperation"}}} },
        "GateSetting": { "type":"object", "required":["enabled","locked"], "additionalProperties":false, "properties":{"enabled":{"type":"boolean"},"locked":{"type":"boolean"}} },
        "WorkflowPolicy": { "type":"object", "required":["org_id","spec","preview","operator-review","promote"], "properties":{"org_id":{"type":"string","format":"uuid"},"spec":{"$ref":"#/components/schemas/GateSetting"},"preview":{"$ref":"#/components/schemas/GateSetting"},"operator-review":{"$ref":"#/components/schemas/GateSetting"},"promote":{"$ref":"#/components/schemas/GateSetting"}} },
        "WorkflowPolicyPatch": { "type":"object", "additionalProperties":false, "properties":{"spec":{"$ref":"#/components/schemas/GateSetting"},"preview":{"$ref":"#/components/schemas/GateSetting"},"operator-review":{"$ref":"#/components/schemas/GateSetting"},"promote":{"$ref":"#/components/schemas/GateSetting"}} },
        "EffectiveGateSetting": { "type":"object", "required":["org_enabled","locked","project_override","enabled"], "properties":{"org_enabled":{"type":"boolean"},"locked":{"type":"boolean"},"project_override":{"type":["boolean","null"]},"enabled":{"type":"boolean"}} },
        "WorkflowSettings": { "type":"object", "required":["project_id","spec","preview","operator-review","promote"], "properties":{"project_id":{"type":"string","format":"uuid"},"spec":{"$ref":"#/components/schemas/EffectiveGateSetting"},"preview":{"$ref":"#/components/schemas/EffectiveGateSetting"},"operator-review":{"$ref":"#/components/schemas/EffectiveGateSetting"},"promote":{"$ref":"#/components/schemas/EffectiveGateSetting"}} },
        "ProjectWorkflowGatePatch": { "type":"object", "additionalProperties":false, "properties":{"spec":{"type":["boolean","null"]},"preview":{"type":["boolean","null"]},"operator-review":{"type":["boolean","null"]},"promote":{"type":["boolean","null"]}} },
        "AnswerDecisions": { "type":"object", "required":["decision_ids","kind"], "additionalProperties":false, "properties":{"decision_ids":{"type":"array","minItems":1,"maxItems":50,"uniqueItems":true,"items":{"type":"string","format":"uuid"}},"kind":{"type":"string","enum":["wording-drift","default-applied"]}} },
        "Org": { "type": "object", "required": ["id", "slug", "name", "created_by", "created_at", "updated_at", "deleted_at"], "properties": { "id": {"type":"string","format":"uuid"}, "slug":{"type":"string"}, "name":{"type":"string"}, "created_by":{"type":"string"}, "created_at":{"type":"string","format":"date-time"}, "updated_at":{"type":"string","format":"date-time"}, "deleted_at":{"type":["string","null"],"format":"date-time"} } },
        "OrgListItem": { "type":"object", "required":["id","slug","name","created_by","created_at","updated_at","deleted_at","role"], "properties":{"id":{"type":"string","format":"uuid"},"slug":{"type":"string"},"name":{"type":"string"},"created_by":{"type":"string"},"created_at":{"type":"string","format":"date-time"},"updated_at":{"type":"string","format":"date-time"},"deleted_at":{"type":["string","null"],"format":"date-time"},"role":{"type":"string","enum":["owner","admin","member"]}} },
        "OrgList": { "type":"array", "items":{"$ref":"#/components/schemas/OrgListItem"} },
        "Membership": { "type":"object", "required":["org_id","subject","username","role","created_at"], "properties":{"org_id":{"type":"string","format":"uuid"},"subject":{"type":"string"},"username":{"type":"string"},"role":{"type":"string","enum":["owner","admin","member"]},"created_at":{"type":"string","format":"date-time"}} },
        "MembershipList": { "type":"array", "items":{"$ref":"#/components/schemas/Membership"} },
        "Invite": { "type":"object", "required":["id","org_id","role","created_by","created_at","expires_at","redeemed_by","redeemed_at","revoked_at"], "properties":{"id":{"type":"string","format":"uuid"},"org_id":{"type":"string","format":"uuid"},"role":{"type":"string","enum":["admin","member"]},"created_by":{"type":"string"},"created_at":{"type":"string","format":"date-time"},"expires_at":{"type":"string","format":"date-time"},"redeemed_by":{"type":["string","null"]},"redeemed_at":{"type":["string","null"],"format":"date-time"},"revoked_at":{"type":["string","null"],"format":"date-time"}} },
        "CreatedInvite": { "type":"object", "required":["invite","token"], "properties":{"invite":{"$ref":"#/components/schemas/Invite"},"token":{"type":"string"}} },
        "InviteList": { "type":"array", "items":{"$ref":"#/components/schemas/Invite"} },
        "ApiToken": { "type":"object", "required":["id","subject","name","created_at","revoked_at"], "properties":{"id":{"type":"string","format":"uuid"},"subject":{"type":"string"},"name":{"type":"string"},"created_at":{"type":"string","format":"date-time"},"revoked_at":{"type":["string","null"],"format":"date-time"}} },
        "ApiTokenList": { "type":"array", "items":{"$ref":"#/components/schemas/ApiToken"} },
        "CreatedApiToken": { "type":"object", "required":["token","value"], "properties":{"token":{"$ref":"#/components/schemas/ApiToken"},"value":{"type":"string"}} },
        "Deleted": { "type":"object", "required":["deleted"], "properties":{"deleted":{"type":"boolean"}} },
        "CreateOrg": { "type":"object", "properties":{"name":{"type":"string","maxLength":80}}, "additionalProperties":false },
        "UpdateOrg": { "type":"object", "required":["name"], "properties":{"name":{"type":"string","minLength":1,"maxLength":80}}, "additionalProperties":false },
        "UpdateMember": { "type":"object", "required":["role"], "properties":{"role":{"type":"string","enum":["owner","admin","member"]}}, "additionalProperties":false },
        "CreateInvite": { "type":"object", "properties":{"role":{"type":"string","enum":["admin","member"],"default":"member"}}, "additionalProperties":false },
        "CreateToken": { "type":"object", "required":["name"], "properties":{"name":{"type":"string","minLength":1}}, "additionalProperties":false },
        "Health": {
            "type": "object",
            "required": ["status", "projects", "attempts", "version", "commit", "built_at"],
            "properties": {
                "status": { "type": "string", "enum": ["ok"] },
                "projects": { "type": "integer", "minimum": 0 },
                "attempts": { "type": "integer", "minimum": 0 },
                "version": { "type": "string" },
                "commit": { "type": "string" },
                "built_at": { "type": "string" }
            }
        },
        "Project": {
            "type": "object",
            "required": [
                "id", "org_id", "slug", "name", "repository_url", "repository_origin", "url",
                "created_at", "updated_at", "deleted_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "org_id": { "type": "string", "format": "uuid" },
                "slug": { "type": "string" },
                "name": { "type": "string" },
                "repository_url": {
                    "type": "string",
                    "description": "Repository reference for display: the public git URL when one is configured, otherwise owner/repo. Never the internal forge address."
                },
                "repository_origin": {
                    "type": "string",
                    "enum": ["managed", "attached"]
                },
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
        "CodeWorkspace": {
            "type": "object",
            "required": [
                "id", "thread_id", "project_id", "base_sha", "branch",
                "pull_request_url", "status", "created_at", "updated_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "thread_id": { "type": "string", "format": "uuid" },
                "project_id": { "type": "string", "format": "uuid" },
                "base_sha": { "type": "string" },
                "branch": { "type": ["string", "null"] },
                "pull_request_url": { "type": ["string", "null"] },
                "status": { "type": "string", "enum": ["open", "closed"] },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "CodeWorkspaceEntry": {
            "type": "object",
            "required": ["path", "kind", "size"],
            "properties": {
                "path": { "type": "string" },
                "kind": { "type": "string", "enum": ["file", "directory"] },
                "size": { "type": "integer", "minimum": 0 }
            }
        },
        "CodeWorkspaceListing": {
            "type": "object",
            "required": ["path", "entries", "truncated"],
            "properties": {
                "path": { "type": "string" },
                "entries": {
                    "type": "array",
                    "items": response_schema("CodeWorkspaceEntry")
                },
                "truncated": { "type": "boolean" }
            }
        },
        "CodeWorkspaceFile": {
            "type": "object",
            "required": ["path", "content"],
            "properties": {
                "path": { "type": "string" },
                "content": { "type": "string" }
            }
        },
        "CodeWorkspaceWriteResult": {
            "type": "object",
            "required": ["path", "bytes"],
            "properties": {
                "path": { "type": "string" },
                "bytes": { "type": "integer", "minimum": 0 }
            }
        },
        "CodeWorkspaceDeletion": {
            "type": "object",
            "required": ["deleted"],
            "properties": {
                "deleted": { "type": "boolean" }
            }
        },
        "RepoDiff": {
            "type": "object",
            "required": ["status", "diff", "truncated"],
            "properties": {
                "status": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "diff": { "type": "string" },
                "truncated": { "type": "boolean" }
            }
        },
        "PublishedWorkspace": {
            "type": "object",
            "required": ["branch", "pull_request_url"],
            "properties": {
                "branch": { "type": "string" },
                "pull_request_url": { "type": "string" }
            }
        },
        "CheckResult": {
            "type": "object",
            "required": [
                "check", "exit_code", "output", "truncated", "timed_out", "duration_ms"
            ],
            "properties": {
                "check": { "type": "string", "enum": ["fmt", "clippy", "test"] },
                "exit_code": { "type": "integer" },
                "output": { "type": "string" },
                "truncated": { "type": "boolean" },
                "timed_out": { "type": "boolean" },
                "duration_ms": { "type": "integer", "minimum": 0 }
            }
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
        "GateCheckpoint": {
            "type": "object",
            "required": ["resume_stage", "deployment"],
            "properties": {
                "resume_stage": { "type": "string" },
                "deployment": {
                    "oneOf": [
                        { "$ref": "#/components/schemas/Deployment" },
                        { "type": "null" }
                    ]
                }
            }
        },
        "Attempt": {
            "type": "object",
            "required": [
                "id", "project_id", "name", "prompt", "stage", "logs",
                "deployment", "error", "work_item_id", "origin_stage_id",
                "discovery_revision", "agent_result",
                "gate_decision_id", "gate_checkpoint",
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
                        "queued", "specifying", "generating", "building", "deploying",
                        "deployed", "failed", "awaiting_spec", "awaiting_preview",
                        "awaiting_operator_review", "awaiting_promote"
                    ]
                },
                "logs": {
                    "type": "array",
                    "items": response_schema("LogLine")
                },
                "agent_result": {
                    "oneOf": [
                        { "$ref": "#/components/schemas/AgentResult" },
                        { "type": "null" }
                    ]
                },
                "gate_decision_id": {
                    "type": ["string", "null"],
                    "format": "uuid"
                },
                "gate_checkpoint": {
                    "oneOf": [
                        { "$ref": "#/components/schemas/GateCheckpoint" },
                        { "type": "null" }
                    ]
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
                "discovery_revision": { "type": "integer" },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "AgentResult": {
            "type": "object",
            "required": ["decisions", "spec_mismatches"],
            "additionalProperties": false,
            "properties": {
                "decisions": { "type": "array", "items": response_schema("AgentDecisionResult") },
                "spec_mismatches": { "type": "array", "items": response_schema("SpecMismatchResult") }
            }
        },
        "AgentDecisionResult": {
            "type": "object",
            "required": ["kind", "question", "evidence", "options", "blocking", "audience", "affected_work_item_ids"],
            "additionalProperties": false,
            "properties": {
                "kind": { "type": "string", "enum": ["direction", "wording-drift", "default-applied"] },
                "question": { "type": "string" },
                "evidence": { "type": "array", "items": response_schema("DecisionResultEvidence") },
                "options": { "type": "array", "items": response_schema("DecisionResultOption") },
                "default_applied": { "type": ["string", "null"] },
                "blocking": { "type": "string", "enum": ["blocks-work", "blocks-release", "informational"] },
                "audience": { "type": "string", "enum": ["member", "customer", "operator"] },
                "scenario_id": { "type": ["string", "null"] },
                "discovery_record_id": { "type": ["string", "null"] },
                "affected_work_item_ids": { "type": "array", "items": { "type": "string", "format": "uuid" } }
            }
        },
        "SpecMismatchResult": {
            "type": "object",
            "required": ["question", "evidence", "blocking", "audience", "affected_work_item_ids"],
            "additionalProperties": false,
            "properties": {
                "question": { "type": "string" },
                "evidence": { "type": "array", "items": response_schema("DecisionResultEvidence") },
                "blocking": { "type": "string", "enum": ["blocks-work", "blocks-release", "informational"] },
                "audience": { "type": "string", "enum": ["member", "customer", "operator"] },
                "scenario_id": { "type": ["string", "null"] },
                "discovery_record_id": { "type": ["string", "null"] },
                "affected_work_item_ids": { "type": "array", "items": { "type": "string", "format": "uuid" } }
            }
        },
        "DecisionResultEvidence": {
            "type": "object",
            "required": ["source", "detail"],
            "additionalProperties": false,
            "properties": {
                "source": { "type": "string" },
                "detail": { "type": "string" },
                "location": { "type": ["string", "null"] }
            }
        },
        "DecisionResultOption": {
            "type": "object",
            "required": ["value", "label"],
            "additionalProperties": false,
            "properties": {
                "value": { "type": "string" },
                "label": { "type": "string" }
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
                "decision": { "$ref": "#/components/schemas/WorkItemDecision" },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "WorkItemDecision": {
            "type": "object",
            "required": [
                "kind", "question", "options", "default_applied", "blocking",
                "audience", "answer_state", "answer", "answered_by", "answered_at",
                "dedupe_key", "previous_decision_id"
            ],
            "properties": {
                "kind": { "type": "string", "enum": ["direction", "wording-drift", "default-applied", "spec-mismatch", "spec-conflict"] },
                "question": { "type": "string" },
                "options": { "type": "array", "items": { "type": "object" } },
                "default_applied": { "type": ["string", "null"] },
                "blocking": { "type": "string", "enum": ["blocks-work", "blocks-release", "informational"] },
                "audience": { "type": "string", "enum": ["member", "customer", "operator"] },
                "answer_state": { "type": "string", "enum": ["open", "answered"] },
                "answer": { "type": ["string", "null"] },
                "answered_by": { "type": ["string", "null"] },
                "answered_at": { "type": ["string", "null"], "format": "date-time" },
                "dedupe_key": { "type": "string" },
                "previous_decision_id": { "type": ["string", "null"], "format": "uuid" }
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
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "minLength": 1 },
                "repository_url": { "type": "string" }
            },
            "additionalProperties": false
        },
        "OpenWorkspace": {
            "type": "object",
            "required": ["thread_id"],
            "properties": {
                "thread_id": { "type": "string", "format": "uuid" }
            },
            "additionalProperties": false
        },
        "WriteWorkspaceFile": {
            "type": "object",
            "required": ["path", "content"],
            "properties": {
                "path": { "type": "string" },
                "content": { "type": "string" }
            },
            "additionalProperties": false
        },
        "RunWorkspaceCheck": {
            "type": "object",
            "required": ["check"],
            "properties": {
                "check": { "type": "string", "enum": ["fmt", "clippy", "test"] }
            },
            "additionalProperties": false
        },
        "PublishWorkspace": {
            "type": "object",
            "required": ["title"],
            "properties": {
                "title": { "type": "string", "minLength": 1 },
                "body": { "type": "string" }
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
        },
        "Delivery": {
            "type": "object",
            "required": [
                "id", "provider", "provider_delivery_id", "event", "action",
                "repository", "number", "actor", "status", "reason", "run_id",
                "received_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "provider": {
                    "type": "string",
                    "enum": ["forgejo", "github"]
                },
                "provider_delivery_id": { "type": "string" },
                "event": { "type": "string" },
                "action": { "type": "string" },
                "repository": { "type": "string" },
                "number": {
                    "type": ["integer", "null"],
                    "minimum": 0
                },
                "actor": { "type": "string" },
                "status": {
                    "type": "string",
                    "enum": ["received", "ignored", "queued", "failed"]
                },
                "reason": { "type": ["string", "null"] },
                "run_id": {
                    "type": ["string", "null"],
                    "format": "uuid"
                },
                "received_at": { "type": "string", "format": "date-time" }
            }
        },
        "DeliveryList": {
            "type": "array",
            "items": response_schema("Delivery")
        },
        "Agent": {
            "type": "object",
            "required": [
                "name", "description", "system_prompt", "tools", "skills",
                "max_turns", "created_at", "updated_at"
            ],
            "properties": {
                "name": { "type": "string" },
                "description": { "type": "string" },
                "system_prompt": { "type": "string" },
                "tools": { "type": "array", "items": { "type": "string" } },
                "skills": { "type": "array", "items": { "type": "string" } },
                "max_turns": { "type": "integer", "minimum": 1, "maximum": 16 },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "AgentList": {
            "type": "array",
            "items": response_schema("Agent")
        },
        "CreateAgent": {
            "type": "object",
            "required": ["name", "description", "system_prompt", "tools", "skills"],
            "properties": {
                "name": { "type": "string", "minLength": 1, "maxLength": 48 },
                "description": { "type": "string", "minLength": 1 },
                "system_prompt": { "type": "string", "minLength": 1 },
                "tools": { "type": "array", "items": { "type": "string" } },
                "skills": { "type": "array", "items": { "type": "string" } },
                "max_turns": { "type": "integer", "minimum": 1, "maximum": 16 }
            },
            "additionalProperties": false
        },
        "UpdateAgent": {
            "type": "object",
            "properties": {
                "description": { "type": "string", "minLength": 1 },
                "system_prompt": { "type": "string", "minLength": 1 },
                "tools": { "type": "array", "items": { "type": "string" } },
                "skills": { "type": "array", "items": { "type": "string" } },
                "max_turns": { "type": "integer", "minimum": 1, "maximum": 16 }
            },
            "additionalProperties": false
        },
        "SkillFile": {
            "type": "object",
            "required": ["path", "size", "digest"],
            "properties": {
                "path": { "type": "string" },
                "size": { "type": "integer", "minimum": 0 },
                "digest": { "type": "string", "pattern": "^sha256:[0-9a-f]{64}$" }
            }
        },
        "Skill": {
            "type": "object",
            "required": [
                "name", "description", "body", "builtin", "files", "created_at", "updated_at"
            ],
            "properties": {
                "name": { "type": "string" },
                "description": { "type": "string" },
                "body": { "type": "string" },
                "builtin": { "type": "boolean" },
                "files": { "type": "array", "items": response_schema("SkillFile") },
                "created_at": { "type": ["string", "null"], "format": "date-time" },
                "updated_at": { "type": ["string", "null"], "format": "date-time" }
            }
        },
        "SkillFileContent": {
            "type": "object",
            "required": ["path", "media_type", "text"],
            "properties": {
                "path": { "type": "string" },
                "media_type": { "type": "string", "enum": ["text/markdown", "text/plain"] },
                "text": { "type": "string" }
            }
        },
        "SkillList": {
            "type": "array",
            "items": response_schema("Skill")
        },
        "CreateSkill": {
            "type": "object",
            "required": ["name", "description", "body"],
            "properties": {
                "name": { "type": "string", "minLength": 1, "maxLength": 48 },
                "description": { "type": "string", "minLength": 1 },
                "body": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        },
        "UpdateSkill": {
            "type": "object",
            "properties": {
                "description": { "type": "string", "minLength": 1 },
                "body": { "type": "string", "minLength": 1 }
            },
            "additionalProperties": false
        },
        "Trigger": {
            "type": "object",
            "required": [
                "id", "name", "agent", "provider", "event", "actions",
                "repositories", "prompt", "enabled", "created_at", "updated_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "name": { "type": "string" },
                "agent": { "type": "string" },
                "provider": { "type": "string", "enum": ["forgejo", "github"] },
                "event": {
                    "type": "string",
                    "enum": [
                        "pull_request", "issue", "issue_comment",
                        "pull_request_comment", "push"
                    ]
                },
                "actions": { "type": "array", "items": { "type": "string" } },
                "repositories": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "prompt": { "type": "string" },
                "enabled": { "type": "boolean" },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "TriggerList": {
            "type": "array",
            "items": response_schema("Trigger")
        },
        "CreateTrigger": {
            "type": "object",
            "required": ["name", "agent", "provider", "event", "prompt"],
            "properties": {
                "name": { "type": "string", "minLength": 1, "maxLength": 48 },
                "agent": { "type": "string" },
                "provider": { "type": "string", "enum": ["forgejo", "github"] },
                "event": {
                    "type": "string",
                    "enum": [
                        "pull_request", "issue", "issue_comment",
                        "pull_request_comment", "push"
                    ]
                },
                "actions": { "type": "array", "items": { "type": "string" } },
                "repositories": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "prompt": { "type": "string", "minLength": 1 },
                "enabled": { "type": "boolean" }
            },
            "additionalProperties": false
        },
        "UpdateTrigger": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "minLength": 1, "maxLength": 48 },
                "agent": { "type": "string" },
                "provider": { "type": "string", "enum": ["forgejo", "github"] },
                "event": {
                    "type": "string",
                    "enum": [
                        "pull_request", "issue", "issue_comment",
                        "pull_request_comment", "push"
                    ]
                },
                "actions": { "type": "array", "items": { "type": "string" } },
                "repositories": {
                    "type": "array",
                    "items": { "type": "string" }
                },
                "prompt": { "type": "string", "minLength": 1 },
                "enabled": { "type": "boolean" }
            },
            "additionalProperties": false
        },
        "Run": {
            "type": "object",
            "required": [
                "id", "delivery_id", "agent", "trigger", "status", "repository",
                "number", "head_sha", "prompt", "logs", "output", "error",
                "created_at", "updated_at"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "delivery_id": {
                    "type": ["string", "null"],
                    "format": "uuid"
                },
                "agent": { "type": "string" },
                "trigger": { "type": "string" },
                "status": {
                    "type": "string",
                    "enum": ["queued", "running", "succeeded", "failed"]
                },
                "repository": { "type": "string" },
                "number": {
                    "type": ["integer", "null"],
                    "minimum": 0
                },
                "head_sha": { "type": ["string", "null"] },
                "prompt": { "type": "string" },
                "logs": {
                    "type": "array",
                    "items": response_schema("LogLine")
                },
                "output": { "type": ["string", "null"] },
                "error": { "type": ["string", "null"] },
                "created_at": { "type": "string", "format": "date-time" },
                "updated_at": { "type": "string", "format": "date-time" }
            }
        },
        "RunList": {
            "type": "array",
            "items": response_schema("Run")
        },
        "Persona": {
            "type": "object",
            "required": ["id", "org_id", "name", "role", "goals", "pains", "constraints", "version", "origin", "created_by", "updated_by", "created_at", "updated_at", "archived_at"],
            "properties": {
                "id": { "type": "string", "format": "uuid" }, "org_id": { "type": "string", "format": "uuid" },
                "name": { "type": "string" }, "role": { "type": "string" },
                "goals": { "type": "array", "items": { "type": "string" } },
                "pains": { "type": "array", "items": { "type": "string" } },
                "constraints": { "type": "array", "items": { "type": "string" } },
                "version": { "type": "integer" }, "origin": { "type": "string", "enum": ["human", "assistant", "imported"] },
                "created_by": { "type": "string" }, "updated_by": { "type": "string" },
                "created_at": { "type": "string", "format": "date-time" }, "updated_at": { "type": "string", "format": "date-time" },
                "archived_at": { "type": ["string", "null"], "format": "date-time" }
            }
        },
        "PersonaList": { "type": "array", "items": response_schema("Persona") },
        "PersonaContent": {
            "type": "object", "required": ["name", "role"],
            "properties": { "name": { "type": "string" }, "role": { "type": "string" }, "goals": { "type": "array", "items": { "type": "string" } }, "pains": { "type": "array", "items": { "type": "string" } }, "constraints": { "type": "array", "items": { "type": "string" } } }, "additionalProperties": false
        },
        "UpdatePersona": { "allOf": [response_schema("PersonaContent"), { "type": "object", "required": ["base_version"], "properties": { "base_version": { "type": "integer", "minimum": 1 } } }] },
        "PersonaVersion": {
            "type": "object", "required": ["persona_id", "version", "name", "role", "goals", "pains", "constraints", "origin", "created_by", "updated_by", "created_at"],
            "properties": { "persona_id": { "type": "string", "format": "uuid" }, "version": { "type": "integer" }, "name": { "type": "string" }, "role": { "type": "string" }, "goals": { "type": "array", "items": { "type": "string" } }, "pains": { "type": "array", "items": { "type": "string" } }, "constraints": { "type": "array", "items": { "type": "string" } }, "origin": { "type": "string", "enum": ["human", "assistant", "imported"] }, "created_by": { "type": "string" }, "updated_by": { "type": "string" }, "created_at": { "type": "string", "format": "date-time" } }
        },
        "RosterEntry": { "type": "object", "required": ["project_id", "persona_id", "persona_version", "persona", "attached_at"], "properties": { "project_id": { "type": "string", "format": "uuid" }, "persona_id": { "type": "string", "format": "uuid" }, "persona_version": { "type": "integer" }, "persona": response_schema("Persona"), "attached_at": { "type": "string", "format": "date-time" } } },
        "RosterList": { "type": "array", "items": response_schema("RosterEntry") },
        "AttachPersona": { "type": "object", "required": ["persona_id"], "properties": { "persona_id": { "type": "string", "format": "uuid" }, "version": { "type": ["integer", "null"], "minimum": 1 } }, "additionalProperties": false },
        "UserStory": { "type": "object", "required": ["id", "project_id", "persona_id", "title", "as_a", "i_want", "so_that", "acceptance_criteria", "priority", "created_by", "updated_by", "created_at", "updated_at", "archived_at"], "properties": { "id": { "type": "string", "format": "uuid" }, "project_id": { "type": "string", "format": "uuid" }, "persona_id": { "type": "string", "format": "uuid" }, "title": { "type": "string" }, "as_a": { "type": "string" }, "i_want": { "type": "string" }, "so_that": { "type": "string" }, "acceptance_criteria": { "type": "array", "items": { "type": "string" } }, "priority": { "type": "string", "enum": ["must", "should", "could"] }, "created_by": { "type": "string" }, "updated_by": { "type": "string" }, "created_at": { "type": "string", "format": "date-time" }, "updated_at": { "type": "string", "format": "date-time" }, "archived_at": { "type": ["string", "null"], "format": "date-time" } } },
        "UserStoryList": { "type": "array", "items": response_schema("UserStory") },
        "UserStoryContent": { "type": "object", "required": ["persona_id", "title", "as_a", "i_want", "so_that", "acceptance_criteria"], "properties": { "persona_id": { "type": "string", "format": "uuid" }, "title": { "type": "string" }, "as_a": { "type": "string" }, "i_want": { "type": "string" }, "so_that": { "type": "string" }, "acceptance_criteria": { "type": "array", "items": { "type": "string" } }, "priority": { "type": "string", "enum": ["must", "should", "could"], "default": "should" } }, "additionalProperties": false },
        "UserStoryPatch": { "type": "object", "properties": { "persona_id": { "type": "string", "format": "uuid" }, "title": { "type": "string" }, "as_a": { "type": "string" }, "i_want": { "type": "string" }, "so_that": { "type": "string" }, "acceptance_criteria": { "type": "array", "items": { "type": "string" } }, "priority": { "type": "string", "enum": ["must", "should", "could"] } }, "additionalProperties": false },
        "Job": { "type": "object", "required": ["id", "project_id", "persona_id", "situation", "motivation", "outcome", "workaround", "created_by", "updated_by", "created_at", "updated_at", "archived_at"], "properties": { "id": { "type": "string", "format": "uuid" }, "project_id": { "type": "string", "format": "uuid" }, "persona_id": { "type": ["string", "null"], "format": "uuid" }, "situation": { "type": "string" }, "motivation": { "type": "string" }, "outcome": { "type": "string" }, "workaround": { "type": ["string", "null"] }, "created_by": { "type": "string" }, "updated_by": { "type": "string" }, "created_at": { "type": "string", "format": "date-time" }, "updated_at": { "type": "string", "format": "date-time" }, "archived_at": { "type": ["string", "null"], "format": "date-time" } } },
        "JobList": { "type": "array", "items": response_schema("Job") },
        "JobContent": { "type": "object", "required": ["situation", "motivation", "outcome"], "properties": { "persona_id": { "type": ["string", "null"], "format": "uuid" }, "situation": { "type": "string" }, "motivation": { "type": "string" }, "outcome": { "type": "string" }, "workaround": { "type": ["string", "null"] } }, "additionalProperties": false },
        "JobPatch": { "type": "object", "properties": { "persona_id": { "type": ["string", "null"], "format": "uuid" }, "situation": { "type": "string" }, "motivation": { "type": "string" }, "outcome": { "type": "string" }, "workaround": { "type": ["string", "null"] } }, "additionalProperties": false },
        "DiscoveryRevision": {
            "type": "object",
            "required": ["id", "project_id", "counter", "snapshot", "digest", "persona_versions", "created_by", "created_at", "approved_by", "approved_at"],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "project_id": { "type": "string", "format": "uuid" },
                "counter": { "type": "integer", "minimum": 1 },
                "snapshot": { "$ref": "#/components/schemas/DiscoverySnapshot" },
                "digest": { "type": "string" },
                "persona_versions": { "type": "array", "items": { "type": "object", "required": ["persona_id", "version"], "properties": { "persona_id": { "type": "string", "format": "uuid" }, "version": { "type": "integer" } }, "additionalProperties": false } },
                "created_by": { "type": "string" },
                "created_at": { "type": "string", "format": "date-time" },
                "approved_by": { "type": ["string", "null"] },
                "approved_at": { "type": ["string", "null"], "format": "date-time" }
            }
        },
        "DiscoverySnapshot": { "type": "object", "required": ["roster", "stories", "jobs"], "properties": { "roster": response_schema("RosterList"), "stories": response_schema("UserStoryList"), "jobs": response_schema("JobList") } },
        "DiscoveryRevisionList": { "type": "array", "items": response_schema("DiscoveryRevision") },
        "DiscoveryView": { "type": "object", "required": ["roster", "stories", "jobs", "newest_revision", "newest_approved_revision"], "properties": { "roster": response_schema("RosterList"), "stories": response_schema("UserStoryList"), "jobs": response_schema("JobList"), "newest_revision": { "anyOf": [response_schema("DiscoveryRevision"), { "type": "null" }] }, "newest_approved_revision": { "anyOf": [response_schema("DiscoveryRevision"), { "type": "null" }] } } },
        "DiscoveryBatch": {
            "type": "object",
            "required": ["operations"],
            "properties": {
                "operations": {
                    "type": "array",
                    "items": response_schema("DiscoveryBatchOperation")
                }
            },
            "additionalProperties": false
        },
        "DiscoveryBatchOperation": {
            "type": "object",
            "required": ["type", "arguments"],
            "properties": {
                "type": { "type": "string", "enum": ["create_persona", "update_persona", "archive_persona", "attach_persona", "detach_persona", "create_story", "update_story", "archive_story", "create_job", "update_job", "archive_job"] },
                "arguments": { "type": "object" }
            },
            "additionalProperties": false
        },
        "DiscoveryBatchResult": { "type": "object", "required": ["applied", "digest", "working_set"], "properties": { "applied": { "type": "integer", "minimum": 0 }, "digest": { "type": "string" }, "working_set": response_schema("DiscoveryView") } },
        "CustomerContact": { "type":"object", "required":["id","project_id","label","language_tag","created_at","updated_at"], "properties":{"id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"label":{"type":["string","null"]},"language_tag":{"type":"string"},"created_at":{"type":"string","format":"date-time"},"updated_at":{"type":"string","format":"date-time"}} },
        "CustomerContactList": { "type":"array", "items":response_schema("CustomerContact") },
        "CustomerContactInput": { "type":"object", "additionalProperties":false, "properties":{"label":{"type":["string","null"]},"language_tag":{"type":"string","minLength":2,"maxLength":35}} },
        "CustomerSheet": { "type":"object", "required":["id","project_id","contact_id","language_tag","decisions","intake_profile_id","created_at","expires_at","link_status"], "properties":{"id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"contact_id":{"type":"string","format":"uuid"},"language_tag":{"type":"string"},"decisions":{"type":"array","items":{"type":"object","required":["decision_id","question","options","default_applied","answer_state"],"properties":{"decision_id":{"type":"string","format":"uuid"},"question":{"type":"string"},"options":{"type":"array","items":{"type":"object"}},"default_applied":{"type":["string","null"]},"answer_state":{"type":["string","null"],"enum":["open","answered",null]}}}},"intake_profile_id":{"type":["string","null"],"format":"uuid"},"created_at":{"type":"string","format":"date-time"},"expires_at":{"type":"string","format":"date-time"},"link_status":{"type":"string","enum":["active","revoked","expired","unissued"]}} },
        "CustomerSheetList": { "type":"array", "items":response_schema("CustomerSheet") },
        "CustomerSheetInput": { "type":"object", "required":["contact_id","decision_ids"], "additionalProperties":false, "properties":{"contact_id":{"type":"string","format":"uuid"},"decision_ids":{"type":"array","maxItems":50,"items":{"type":"string","format":"uuid"}},"intake_profile_id":{"type":["string","null"],"format":"uuid"}} },
        "CreatedCustomerSheet": { "type":"object", "required":["sheet","token"], "properties":{"sheet":response_schema("CustomerSheet"),"token":{"type":"string"}} },
        "CustomerSheetLink": { "type":"object", "required":["token"], "properties":{"token":{"type":"string"}} },
        "CustomerIntakeProfile": { "type":"object", "required":["id","project_id","required_fields","updated_at"], "properties":{"id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"required_fields":{"type":"array","items":{"type":"string"}},"updated_at":{"type":"string","format":"date-time"}} },
        "CustomerIntakeProfileInput": { "type":"object", "required":["required_fields"], "additionalProperties":false, "properties":{"required_fields":{"type":"array","maxItems":100,"items":{"type":"string"}}} },
        "CustomerIntakeResult": { "type":"object", "required":["gaps"], "properties":{"id":{"type":"string","format":"uuid"},"project_id":{"type":"string","format":"uuid"},"sheet_id":{"type":["string","null"],"format":"uuid"},"profile_id":{"type":"string","format":"uuid"},"submitted_at":{"type":"string","format":"date-time"},"content_digest":{"type":"string"},"header":{"type":"array","items":{"type":"string"}},"row_count":{"type":"integer"},"gaps":{"type":"array","items":{"type":"object","required":["field","decision_id"],"properties":{"field":{"type":"string"},"decision_id":{"type":"string","format":"uuid"}}}}} },
        "CustomerIntakeResultList": { "type":"array", "items":response_schema("CustomerIntakeResult") },
        "CustomerAnswer": { "type":"object", "required":["answer"], "additionalProperties":false, "properties":{"answer":{"type":"string","minLength":1,"maxLength":4000}} },
        "CreateProject": {
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "minLength": 1 }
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
        }
    });
    schemas["WorkerIdentity"] = json!({"type":"object","required":["id","name","created_at","disabled_at"],"properties":{"id":{"type":"string","format":"uuid"},"name":{"type":"string"},"created_at":{"type":"string","format":"date-time"},"disabled_at":{"type":["string","null"],"format":"date-time"}},"additionalProperties":false});
    schemas["WorkerToken"] = json!({"type":"object","required":["id","worker_id","created_at","revoked_at"],"properties":{"id":{"type":"string","format":"uuid"},"worker_id":{"type":"string","format":"uuid"},"created_at":{"type":"string","format":"date-time"},"revoked_at":{"type":["string","null"],"format":"date-time"}},"additionalProperties":false});
    schemas["WorkerRecord"] = json!({"type":"object","required":["worker","tokens"],"properties":{"worker":{"$ref":"#/components/schemas/WorkerIdentity"},"tokens":{"type":"array","items":{"$ref":"#/components/schemas/WorkerToken"}}},"additionalProperties":false});
    schemas["WorkerRecordList"] =
        json!({"type":"array","items":{"$ref":"#/components/schemas/WorkerRecord"}});
    schemas["CreateWorker"] = json!({"type":"object","required":["name"],"properties":{"name":{"type":"string","minLength":1}},"additionalProperties":false});
    schemas["CreatedWorkerToken"] = json!({"type":"object","required":["token","value"],"properties":{"token":{"$ref":"#/components/schemas/WorkerToken"},"value":{"type":"string"}},"additionalProperties":false});
    schemas["WorkerLeaseRef"] = json!({"type":"object","required":["attempt_id","fencing_value"],"properties":{"attempt_id":{"type":"string","format":"uuid"},"fencing_value":{"type":"integer","minimum":1}},"additionalProperties":false});
    schemas["WorkerLeaseResponse"] = json!({"type":"object","required":["lease","attempt","source_archive","source_digest"],"properties":{"lease":{"oneOf":[{"$ref":"#/components/schemas/AttemptLease"},{"type":"null"}]},"attempt":{"oneOf":[{"$ref":"#/components/schemas/Attempt"},{"type":"null"}]},"source_archive":{"oneOf":[{"type":"string","contentEncoding":"base64"},{"type":"null"}]},"source_digest":{"oneOf":[{"type":"string","pattern":"^[0-9a-f]{64}$"},{"type":"null"}]}},"additionalProperties":false});
    schemas["AttemptLease"] = json!({"type":"object","required":["id","attempt_id","worker_id","fencing_value","expires_at","released_at"],"properties":{"id":{"type":"string","format":"uuid"},"attempt_id":{"type":"string","format":"uuid"},"worker_id":{"type":"string","format":"uuid"},"fencing_value":{"type":"integer","minimum":1},"expires_at":{"type":"string","format":"date-time"},"released_at":{"type":["string","null"],"format":"date-time"}},"additionalProperties":false});
    schemas["WorkerHeartbeatResponse"] = json!({"type":"object","required":["lease"],"properties":{"lease":{"$ref":"#/components/schemas/AttemptLease"}},"additionalProperties":false});
    schemas["WorkerReport"] = json!({"type":"object","required":["attempt_id","fencing_value","stage","message"],"properties":{"attempt_id":{"type":"string","format":"uuid"},"fencing_value":{"type":"integer","minimum":1},"stage":{"type":"string","enum":["specifying","generating","building","failed"]},"message":{"type":"string","minLength":1,"maxLength":4000},"agent_result":{"oneOf":[{"$ref":"#/components/schemas/AgentResult"},{"type":"null"}]},"error":{"type":["string","null"]}},"additionalProperties":false});
    schemas["WorkerReportResponse"] = json!({"type":"object","required":["attempt"],"properties":{"attempt":{"$ref":"#/components/schemas/Attempt"}},"additionalProperties":false});
    schemas["AttemptArtifactMetadata"] = json!({"type":"object","required":["attempt_id","kind","digest","byte_size","created_at"],"properties":{"attempt_id":{"type":"string","format":"uuid"},"kind":{"type":"string","enum":["source","build"]},"digest":{"type":"string","pattern":"^[0-9a-f]{64}$"},"byte_size":{"type":"integer","minimum":0},"created_at":{"type":"string","format":"date-time"}},"additionalProperties":false});
    schemas["ArtifactMetadataAccepted"] = json!({"type":"object","required":["accepted","kind","digest","byte_size"],"properties":{"accepted":{"type":"boolean","const":true},"kind":{"type":"string","enum":["source","build"]},"digest":{"type":"string","pattern":"^[0-9a-f]{64}$"},"byte_size":{"type":"integer","minimum":0}},"additionalProperties":false});
    schemas["WorkerReleased"] = json!({"type":"object","required":["released"],"properties":{"released":{"type":"boolean","const":true}},"additionalProperties":false});
    schemas
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn wait_for_attempt_is_declared_in_the_operation_registry() {
        assert!(
            OPERATIONS.iter().any(|operation| {
                operation
                    .mcp
                    .as_ref()
                    .is_some_and(|mcp| mcp.name == "wait_for_attempt")
            }),
            "wait_for_attempt must be declared in the shared registry"
        );
    }

    #[test]
    fn operation_ids_and_routes_are_unique_and_surfaces_are_declared() {
        let mut ids = HashSet::new();
        let mut routes = HashSet::new();
        for operation in OPERATIONS {
            assert!(ids.insert(operation.id), "duplicate id {}", operation.id);
            assert!(operation.id.starts_with(|c: char| c.is_ascii_lowercase()));
            let has_method = operation.method.is_some();
            let has_path = operation.path.is_some();
            assert_eq!(
                has_method, has_path,
                "{} must declare both HTTP fields",
                operation.id
            );
            assert!(
                has_method || operation.mcp.is_some(),
                "{} has no surface",
                operation.id
            );
            if let (Some(method), Some(path)) = (operation.method, operation.path) {
                assert!(
                    routes.insert((method, path)),
                    "duplicate route {method} {path}"
                );
                assert!(matches!(
                    method,
                    "GET" | "POST" | "PATCH" | "PUT" | "DELETE"
                ));
                if matches!(
                    operation.id,
                    "read_public_customer_sheet"
                        | "answer_public_customer_decision"
                        | "submit_public_customer_intake"
                ) {
                    assert!(path.starts_with("/customer/sheets/"));
                } else {
                    assert!(path.starts_with("/api/"));
                }
                assert!(!operation.success_statuses.is_empty());
                assert!(operation
                    .success_statuses
                    .iter()
                    .all(|status| (200..300).contains(status)));
            } else {
                assert!(operation.success_statuses.is_empty());
            }
        }
    }

    #[test]
    fn decision_read_contract_is_registered_for_http_and_mcp_only() {
        let expected = [
            (
                "get_decision_inbox",
                "GET",
                "/api/orgs/{org_id}/decision-inbox",
            ),
            (
                "get_decision_history",
                "GET",
                "/api/orgs/{org_id}/decisions/{decision_id}/history",
            ),
            (
                "answer_decision",
                "POST",
                "/api/orgs/{org_id}/decisions/{decision_id}/answer",
            ),
            (
                "answer_decisions",
                "POST",
                "/api/orgs/{org_id}/decision-answers",
            ),
        ];
        for (id, method, path) in expected {
            let operation = OPERATIONS
                .iter()
                .find(|operation| operation.id == id)
                .unwrap();
            assert_eq!(operation.method, Some(method));
            assert_eq!(operation.path, Some(path));
            if id.starts_with("get_") {
                assert!(operation.mcp.is_some(), "{id} is available through MCP");
            } else {
                assert!(operation.mcp.is_none(), "{id} remains HTTP-only");
            }
        }
        let schemas = component_schemas();
        assert_eq!(
            schemas["AnswerDecisions"]["properties"]["decision_ids"]["maxItems"],
            50
        );
        assert_eq!(
            schemas["DecisionHistory"]["properties"]["decision"]["$ref"],
            "#/components/schemas/DecisionDetail"
        );
        assert_eq!(
            schemas["DecisionDetail"]["properties"]["evidence"]["items"]["$ref"],
            "#/components/schemas/DecisionEvidenceDetail"
        );
        assert!(schemas["DecisionInboxItem"]["properties"]["source_attempt_ids"].is_object());
        assert!(schemas["DecisionInboxItem"]["properties"]["affected_work_item_ids"].is_object());
        assert_eq!(
            schemas["DecisionInboxItem"]["properties"]["gate"]["anyOf"][0]["$ref"],
            "#/components/schemas/DecisionGate"
        );
        assert_eq!(
            schemas["DecisionDetail"]["properties"]["gate"]["anyOf"][0]["$ref"],
            "#/components/schemas/DecisionGate"
        );
        assert_eq!(
            schemas["WorkItem"]["properties"]["decision"]["$ref"],
            "#/components/schemas/WorkItemDecision"
        );
        let tools = mcp_tools()["tools"].as_array().unwrap().clone();
        let inbox = tools
            .iter()
            .find(|tool| tool["name"] == "get_decision_inbox")
            .expect("MCP decision inbox tool");
        assert_eq!(inbox["inputSchema"]["required"], json!(["org_id"]));
        assert_eq!(inbox["outputSchema"]["type"], "object");
        assert_eq!(inbox["annotations"]["readOnlyHint"], true);
        let history = tools
            .iter()
            .find(|tool| tool["name"] == "get_decision_history")
            .expect("MCP decision history tool");
        assert_eq!(
            history["inputSchema"]["required"],
            json!(["org_id", "decision_id"])
        );
        assert_eq!(history["outputSchema"]["type"], "object");
        assert_eq!(history["annotations"]["readOnlyHint"], true);
        assert!(tools.iter().all(|tool| !matches!(
            tool["name"].as_str(),
            Some("answer_decision" | "answer_decisions" | "reconcile_decisions")
        )));
        assert!(!OPERATIONS.iter().any(|operation| {
            operation.id == "reconcile_decisions"
                || operation
                    .mcp
                    .as_ref()
                    .is_some_and(|tool| tool.name == "reconcile_decisions")
        }));
    }

    #[test]
    fn openapi_lists_every_operation_and_resolves_every_ref() {
        let document = openapi();
        assert_eq!(document["openapi"], "3.1.0");
        assert!(
            document["components"]["schemas"]["WorkerToken"]["properties"]
                .get("token_hash")
                .is_none()
        );
        assert_eq!(
            document["paths"]["/api/operators/workers/{worker_id}/tokens"]["post"]["responses"]
                ["201"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/CreatedWorkerToken"
        );
        let schemas = document["components"]["schemas"]
            .as_object()
            .expect("components.schemas object");
        for operation in OPERATIONS {
            let (Some(path), Some(http_method)) = (operation.path, operation.method) else {
                continue;
            };
            let entry = &document["paths"][path];
            let method = http_method.to_ascii_lowercase();
            assert!(
                entry.get(&method).is_some(),
                "missing {} {}",
                http_method,
                path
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

            let expected_params = paths(path).len()
                + usize::from(operation.id == "worker_get_artifact") * 2
                + usize::from(operation.id == "worker_put_artifact") * 3;
            assert_eq!(
                entry[&method]["parameters"].as_array().unwrap().len(),
                expected_params
            );
            for parameter in entry[&method]["parameters"].as_array().unwrap() {
                assert!(matches!(
                    parameter["in"].as_str(),
                    Some("path" | "query" | "header")
                ));
                assert_eq!(parameter["required"], true);
            }

            for status in operation.success_statuses {
                assert!(entry[&method]["responses"]
                    .get(status.to_string())
                    .is_some());
            }
            if let Some(request) = operation.request {
                assert_eq!(
                    entry[&method]["requestBody"]["content"]["application/json"]["schema"]["$ref"],
                    format!("#/components/schemas/{request}")
                );
            }
            if operation.id == "worker_put_artifact" {
                assert_eq!(
                    entry[&method]["requestBody"]["content"]["application/gzip"]["schema"]
                        ["format"],
                    "binary"
                );
            }
        }
    }

    #[test]
    fn mcp_tools_match_the_registry() {
        let tools = mcp_tools();
        assert_eq!(tools["ttlMs"], 300_000);
        assert_eq!(tools["cacheScope"], "public");
        let tools = tools["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 66);
        let declared_names: HashSet<_> = OPERATIONS
            .iter()
            .filter_map(|operation| operation.mcp.as_ref().map(|mcp| mcp.name))
            .collect();
        let listed_names: HashSet<_> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(tools.len(), declared_names.len());
        assert_eq!(listed_names, declared_names);
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            let operation = OPERATIONS
                .iter()
                .find(|operation| operation.mcp.as_ref().is_some_and(|mcp| mcp.name == name))
                .unwrap();
            let mcp = operation.mcp.as_ref().unwrap();
            assert_eq!(tool["title"], mcp.title);
            assert_eq!(tool["description"], mcp.description);
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            assert_eq!(tool["annotations"]["readOnlyHint"], mcp.read_only);
            assert_eq!(tool["annotations"]["destructiveHint"], mcp.destructive);
            assert_eq!(tool["annotations"]["idempotentHint"], mcp.idempotent);
            assert_eq!(tool["annotations"]["openWorldHint"], false);
            assert!(tool["outputSchema"].is_object() || tool["outputSchema"].is_array());
            assert_no_component_refs(&tool["outputSchema"]);
        }
    }

    #[test]
    fn customer_mcp_reads_are_read_only_and_return_only_bounded_records() {
        let tools = mcp_tools()["tools"].as_array().unwrap().clone();
        for name in ["read_customer_sheet", "get_customer_intake"] {
            let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
            let mut properties: Vec<_> = tool["outputSchema"]["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            properties.sort_unstable();
            let mut expected = match name {
                "read_customer_sheet" => vec![
                    "id",
                    "project_id",
                    "contact_id",
                    "language_tag",
                    "decisions",
                    "intake_profile_id",
                    "created_at",
                    "expires_at",
                    "link_status",
                ],
                "get_customer_intake" => vec![
                    "id",
                    "project_id",
                    "sheet_id",
                    "profile_id",
                    "submitted_at",
                    "content_digest",
                    "header",
                    "row_count",
                    "gaps",
                ],
                _ => unreachable!(),
            };
            expected.sort_unstable();
            assert_eq!(properties, expected, "{name} output properties");
        }
    }

    #[test]
    fn one_mcp_tool_can_cover_several_operations() {
        let mcp = || McpTool {
            name: "shared_tool",
            title: "Shared tool",
            description: "One tool covers several operations.",
            read_only: true,
            destructive: false,
            idempotent: true,
            input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
        };
        let operations = [
            Operation {
                id: "first_operation",
                summary: "First operation.",
                method: Some("GET"),
                path: Some("/api/first"),
                request: None,
                response: "Health",
                success_statuses: &[200],
                mcp: Some(mcp()),
            },
            Operation {
                id: "second_operation",
                summary: "Second operation.",
                method: Some("GET"),
                path: Some("/api/second"),
                request: None,
                response: "Health",
                success_statuses: &[200],
                mcp: Some(mcp()),
            },
        ];
        assert_eq!(
            mcp_tools_from(&operations)["tools"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn operation_object_includes_each_success_status() {
        let operation = Operation {
            id: "multi_status",
            summary: "A response with multiple success statuses.",
            method: Some("GET"),
            path: Some("/api/multi-status"),
            request: None,
            response: "Health",
            success_statuses: &[200, 202],
            mcp: None,
        };
        let responses = operation_object(&operation)["responses"].clone();
        assert!(responses.get("200").is_some());
        assert!(responses.get("202").is_some());
        assert!(responses.get("default").is_some());
    }

    #[test]
    fn inline_schema_moves_references_into_defs() {
        let attempt = inline_schema("Attempt");
        assert_eq!(
            attempt["properties"]["logs"]["items"]["$ref"],
            "#/$defs/LogLine"
        );
        assert!(attempt["$defs"]["LogLine"].is_object());
        assert_no_component_refs(&attempt);

        let projects = inline_schema("ProjectList");
        assert_eq!(projects["type"], "array");
        assert_eq!(projects["items"]["$ref"], "#/$defs/Project");
        assert!(projects["$defs"]["Project"].is_object());
        assert_no_component_refs(&projects);
    }

    #[test]
    fn inline_refs_rejects_a_cycle() {
        let mut schemas = Map::new();
        schemas.insert("A".to_string(), json!({ "$ref": "#/components/schemas/B" }));
        schemas.insert("B".to_string(), json!({ "$ref": "#/components/schemas/A" }));
        let err = inline_refs(
            json!({ "$ref": "#/components/schemas/A" }),
            &schemas,
            &mut Map::new(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(err.contains("cyclic"), "{err}");
    }

    fn assert_no_component_refs(value: &Value) {
        match value {
            Value::Object(object) => {
                if let Some(Value::String(reference)) = object.get("$ref") {
                    assert!(
                        !reference.starts_with("#/components/"),
                        "unresolved reference {reference}"
                    );
                }
                for value in object.values() {
                    assert_no_component_refs(value);
                }
            }
            Value::Array(items) => {
                for item in items {
                    assert_no_component_refs(item);
                }
            }
            _ => {}
        }
    }
}
