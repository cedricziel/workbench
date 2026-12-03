---
name: working-the-board
description: "Plan and run work on a project's board: create cards, design stages with auto-start, retry budgets, and success routing, and triage stuck or failed cards."
---

# Working the board

## When to use

Use this skill to track several changes to one project as cards, to let moving
a card start a build, or to find out what is stuck. For a single change with no
tracking, use `shipping-attempts`.

## Steps: plan work

1. Call `get_board` with the project id. Read the stages, their policy fields,
   and each card's latest attempt. Use `get_overview` to see every project at
   once.
2. Create one card per change with `create_work_item`: `project_id`,
   `board_stage_id`, `title`, and a `description`. The description becomes the
   attempt prompt. The title is used only when the description is empty. Write
   the description as a prompt (see `shipping-attempts`).
3. Create cards in a stage that does not auto-start (the seeded `Backlog`) to
   queue them for review. Creating a card in an auto-start stage queues an
   attempt immediately.
4. Start a card with `move_work_item` into an auto-start stage, or with
   `start_work_item`. Both reset the retry budget.
5. Follow progress with `get_board`, or `get_work_item` for one card and its
   attempts. Use `wait_for_attempt` on a linked attempt id to block.

## Steps: design stages

1. Seeded stages are `Backlog`, `In progress`, and `Done`. Only `In progress`
   auto-starts. It routes success to `Done` and retries up to 3 times.
2. Add a stage with `create_stage`: `name`, `auto_start`,
   `on_success_stage_id`, `max_retries` (default 3), `position`. Change one
   with `update_stage`. Set `on_success_stage_id` to `null` to clear it.
3. A success target must be a stage in the same project and must not close a
   cycle. The tool refuses a cycle and names it.
4. Remove a stage with `delete_stage` only when it is empty and not the last
   stage. Deleting clears success targets that pointed at it.

Details are in [stage routing](references/stage-routing.md).

## Steps: triage

1. Call `get_board` and look for cards whose latest attempt is `failed`.
2. Call `get_work_item` for the card. Read its attempts and the newest error.
3. Load `diagnosing-failures` to pick the next action.
4. After a fix, call `start_work_item` to run the card again. It resets the
   retry budget.
5. A card that is moving through `queued` to `deployed` needs no action.

## Rules

- One card has at most one active attempt. `start_work_item` on a card with an
  active attempt fails with a conflict. `delete_work_item` also refuses it.
- A manual move wins. If you move a card while its attempt runs, the factory
  does not route or retry that card when the attempt ends.
- Retries happen in place, only in an auto-start stage, and only while the
  retry count is below `max_retries`. Then the card stays failed.
- `update_work_item` edits title, description, priority (`low`, `normal`,
  `high`, `urgent`), labels, and assignee. It does not move the card.
- Move a card only when the user wants it to start work or change place.

## Read more

- [Stage routing](references/stage-routing.md): auto-start, success targets,
  retries, and who wins.
