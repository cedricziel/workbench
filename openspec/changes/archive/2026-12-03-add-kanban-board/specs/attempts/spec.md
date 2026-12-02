# Spec Delta

## ADDED Requirements

### Requirement: Attempts may be linked to a work item

An attempt SHALL be able to carry a `work_item_id` and an `origin_stage_id`,
both null for attempts submitted directly through the existing project
endpoint. An attempt started from a work item SHALL report the item id and the
stage the item occupied when the attempt was created. The attempt's prompt
SHALL come from the item.

A work item SHALL NOT have more than one attempt in `queued`, `generating`,
`building`, or `deploying` at a time. A second start SHALL be refused with a
JSON `error` field rather than creating a duplicate attempt. When the linked
attempt reaches a terminal stage, the link SHALL remain on the attempt record.

#### Scenario: Unlinked attempts stay compatible

- **WHEN** a client submits an attempt through the project attempt endpoint
- **THEN** the attempt is created with null `work_item_id` and
  `origin_stage_id`
- **AND** its behavior is unchanged

#### Scenario: Linked attempt records its origin

- **WHEN** an attempt is started from a work item in `In progress`
- **THEN** the attempt reports the work item id
- **AND** it reports `In progress` as its origin stage

#### Scenario: One active attempt per item

- **WHEN** a work item already has a queued attempt and another start is
  requested
- **THEN** the second request fails with a JSON `error` field
- **AND** only the original attempt exists
