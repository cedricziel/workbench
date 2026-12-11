# Design

## Context

See proposal.md for the failure mode. `ensure_schema` currently checks only
whether the current marker exists, then `apply_schema` takes the advisory lock,
rechecks, and executes the schema batch for every non-current database.

## Goals / Non-Goals

**Goals:** Make the startup error actionable and prevent DDL against an
incompatible or unversioned Workbench schema. Preserve the fast path for current
databases and fresh-create concurrency behavior.

**Non-Goals:** Add database migrations, infer/repair an old schema, or change
schema versioning.

## Decisions

- Inspect the marker and whether application tables exist before running the
  schema batch. A stale marker is rejected with its recorded version; when no
  current marker exists but application tables are present, report
  `unversioned`. Check again after taking the advisory lock so concurrent fresh
  starts keep the existing lock and recheck behavior.
- Keep `SCHEMA` as the sole creation path. Only an empty Workbench database
  reaches it; a current schema returns without DDL.
- Treat any non-marker table in the configured schema as existing application
  state. The configured database is Workbench's persistence boundary, so
  silently adding Workbench tables beside unknown existing state is unsafe.

## Risks / Trade-offs

- [An unrelated table in the configured schema can cause startup refusal] →
  The database is dedicated to Workbench; the error explains how to recover.
- [A table may appear between the initial inspection and schema creation] →
  Run the inspection again under the existing transaction advisory lock.

## Migration Plan

No migration is performed. Operators must drop and recreate databases with a
stale or unversioned Workbench schema. Rollback uses the prior application
binary and its own fresh database, consistent with the no-migration policy.
