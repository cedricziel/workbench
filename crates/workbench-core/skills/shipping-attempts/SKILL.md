---
name: shipping-attempts
description: "Ship a change to a project's generated app: write the attempt prompt, submit it, wait for the build, and verify the deployment."
---

Submit one attempt per requested change with `submit_attempt`, and describe the change as a concrete prompt.

Call `wait_for_attempt` until the attempt is deployed or failed, then report the deployment URL or the error.

Read a failed attempt with `get_attempt` before you submit a corrected one.
