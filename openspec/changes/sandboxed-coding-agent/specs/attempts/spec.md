# Spec Delta

## ADDED Requirements

### Requirement: Sandboxed agent output enters the existing attempt pipeline
When sandboxed generation is enabled, the factory SHALL provide the attempt prompt and checkout to the coding agent through the `Sandbox` boundary, retrieve its output after the agent exits, validate the generated project, and continue through the existing build and deploy stages. The factory SHALL commit and push the result after the sandbox exits; the agent SHALL NOT receive Forge credentials.

#### Scenario: Sandboxed generation succeeds
- **WHEN** the agent returns a valid project within its configured limits
- **THEN** the factory validates and commits the output
- **AND** the attempt proceeds to `building`

#### Scenario: Agent exits unsuccessfully
- **WHEN** opencode exits unsuccessfully or the sandbox cannot return its output
- **THEN** the attempt becomes `failed`
- **AND** the factory does not commit or deploy partial output

#### Scenario: Factory uses the existing generation contract
- **WHEN** the agent returns a project that passes validation
- **THEN** the attempt retains its existing `GeneratedProject` and manifest contract
- **AND** the builder receives the validated project as before
