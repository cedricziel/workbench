# Deployment

Workbench deploys itself to **hive**, a TrueNAS SCALE box, on every push to
`main`. Hive runs TrueNAS 27, which no longer exposes the REST API, so the
deploy script drives the **hive MCP server** (JSON-RPC 2.0 over HTTPS) instead.

```
push to main
  │
  ├─ CI: fmt, clippy, tests
  ├─ build container image
  ├─ push code.58lab.org/cedricziel/workbench:<commit-sha> (+ :latest)
  ├─ read the digest the registry serves for :<commit-sha>
  └─ scripts/deploy-truenas.sh  (IMAGE=…:<commit-sha>, EXPECTED_DIGEST=<digest>) → https://hive-mcp.58lab.org/mcp
        ├─ initialize → Mcp-Session-Id
        ├─ apps(op="show")            → exists?
        ├─ apps(op="containers")      → running image, logged as the previous image
        ├─ app_pull_images(redeploy)  → poll jobs(op="show")

        │  (or, first install)
        ├─ call_method("app.create", custom_app + structured compose config)
        │        → poll job
        ├─ apps(op="show") until RUNNING
        ├─ apps(op="containers") + app.image.query → running image and
        │  digest must match IMAGE and EXPECTED_DIGEST
        └─ /api/health on WORKBENCH_PUBLIC_URL → must report EXPECTED_COMMIT
```

All deploys use the same script, locally or in CI:
[`scripts/deploy-truenas.sh`](../scripts/deploy-truenas.sh).

## Deploying sandbox workers

Run coding-agent sandboxes on a dedicated Linux host with Docker Engine and
the configured `runsc` runtime. This host is independent of the factory host;
it does not need hive or TrueNAS. The factory connects to it through
`WORKBENCH_DOCKER_API_URL`. Docker API v1.45 requires Docker Engine 26 or newer.
Production endpoints must use HTTPS unless the endpoint is loopback. This adapter
does not attach Docker bearer credentials or a client TLS identity, so protect
remote API access with network-level controls and never expose the Docker API
publicly.

Install gVisor and register its runtime with Docker. Set
`WORKBENCH_SANDBOX_RUNTIME=runsc`. Use a digest-pinned opencode image in
`WORKBENCH_SANDBOX_IMAGE`. Pre-pull that exact digest-pinned image on the Docker
host; the adapter does not pull images. Containers run as `1000:1000`. Archive
files are assigned to that uid and gid with their source mode. Unchanged files
keep their original mode after generation; changed and new files use `0644`.
Execs still use the fixed
`/usr/local/bin/opencode` entrypoint. No host paths or Docker socket are mounted.

Create a dedicated Docker network and set its name in
`WORKBENCH_SANDBOX_NETWORK`. Set
`WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS` to the model gateway and configured
Forge hosts. Apply a host firewall or egress proxy rule to that network that
allows only those destinations and denies the factory control plane, upstream
provider, and other hosts. Docker network isolation by itself does not filter
egress by destination. Keep the allowed-destination list in
`WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS` aligned with the firewall rules.

The Docker storage driver must honor per-container `StorageOpt.size` for both
app containers and sandbox disk limits. The adapters fail container creation
if the host cannot apply the configured limit. They also set CPU, memory,
process, and disk limits for each container. The sandbox wall-clock limit is
600 seconds. The attempt credential lasts 660 seconds, including a 60-second
margin for credential startup. The gateway revokes that credential as soon as
the attempt leaves `Generating`. Each `execute` call has a wall-clock timeout.
A container-level `sleep` process ends the session at the session deadline
plus a 15-second cleanup margin.

At factory startup, the adapter removes every container on the configured
Docker host labelled `workbench.sandbox=true`. Do not share that Docker host
between factory instances. The adapter attaches containers to the configured
network, but destination filtering requires a host firewall or egress proxy.

Set `WORKBENCH_SANDBOX_MODE=development` or `test` only on a development or
test worker to permit `WORKBENCH_SANDBOX_RUNTIME=runc`. The adapter emits a
warning that gVisor isolation is disabled. Production mode accepts only
`runsc`; the adapter never silently falls back.

