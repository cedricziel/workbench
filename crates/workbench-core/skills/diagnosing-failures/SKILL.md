---
name: diagnosing-failures
description: "Find out why an attempt or board card failed from its logs and stage, and decide whether to retry, rewrite the prompt, or change code."
---

Read the failed attempt with `get_attempt` and look at its stage and logs. For a board card, use `get_work_item`.

Decide whether to retry, rewrite the prompt and call `submit_attempt` again, or change the code in a workspace.
