# Proposal

## Why

When startup replays `CREATE TABLE IF NOT EXISTS` against an older Workbench database, existing tables retain their old columns and startup fails later with a misleading SQL error. Workbench has no migration path, so startup should identify incompatible or unversioned application schemas before applying DDL and tell operators to recreate the database.

## What Changes

- **BREAKING** Refuse to apply the current schema to a database with a stale schema marker or existing application tables without a current marker.
- Report the found schema version (or `unversioned`), expected version, and that Workbench does not migrate schemas and the database must be dropped and recreated.
- Continue creating the full schema for a database with no Workbench application tables, preserving the advisory-lock recheck for concurrent fresh starts.
- Update the persistence contract and database upgrade documentation.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `persistence`: specify explicit rejection of stale and unversioned application schemas.

## Impact

The Postgres store startup path, its database-backed tests, the persistence spec, and README upgrade guidance are affected. No migration or compatibility path is introduced.
