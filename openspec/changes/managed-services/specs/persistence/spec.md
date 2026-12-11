# Spec Delta

## ADDED Requirements

### Requirement: Persist scoped service bindings
The factory SHALL persist each service binding with its project, environment, provider resource identity, lifecycle state, and encrypted credential material. Binding records SHALL survive restarts and SHALL NOT cross project or environment scope.

#### Scenario: Recover a binding after restart
- **WHEN** the factory restarts after provisioning a production service
- **THEN** it loads the existing binding and reuses the resource on redeploy

#### Scenario: Isolate binding ownership
- **WHEN** a caller requests a binding owned by another project or environment
- **THEN** the store returns no binding data

### Requirement: Persist encrypted secrets without plaintext
The factory SHALL persist org- and project-scoped secrets as ciphertext with encryption metadata, scope identity, name, and timestamps. The schema SHALL enforce unique names within each scope and SHALL NOT store secret plaintext.

#### Scenario: Enforce unique scoped names
- **WHEN** two members write the same name in one scope
- **THEN** the second write replaces the scoped value without creating a duplicate row

#### Scenario: Keep names independent across scopes
- **WHEN** an org and one of its projects each store the same secret name
- **THEN** the records remain distinct and resolve only by explicit scope
