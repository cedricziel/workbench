# Spec Delta

## ADDED Requirements

### Requirement: Structured decision attempt results

An agent result SHALL include schema-validated `decisions` and `spec_mismatches` arrays, including empty arrays when there are no entries. A malformed entry or an agent-supplied answer SHALL reject the complete result before any entry is filed.

#### Scenario: File decisions from a completed agent result

- **WHEN** an agent result contains valid decisions or spec mismatches
- **THEN** each entry is retained in the attempt result and filed as a decision work item linked to that attempt

#### Scenario: Reject malformed results atomically

- **WHEN** either result array contains an invalid entry or an entry attempts to set an answer
- **THEN** the result records a validation error
- **AND** no entries from either array are filed
- **AND** the attempt retains its structured result and continues through build and deployment

### Requirement: Decision attempt subject deduplication

The factory SHALL deduplicate open entries within a project by kind and subject. The kind SHALL be part of every subject key: scenario id when present, otherwise discovery-record id, otherwise the normalized question. The normalized subject, including kind, SHALL be stored as a SHA-256 hex digest. It SHALL append duplicate evidence. Answered decisions SHALL remain closed; later occurrences SHALL link to the earlier decision.

#### Scenario: Merge duplicate evidence

- **WHEN** two attempts file the same open subject in one project
- **THEN** one open decision remains with evidence linked to both attempts

#### Scenario: Keep project subjects separate

- **WHEN** two projects file the same scenario id or normalized question and kind
- **THEN** each project has a separate decision

#### Scenario: Keep answered decisions closed

- **WHEN** an agent files a subject with a prior answered decision
- **THEN** a new open decision is created and retains a link to the earlier answer

### Requirement: Spec mismatches are candidates

A spec mismatch SHALL be filed with the agent's supplied evidence and SHALL NOT be described as an independently verified specification comparison.

#### Scenario: File a reported mismatch

- **WHEN** an agent result reports a mismatch with evidence
- **THEN** the decision record identifies it as a candidate and retains that evidence