The Docker and `runsc` integration test is opt-in and ignored by default. Set
`WORKBENCH_DOCKER_INTEGRATION=1`, configure the Docker API URL, digest-pinned
image, network name, and allowed destination list, then run it with
`cargo test -p workbench-adapters --test docker_sandbox -- --ignored`.

Generated app containers use the Docker Engine API with `runsc`, a read-only
root, no bind mounts or published host ports, dropped capabilities,
no-new-privileges, and per-instance project internal networks. Each staged
image must be addressed by `repository@sha256`. Health checks run in a
short-lived container using the operator-configured probe image pinned by
digest. The probe runs on the candidate's internal network, makes one HTTP GET
without redirects or proxies, or one TCP connection, then exits.
HTTP probes require GNU `wget` with `--no-proxy` and `--max-redirect`; TCP
probes require `nc` with `-z`. A suitable operator-built image could be
`registry.example.net/workbench/health-probe@sha256:<digest>` containing GNU
Wget and netcat-openbsd. The probe runs with bounded resources, and the app
registry credential is not sent when this image is pulled.
Apply host firewall rules that deny the factory control-plane and worker
subnets from every app network; Docker's internal network also blocks general
egress.

The runtime adapter's real-host test needs a disposable Docker host with runsc
and a digest-pinned test image that serves `/health` on port 8080 and includes
`sh` and `nc` for the network-denial probes. It also needs a digest-pinned
health probe image. Set
`WORKBENCH_RUNTIME_INTEGRATION_TESTS=1`,
`WORKBENCH_RUNTIME_TEST_DOCKER_API_URL`, `WORKBENCH_RUNTIME_TEST_IMAGE`, and
`WORKBENCH_RUNTIME_TEST_PROBE_IMAGE`; set `WORKBENCH_RUNTIME_TEST_REGISTRY_AUTH`
when the registry requires Docker's encoded registry-auth value. Run
`cargo test -p workbench-adapters --test docker_deployer_integration -- --ignored`.
Without the opt-in flag or endpoint and image settings, the test prints a
specific skip reason and returns without contacting Docker. Optional
`WORKBENCH_RUNTIME_TEST_CONTROL_PLANE_ADDRESS` and
`WORKBENCH_RUNTIME_TEST_METADATA_ADDRESS` values add TCP denial probes for
those host addresses; the test always probes the bridge gateway, Docker API
port, and a candidate on another project's network.
## Requirements

- TrueNAS SCALE with the MCP control plane, reachable at
  `https://hive-mcp.58lab.org/mcp` (override with `WORKBENCH_DEPLOY_URL`).
- An apps pool configured on hive.
- A Forgejo Actions runner with Docker available and the `ubuntu-latest` label
  (change `runs-on` in `.forgejo/workflows/ci.yml` to match your runner).
- The Forgejo container registry at `code.58lab.org` (already reachable).
- The Forgejo instance that will host generated project repositories.

## CI job images

The test job runs in `code.58lab.org/workbench/rust-ci:stable`, a stable Rust
image with `rustfmt`, `clippy`, and `git` baked in. That avoids downloading a
toolchain on every run (the runner cannot reliably reach `static.rust-lang.org`).
Rebuild it when the toolchain should move:

```sh
docker build --platform linux/amd64 \
  -f docker/rust-ci.Dockerfile \
  -t code.58lab.org/workbench/rust-ci:stable --push .
```

The job pulls it with `REGISTRY_USER`/`REGISTRY_TOKEN` from the `container`
credentials block. Checkout is a plain `git fetch` against the internal Forgejo
address, because the public host redirects git through the SSO proxy.

## One-time setup

### 1. Registry credentials

Create a Forgejo token with `write:package` for the account that owns the
repository. Add these repository secrets (Settings → Actions → Secrets):

| Secret           | Value                       |
| ---------------- | --------------------------- |
| `REGISTRY_USER`  | Forgejo username.           |
| `REGISTRY_TOKEN` | Token with `write:package`. |

