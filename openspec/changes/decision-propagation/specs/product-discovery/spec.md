# Spec Delta

## ADDED Requirements

### Requirement: Decision answers write discovery through an atomic batch

Typed discovery operations produced by an answer SHALL use the existing discovery batch validation and transaction rules. Writes SHALL record the answering member as the actor and SHALL leave discovery approval to the existing revision approval action.

#### Scenario: Apply a typed discovery answer

- **WHEN** a member answers with valid persona, story, or job operations
- **THEN** all operations apply in one discovery batch with the authenticated member attribution
- **AND** the resulting discovery revision remains subject to human approval

#### Scenario: Reject an invalid discovery answer

- **WHEN** one typed operation in an answer-derived batch is invalid
- **THEN** the batch applies no operations
- **AND** the answer remains uncommitted
