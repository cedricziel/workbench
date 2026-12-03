# Stage routing

How a card moves and when the factory acts.

## Stage policy fields

| Field                 | Meaning                                                     |
| --------------------- | ----------------------------------------------------------- |
| `name`                | Trimmed, not empty.                                         |
| `position`            | Order on the board. Positions renumber from zero.           |
| `auto_start`          | Entering the stage starts an attempt for the card.          |
| `on_success_stage_id` | Where the card goes when its attempt deploys. Optional.     |
| `max_retries`         | Automatic retries after a failure. Not negative. Default 3. |

## Seeded board

| Stage         | `auto_start` | Success target | `max_retries` |
| ------------- | ------------ | -------------- | ------------- |
| `Backlog`     | false        | none           | 3 (default)   |
| `In progress` | true         | `Done`         | 3             |
| `Done`        | false        | none           | 3 (default)   |

Every seeded stage has a budget of 3, the default. Only `In progress` uses it,
because retries happen only in auto-start stages.

## What starts an attempt

- Moving a card into an `auto_start` stage, when the card has no active attempt.
- Creating a card in an `auto_start` stage.
- `start_work_item`, in any stage.
- A success route into an `auto_start` stage, or a retry.

The attempt prompt is the card description, or the title when the description
is empty. The attempt records the card and the stage it started from (its
origin stage).

## What happens when the attempt ends

Rules apply only if the card is still in its origin stage. If you moved it, the
factory does nothing. A manual move wins.

On `deployed`:

1. The retry count resets to 0.
2. If the origin stage has a success target, the card moves there and the
   count resets again.
3. If the target auto-starts, a new attempt starts for the card.

On `failed`:

- If the origin stage auto-starts and the retry count is below `max_retries`,
  the count goes up by one and a new attempt starts for the same card.
- Otherwise nothing happens and the card stays failed.

## Cycles

Success targets form a graph inside the project. A self-route or any edit that
closes a cycle is refused with an error that names the cycle. A cycle would
send a card back to a stage that routes it onward forever.

## One active attempt per card

A queued or running attempt blocks a second start. A move into an auto-start
stage then only moves the card. `start_work_item` returns a conflict.
`delete_work_item` is refused.

## Resets

`move_work_item` and `start_work_item` reset the retry count. Automatic
routing and retries do not reset it, except on success as described above.

## Design patterns

- Review gate: `In progress` routes success to a `Review` stage that does
  not auto-start. A person reviews the card and moves it to `Done`.
- Cheap retries: keep `max_retries` low (1 to 3) for prompts you have not
  tested. A failing prompt repeats the same error.
- No automation: set `auto_start` false everywhere and use `start_work_item`.