The workflow pushes `code.58lab.org/<owner>/<repo>:<commit-sha>` and `:latest`.
`:latest` is for humans; the deployed app always references the SHA tag.
If the package is private, hive must authenticate to pull it: in TrueNAS, add
the registry under **Apps → Configuration → Registries** with the same
credentials. Making the package public avoids this.

### 2. TrueNAS API key

In hive's UI: **Settings → API Keys → Add**, role `APPS_WRITE`. Add:

| Secret            | Value                                                           |
| ----------------- | --------------------------------------------------------------- |
| `TRUENAS_API_KEY` | The API key. Sent as `Authorization: Bearer` to the MCP server. |

The key is only sent to `WORKBENCH_DEPLOY_URL`; it never appears in argv or
deploy logs. The MCP session is created with a JSON-RPC `initialize` call, and
the returned `Mcp-Session-Id` header is sent on every `tools/call`.

### 3. Forgejo repository access

Generated projects are repositories in the organization named by
`WORKBENCH_FORGEJO_OWNER`, at `<host>/<organization>/<prefix><slug>`.

`WORKBENCH_FORGEJO_HOST` must serve both the API and git to the workbench
container. A public Forgejo URL can work for API calls but still redirect git
requests to an SSO page; in that case use the instance's internal URL. On hive
that is `http://192.168.178.6:30142`.

That internal address is never shown to clients. Project JSON, MCP results,
event frames, and attempt logs and errors show repositories as
`<public host>/<owner>/<repo>.git` when `WORKBENCH_FORGEJO_PUBLIC_HOST` is set
(on hive `https://code.58lab.org`) and as the host-free `<owner>/<repo>`
otherwise. The public host is presentation only: cloning and the API keep using
`WORKBENCH_FORGEJO_HOST`, so a public URL that redirects git to SSO does no
harm. It is optional and not a secret; set it as a repository variable.
The redaction is a last line of defence over HTTP JSON bodies; responses with
another content type pass through untouched.
The organization must already exist — the `workbench` organization on
`code.58lab.org` is provisioned for this. Workbench always creates repositories
in that organization; there is no fallback to a personal namespace.

Create an organization token with:

- `write:organization` — create and delete repositories in the organization.
- `write:repository` — push commits to them.

Add the secrets:

| Secret                    | Value                                                                                                                      |
| ------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `WORKBENCH_FORGEJO_HOST`  | Base URL reachable from the workbench container for API and git, no trailing slash. On hive: `http://192.168.178.6:30142`. |
| `WORKBENCH_FORGEJO_OWNER` | Organization that owns generated repositories; must exist.                                                                 |
| `WORKBENCH_FORGEJO_TOKEN` | Organization token with `write:organization` and `write:repository`.                                                       |

The deploy job fails, naming each one, when any of `REGISTRY_USER`,
`REGISTRY_TOKEN`, `TRUENAS_API_KEY`, the three Forgejo secrets, or
`WORKBENCH_PUBLIC_URL` is empty, on a push to `main` and on a manual run alike.
It never skips: a green run means the commit shipped. `WORKBENCH_FORGEJO_REPO_PREFIX` is optional and defaults
to `workbench-`; set it as a repository variable if you need another prefix.

The token is passed to the container through the generated app configuration
and used by workbench's repository adapter for the Forgejo API and git push. It
is never serialized into project or attempt responses.

`WORKBENCH_FACTORY_REPOSITORY` is optional: the `owner/repo` (or URL) of the
repository workbench is built from. The app refuses to attach that repository
to a project, so an attempt cannot be pointed at workbench's own source. The
deploy job sets it to `${{ github.repository }}`; export it yourself when you
run the deploy script by hand. Unset, no repository is refused.

### 4. Model access

The console's conversation needs an OpenAI-compatible endpoint that supports
tool calling. Add:

| Secret                     | Value                                                               |
| -------------------------- | ------------------------------------------------------------------- |
| `WORKBENCH_MODEL_BASE_URL` | Base URL including the API version, e.g. `https://ai.58lab.org/v1`. |
| `WORKBENCH_MODEL`          | Model id, e.g. `deepseek-v4.1-flash`.                               |
| `WORKBENCH_MODEL_API_KEY`  | API key. Sent only to the model endpoint.                           |

