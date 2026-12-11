# Spec Delta

## MODIFIED Requirements

### Requirement: Fresh database without migration

Startup SHALL create schema only when no Workbench tables exist. It SHALL NOT
import earlier SQLite data, in-memory jobs, legacy jobs or directories, or
deployed apps, and SHALL ignore `WORKBENCH_DATA_DIR/workbench.db`. A marker with
a non-current version, or application tables without a current marker, SHALL
cause startup to fail before DDL and report found (or `unversioned`) and
expected versions, plus that Workbench does not migrate schemas and the
database must be dropped and recreated.

#### Scenario: Empty data directory initializes cleanly

- **WHEN** the server starts against an empty database
- **THEN** it creates its schema and serves an empty project list

#### Scenario: Legacy artifacts are ignored

- **WHEN** `WORKBENCH_DATA_DIR` contains files from the previous job-based or
  SQLite layout
- **THEN** the server starts successfully
- **AND** no projects or attempts are created from those files

#### Scenario: Stale version is rejected before DDL

- **WHEN** the server starts against a database whose schema marker contains a
  version other than the current version
- **THEN** startup fails without applying schema DDL
- **AND** the error names the found and expected versions
- **AND** the error says Workbench does not migrate schemas and the database
  must be dropped and recreated

#### Scenario: Unversioned application schema is rejected

- **WHEN** the server starts against a database with Workbench application
  tables but no current schema marker
- **THEN** startup fails without applying schema DDL
- **AND** the error names the found version as `unversioned` and the expected
  version
- **AND** the error says Workbench does not migrate schemas and the database
  must be dropped and recreated
