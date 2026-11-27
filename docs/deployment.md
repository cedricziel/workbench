# Deployment

Workbench deploys itself to **hive**, a TrueNAS SCALE box, on every push to
`main`.

```
push to main
  │
  ├─ CI: fmt, clippy, tests
  ├─ build container image
  ├─ push code.58lab.org/cedricziel/workbench:latest (+ commit sha)
  └─ POST /api/v2.0/app/id/workbench/redeploy
        │
        └─ poll app state until RUNNING → optional /api/health check
```

All deploys use the same script, locally or in CI:
[`scripts/deploy-truenas.sh`](../scripts/deploy-truenas.sh).

## Requirements

- TrueNAS SCALE **24.10 or newer** (Docker-based apps; older k3s releases are
  not supported by this path).
- An apps pool configured on hive.
- A Forgejo Actions runner with Docker available and the `ubuntu-latest` label
  (change `runs-on` in `.forgejo/workflows/ci.yml` to match your runner).
- The Forgejo container registry at `code.58lab.org` (already reachable).

## One-time setup

### 1. Registry credentials

Create a Forgejo token with `write:package` for the account that owns the
repository. Add these repository secrets (Settings → Actions → Secrets):

| Secret           | Value                       |
| ---------------- | --------------------------- |
| `REGISTRY_USER`  | Forgejo username.           |
| `REGISTRY_TOKEN` | Token with `write:package`. |

The workflow pushes `code.58lab.org/<owner>/<repo>:latest` and `:<commit-sha>`.

If the package is private, hive must authenticate to pull it: in TrueNAS, add
the registry under **Apps → Configuration → Registries** (or
`app.registry.create`) with the same credentials. Making the package public
avoids this.

### 2. TrueNAS API key

In hive's UI: **Settings → API Keys → Add**, role `APPS_WRITE`. Add the
following repository secrets:

| Secret                 | Value                                                                 |
| ---------------------- | --------------------------------------------------------------------- |
| `TRUENAS_URL`          | API base, e.g. `https://hive.lan.58lab.org:8443` (no trailing slash). |
| `TRUENAS_API_KEY`      | The API key.                                                          |
| `TRUENAS_INSECURE`     | `1` if the UI uses a self-signed certificate.                         |
| `WORKBENCH_PUBLIC_URL` | Optional. Checked at `<url>/api/health` after deploy.                 |

The key is sent as `Authorization: Bearer <key>`.

### 3. Port

The app binds host port `30087` by default (`WORKBENCH_PORT` overrides it when
running the script manually). Change the workflow env or the variable if that
port is taken on hive.

## First deploy

Push to `main`, or run the **ci** workflow manually from Forgejo Actions. If the
app does not exist, the deploy script creates a custom app named `workbench`
from [`deploy/truenas/compose.yaml`](../deploy/truenas/compose.yaml) with the
image tag substituted, then waits for `RUNNING`.

Alternatively, install it once by hand: copy the compose file, replace
`__IMAGE__` with `code.58lab.org/cedricziel/workbench:latest` and `__PORT__`
with `30087`, then use **Apps → Discover → Custom App → Install via YAML**.
Later pushes still redeploy it.

The factory is then reachable at `http://<hive>:30087/`, with the MCP endpoint
at `workbench mcp` (stdio).

## Manual deploy

```sh
TRUENAS_URL=https://hive.lan.58lab.org:8443 \
TRUENAS_API_KEY=... \
IMAGE=code.58lab.org/cedricziel/workbench:latest \
scripts/deploy-truenas.sh
```

Useful optional variables: `APP_NAME` (default `workbench`), `WORKBENCH_PORT`
(default `30087`), `WORKBENCH_PUBLIC_URL`, `DEPLOY_TIMEOUT` (default 300s).

## Behavior and limits

- **Persistence:** the compose file uses the named volume `workbench-data`
  mounted at `/data`. Job history is still in memory and resets on every
  redeploy; generated apps and artifacts under `/data` survive.
- **Rollback:** each build is also tagged with its commit SHA, but the app
  runs `:latest`. Revert the commit and push to roll back.
- **Image pull failures** show up as a `CRASHED` or stuck `DEPLOYING` state;
  the script prints the app JSON and exits non-zero.
- **Compose changes** (ports, env, volumes) after the app exists are not
  applied automatically. Update the app in the TrueNAS UI or delete and let CI
  recreate it.
- **Security:** the HTTP API and MCP have no authentication. Bind it to the
  LAN or put it behind an authenticating proxy before exposing it. Generated
  apps are served from the same unauthenticated surface.

## Verifying the deploy path without hive

```sh
python3 scripts/test_deploy_truenas.py
```

This runs the deploy script against a mock TrueNAS API and asserts the create
payload, the redeploy call, authorization, and argument validation.