`WORKBENCH_MODEL_TIMEOUT` is optional (seconds, default `60`). These secrets are
optional: without them the deploy still runs, but `/api/chat` returns `503` and
the console shows the error. The key is passed through the app configuration
and never printed by the deploy script.

### 5. Authentication with Kanidm

Workbench is an OIDC confidential client. Create it on the Kanidm instance
that serves hive:

```sh
kanidm system oauth2 create workbench "Workbench" https://workbench.example.com
kanidm system oauth2 add-redirect-url workbench \
  https://workbench.example.com/auth/callback
kanidm system oauth2 update-scope-map workbench <group> \
  openid profile email groups
kanidm system oauth2 show-basic-secret workbench
```

The landing page and redirect URL must match `WORKBENCH_AUTH_REDIRECT_URL`.
`<group>` is the Kanidm group whose members may use workbench. If you also want
RP-initiated logout, register the post-logout URL (normally the site root) as
an additional redirect URL and set
`WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL`. Some Kanidm versions do not publish
`end_session_endpoint`; in that case logout clears the workbench session and
returns to `/`, and Kanidm may sign the browser back in silently.

Add the secrets:

| Secret                                    | Value                                                                      |
| ----------------------------------------- | -------------------------------------------------------------------------- |
| `WORKBENCH_AUTH_ISSUER`                   | Per-client issuer, e.g. `https://idm.example.com/oauth2/openid/workbench`. |
| `WORKBENCH_AUTH_CLIENT_ID`                | `workbench` (the client name).                                             |
| `WORKBENCH_AUTH_CLIENT_SECRET`            | Output of `show-basic-secret`; never printed by the deploy script.         |
| `WORKBENCH_AUTH_REDIRECT_URL`             | `https://workbench.example.com/auth/callback`.                             |
| `WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL` | Optional site root registered with Kanidm.                                 |

Optional repository variables:

- `WORKBENCH_AUTH_SCOPES` — default `openid profile email groups`.
- `WORKBENCH_AUTH_SESSION_TTL` — default `28800` seconds.

Each project belongs to an organization. Its app URL is
`/apps/<org-slug>/<project-slug>/`, and its project slug is unique inside that
organization. The person who creates an organization becomes its owner.
Members can read the organization and work on its projects. Admins can invite
and remove members, rename the organization, and manage its projects. Owners
can grant roles, transfer ownership, and delete the organization. A caller who
is not a member receives `404` for that organization's projects and apps.

#### Bootstrap the deploy token

After the first deploy with OIDC enabled, sign in as the account that will own
the deploy token. Create the token once with the authenticated request below.
Use the signed-in session cookie in place of `SESSION_COOKIE`.

```sh
curl -sS -X POST https://workbench.example.com/api/tokens \
  -H 'content-type: application/json' \
  -H 'cookie: workbench_session=SESSION_COOKIE' \
  -d '{"name":"factory deploy"}'
```

Save the returned `value` in your CI secret manager. The API shows the raw
token only in this response. If you lose it, create a replacement and revoke
the old token. Pass the secret as `Authorization: Bearer <token>` to the HTTP
API or HTTP MCP. This one-time `create_token` bootstrap replaces
`WORKBENCH_AUTH_API_TOKENS`, which the server no longer reads.

The TrueNAS deploy script deploys the factory itself with `TRUENAS_API_KEY`.
That credential is separate from the Workbench API token. Run the `create_token`
bootstrap after the factory deploy when CI or an MCP client needs Workbench API
access. If `WORKBENCH_AUTH` is unset, local and test deployments remain open.

### 6. Port and public URL

The app binds host port `30087` by default (`WORKBENCH_PORT` overrides it when
running the script manually). Change the workflow env or the variable if that
port is taken on hive.

