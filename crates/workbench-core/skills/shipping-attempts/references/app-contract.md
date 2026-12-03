# App contract

Every generated project contains `app.json` at its root. Builders and deployers
read it instead of guessing from file names.

```json
{
  "name": "coffee-shop",
  "kind": "static",
  "entry": "index.html",
  "description": "A landing page for a coffee shop"
}
```

| Field         | Required | Meaning                                              |
| ------------- | -------- | ---------------------------------------------------- |
| `name`        | yes      | App name.                                            |
| `kind`        | yes      | Runtime. `static` is the only value today.           |
| `entry`       | yes      | File to serve, relative to the project root.         |
| `description` | no       | Free text.                                           |

## What the build checks

The static builder, in the `building` stage:

- `entry` must be a relative path with plain components. An absolute path, `..`,
  or `.` fails with `invalid entry path: <entry>`.
- `entry` must be an existing file. Otherwise it fails with
  `entry <entry> not found in generated project`.
- It copies the project to a clean artifact tree and drops `.git`.

A build failure ends the attempt `failed`. The live app is not touched.

## What gets served

The deployer serves the artifact tree at the project URL
(`/apps/projects/<slug>/`). Paths with `..` and symlinks that leave the
version directory are rejected. A missing file is a `404`.

## Limits of the current agent

The built-in agent is deterministic. It writes `index.html`, `app.json`, and
`README.md`, and shows the prompt text on the page. It does not interpret the
prompt as a design brief. Planned model-backed generation will use the same
contract. Do not promise features the page cannot have: `static` means no
server code.
