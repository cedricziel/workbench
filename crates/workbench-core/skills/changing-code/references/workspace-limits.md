# Workspace limits

## Paths

Every path is relative to the checkout root.

- Absolute paths are refused: `workspace paths must be relative`.
- `..` and any component that is not a plain name are refused, except `.`.
- A path that names `.git` is refused.
- A path that resolves outside the checkout, including through a symlink, is
  refused.
- `read_workspace_file` and `write_workspace_file` need a non-empty file path.
  `list_workspace_files` accepts the root.

## Size caps

| Operation                | Cap                                                     |
| ------------------------ | ------------------------------------------------------- |
| `read_workspace_file`    | Files up to 256 KiB. Larger files are refused.          |
| `write_workspace_file`   | Content up to 1 MiB. Larger content is refused.         |
| `get_workspace_diff`     | Diff text up to 64 KiB. `truncated` is true past that.  |
| `list_workspace_files`   | 1,000 entries, depth 8. `truncated` is true past that.  |
| `run_workspace_check`    | Last 32 KiB of output. `truncated` is true past that.   |

Reads refuse binary files (a file containing a NUL byte) and non-UTF-8 files.
Listings skip symlinks and `.git`. The status list in a diff is also capped at
1,000 entries.

If a listing is truncated, list a subdirectory. If a file is over 256 KiB,
you cannot read it through the workspace.

## Delete

`delete_workspace_file` removes a file or an empty directory. A non-empty
directory is refused. Delete its files first.

## Checks

`run_workspace_check` runs one fixed command with a scrubbed environment.

| `check`  | Command                                                  |
| -------- | -------------------------------------------------------- |
| `fmt`    | `cargo fmt --all -- --check`                             |
| `clippy` | `cargo clippy --workspace --all-targets -- -D warnings`  |
| `test`   | `cargo test --workspace`                                 |

- Any other `check` value is refused.
- The result has `check`, `exit_code`, `output`, `truncated`, `timed_out`, and
  `duration_ms`. `exit_code` 0 means pass.
- A check is killed after ten minutes. Then `timed_out` is true.
- The child process sees only `PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`, and
  `TERM`. Server secrets are absent. A test that needs a database URL or a token
  from the environment fails here.
- Build output goes outside the checkout, so it cannot end up in a commit.
- These are cargo commands. They fit a Rust workspace. In another kind of
  repository they fail, and you cannot run other commands.

## Lifecycle

- `open_workspace` is idempotent while the workspace is open.
- If the checkout directory has disappeared, the next operation recreates it
  from the repository. Uncommitted edits in the lost checkout are gone.
- `close_workspace` removes the checkout. Closing twice succeeds.
- `get_workspace_diff` compares against the base commit and returns
  `{ status, diff, truncated }`. It commits and discards nothing.
