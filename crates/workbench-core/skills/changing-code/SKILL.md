---
name: changing-code
description: "Change real code in a project's repository through a code workspace: open it, read and edit files, run fmt, clippy, and tests, review the diff, and publish a pull request."
---

Open a workspace with `open_workspace`, then read and edit files with `read_workspace_file` and `write_workspace_file`.

Run the project's checks with `run_workspace_check` and review the change with `get_workspace_diff`.

Publish a pull request with `publish_workspace`, then release the checkout with `close_workspace`.
