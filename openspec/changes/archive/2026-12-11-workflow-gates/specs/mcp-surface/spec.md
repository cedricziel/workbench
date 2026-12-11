# Spec Delta

## ADDED Requirements

### Requirement: MCP can read effective workflow gates

The MCP surface SHALL expose a `get_workflow_gates` read operation through the shared registry. It SHALL return a project's org policy, project overrides, locks, and effective settings after actor-resolved membership checks. MCP SHALL NOT expose policy updates or decision answers.

#### Scenario: Read project gate configuration through MCP
- **WHEN** an org member calls `get_workflow_gates` for a project in that org
- **THEN** the tool returns the same effective gate settings as HTTP

#### Scenario: Hide foreign project gate configuration
- **WHEN** a caller requests gates for a project outside their org
- **THEN** the tool returns an error and no configuration data

#### Scenario: MCP cannot change or answer gates
- **WHEN** an MCP client invokes a workflow policy update or decision answer operation
- **THEN** the operation is absent from the MCP tool inventory
