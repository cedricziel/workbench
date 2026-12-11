# Spec Delta

## Purpose

Runs the code-generating agent in a disposable, resource-limited environment so untrusted prompts and repository contents cannot access factory or provider credentials.

## ADDED Requirements

### Requirement: Agent sessions are disposable and isolated
Each coding-agent run SHALL use a fresh sandbox that is destroyed when the run ends or fails. The sandbox SHALL have bounded CPU, memory, disk, process count, and wall-clock time.

#### Scenario: A completed run leaves no reusable session
- **WHEN** a coding-agent run completes
- **THEN** its sandbox is destroyed
- **AND** the next run receives a different sandbox

#### Scenario: A run exceeds its configured limit
- **WHEN** a run exceeds a configured resource or time limit
- **THEN** the sandbox is stopped
- **AND** the attempt fails with the limit that was reached

### Requirement: Stale sandbox containers are reaped after restart
At startup, the Docker sandbox adapter SHALL remove running sandbox containers
owned by its configured factory instance and SHALL remove every exited sandbox
container regardless of its instance label. Sandbox containers use a bounded
`sleep` entrypoint, so an exited sandbox has completed its lifetime.

#### Scenario: The current instance has a running leftover
- **WHEN** startup finds a running sandbox labeled with its factory instance id
- **THEN** the adapter removes that container

#### Scenario: An exited sandbox belongs to a previous process
- **WHEN** startup finds an exited sandbox with `workbench.sandbox=true` and
  any instance label
- **THEN** the adapter removes that container

### Requirement: Sandbox traffic follows the egress policy
A coding-agent sandbox SHALL reach only the factory model gateway and the configured Forge host. It SHALL NOT reach the factory control plane, other projects, arbitrary internet hosts, or the upstream model provider directly.

#### Scenario: Gateway and Forge are reachable
- **WHEN** the agent connects to the configured model gateway or Forge host
- **THEN** the connection is allowed

#### Scenario: An unlisted host is blocked
- **WHEN** the agent tries to connect to an unlisted host
- **THEN** the connection is denied

### Requirement: Sandbox credentials are scoped
The sandbox SHALL receive only a short-lived model-gateway credential scoped to one attempt. It SHALL NOT receive upstream provider credentials, Forge credentials, control-plane credentials, or customer secrets.

#### Scenario: Agent requests model access
- **WHEN** the agent sends a model request with its attempt credential
- **THEN** the gateway authenticates the attempt scope
- **AND** the sandbox never receives an upstream provider credential

#### Scenario: Attempt credential is reused after completion
- **WHEN** a completed attempt credential is presented to the gateway
- **THEN** the gateway rejects it

### Requirement: Sandbox runtime selection is explicit
The Docker sandbox SHALL use the configured gVisor runtime. Startup SHALL fail when sandboxed generation is enabled and the configured runtime is unavailable. A `runc` fallback SHALL be accepted only in explicit development or test mode and SHALL produce a prominent startup log.

#### Scenario: Configured gVisor runtime is missing
- **WHEN** sandboxed generation is enabled and Docker cannot find the configured runtime
- **THEN** startup fails with the runtime name

#### Scenario: Development fallback is enabled
- **WHEN** explicit development or test mode permits `runc`
- **THEN** the sandbox starts with `runc`
- **AND** startup logs prominently that gVisor isolation is disabled

### Requirement: Generated output remains untrusted
The factory SHALL treat prompts, repository contents, agent output, and sandbox logs as untrusted input. It SHALL validate the returned project contract before continuing the attempt and SHALL NOT execute returned code on the factory host.

#### Scenario: Agent returns an invalid app contract
- **WHEN** the sandbox returns files with a missing or invalid app manifest
- **THEN** the attempt fails validation
- **AND** the factory does not build or deploy the output