`WORKBENCH_PUBLIC_URL` is required in CI: the script polls `<url>/api/health`
after the app is RUNNING and requires it to report the deployed commit (see
[Build identity](#build-identity)). Run by hand without `EXPECTED_COMMIT`, it
is optional and any HTTP 200 passes.

## First deploy

Push to `main`, or run the **ci** workflow manually from Forgejo Actions. If the
app does not exist, the script creates a custom app named `workbench` via
`call_method("app.create")` with `custom_app: true` and a structured
`custom_compose_config` object (services, volumes, image, port, environment,
healthcheck), then waits for the create job and for `RUNNING`. The same values
are mirrored in [`deploy/truenas/compose.yaml`](../deploy/truenas/compose.yaml)
for manual installs.

Alternatively, install it once by hand: copy the compose file, replace
`__IMAGE__`, `__PORT__`, the `__FORGEJO_*__` placeholders, and the
`__AUTH_*__` placeholders, then use
**Apps → Discover → Custom App → Install via YAML**. Use `""` for a Forgejo
value you want to leave unset. Later pushes redeploy it through MCP.

The factory is then reachable at `http://<hive>:30087/`, with the MCP endpoint
served by `workbench mcp` (stdio).

## Manual deploy

```sh
TRUENAS_API_KEY=... \
IMAGE=code.58lab.org/cedricziel/workbench:<commit-sha> \
EXPECTED_DIGEST=sha256:<digest the registry serves for that tag> \
WORKBENCH_FORGEJO_HOST=http://192.168.178.6:30142 \
WORKBENCH_FORGEJO_OWNER=workbench \
WORKBENCH_FORGEJO_TOKEN=... \
WORKBENCH_AUTH=oidc \
WORKBENCH_AUTH_ISSUER=https://idm.example.com/oauth2/openid/workbench \
WORKBENCH_AUTH_CLIENT_ID=workbench \
WORKBENCH_AUTH_CLIENT_SECRET=... \
WORKBENCH_AUTH_REDIRECT_URL=https://workbench.example.com/auth/callback \
scripts/deploy-truenas.sh
```

Useful optional variables: `WORKBENCH_DEPLOY_URL` (default
`https://hive-mcp.58lab.org/mcp`), `APP_NAME` (default `workbench`),
`WORKBENCH_PORT` (default `30087`), `WORKBENCH_FORGEJO_REPO_PREFIX` (default
`workbench-`), `WORKBENCH_FACTORY_REPOSITORY`, `WORKBENCH_PUBLIC_URL`, and `DEPLOY_TIMEOUT` (default 300s per
wait phase).

`EXPECTED_DIGEST` (`sha256:<64 hex>`) turns on release verification: after the
app is `RUNNING` and healthy, the script requires exactly one running
`workbench` container whose image is exactly `IMAGE`, and a local image on hive
tagged `IMAGE` whose `repo_digests` contain `<repository>@<EXPECTED_DIGEST>`.
Anything else, including an image hive does not list, fails the deploy with the
expected and actual digests and the previous image. CI always sets it; leave it
unset for a local deploy that does not need the proof. On success the script
logs `verified <image> running with digest <digest>` and, when
`GITHUB_STEP_SUMMARY` is set, writes the image, digest, and previous image
there.

## Releases

Tags are milestones, not deploy gates: pushing `vX.Y.Z` retags the existing image
and creates a release, and never deploys. See [releasing.md](releasing.md).

## Build identity

The binary is built with the commit and build time (`GIT_SHA` and `BUILD_TIME`
build arguments, `unknown` for a plain `docker build .` or `cargo build`), and
`GET /api/health` reports them:

```json
{"status":"ok","projects":1,"attempts":0,"version":"0.1.0","commit":"<40-hex sha>","built_at":"2026-12-03T19:41:10Z"}
```

MCP `server_info` and `/mcp/server-card` report `<version>+<sha7>` (for
example `0.1.0+f08fb41`), and that string is the ETag of the public JSON
documents, so clients revalidate on every new build. The image carries the OCI
labels `org.opencontainers.image.revision` (the commit) and
`org.opencontainers.image.version`; CI checks the revision label before it
pushes.

`EXPECTED_COMMIT` (40 hex, requires `WORKBENCH_PUBLIC_URL`) makes the script
poll `<url>/api/health` until it reports that commit, after the digest check.
The old container answering with another commit keeps the poll going; at
`DEPLOY_TIMEOUT` the deploy fails with `health check failed: <url> reported
<what it saw> after <n>s, expected commit <sha>; previous image was <image>`.
CI sets it to the deployed SHA, which for a rollback is the image's SHA.

After a successful deploy CI writes a commit status with context
`deploy/hive` on the deployed SHA, so what shipped is queryable:
`GET <forgejo>/api/v1/repos/<owner>/<repo>/commits/<sha>/statuses`. The live
answer to "what is running" is `GET <public url>/api/health`.

## Behavior and limits

- **Persistence:** the compose file runs a `postgres` service with the named
  volume `workbench-db` at `/var/lib/postgresql/data`, and points workbench at
  it with `WORKBENCH_DATABASE_URL`. Projects, attempts, logs, threads, and work
  items live there. Git repositories and deployment trees stay in the
  `workbench-data` volume at `/data`. Both survive image pulls and redeploys.
- **Database password:** `WORKBENCH_DATABASE_PASSWORD` sets the Postgres
  password (default `workbench`) and is interpolated into the URL. Avoid
  characters that need percent-encoding; the URL is passed as an environment
  value, never on a command line.
- **Fresh data, no migration:** workbench never imports the earlier job-based
  layout (`jobs/`, `apps/<uuid>/`, in-memory history) or a SQLite database.
  Point it at a fresh database — or remove the `workbench-db` volume — when
  upgrading from a layout that had one, and keep it fresh on rollback too.
- **Image updates:** an existing app is rewritten with the new `IMAGE` (a commit
  SHA tag in CI), then `app_pull_images` with `redeploy: true` pulls it. The
  script polls the returned job and fails if it ends `FAILED` or `ABORTED`.
  Before the rewrite it reads the running `workbench` container's image and
  logs `previous image: …`.
- **Compose changes:** `app_pull_images` only pulls images and redeploys. Port,
  environment, or volume changes after the app exists are not applied
  automatically; update the app in the TrueNAS UI or delete it and let CI
  recreate it.
- **Failure handling:** a failed create or pull job, an `apps` tool error other
  than `ENOENT`, or a `CRASHED` app state aborts the deploy non-zero. `STOPPED`
  is treated as transient while compose recreates containers.
- **Rollback:** every deploy names the commit SHA tag, and the previous image
  is logged and written to the job summary. To roll back, run the `ci` workflow
  manually (`workflow_dispatch`) with `image_sha` set to the 40-hex commit SHA
  of an earlier build. The job skips the build, checks that the tag exists in
  the registry, takes its digest as `EXPECTED_DIGEST`, and deploys through the
  same script and verification. There is no automatic rollback. The older
  binary runs against the current database, so roll back only across
  non-destructive migrations; otherwise start from a fresh database. An image
  built before the build identity has no `commit` in `/api/health`, so rolling
  back to one runs it and then fails the commit check
  (`reported no commit field`).
- **Security:** set `WORKBENCH_AUTH=oidc` before exposing the app. Without it
  the HTTP API and MCP are open, and generated apps are served from the same
  surface. Keep `TRUENAS_API_KEY`, `WORKBENCH_FORGEJO_TOKEN`,
  and `WORKBENCH_AUTH_CLIENT_SECRET` in secrets only. Store API token values as
  CI secrets. Session cookies are `Secure`; terminate TLS at the edge.

## Verifying the deploy path without hive

```sh
python3 scripts/test_deploy_truenas.py
python3 scripts/test_registry_digest.py
```

CI runs both in the `deploy-scripts` job on every event, pull requests included, and
the `deploy` job needs it.

The second script runs `registry-digest.sh` against a mock registry. The first runs the deploy script against a local mock MCP server and asserts the
initialize/session handshake, authorization header, app lookup, image pull and
job polling for an existing app, the structured `app.create` payload for a
missing app, tool-error handling, argument validation, and the digest verification (match,
mismatch, wrong container image, image absent on hive, `EXPECTED_DIGEST` unset).
