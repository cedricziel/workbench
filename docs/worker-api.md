# Worker API

Worker processes authenticate only with a worker bearer token issued by an
operator. Send `Authorization: Bearer wbw_…` to `/api/workers/v1/*`. Worker
tokens do not authenticate person API routes, MCP, or browser sessions. Person
API tokens and session cookies do not authenticate worker routes. Missing,
revoked, or wrong-surface credentials receive `401`.

## Lease lifecycle

`POST /api/workers/v1/leases` leases the next eligible attempt. The response is
`200` with a lease and attempt, or both values set to `null` when the queue is
empty. The lease includes its UUID, worker UUID, expiry, and monotonically
increasing fencing value.

The full response follows the `WorkerLeaseResponse` schema in `/openapi.json`;
its `attempt` value is a complete `Attempt` object. The response also includes
`source_archive`, a base64-encoded gzip tar snapshot without `.git`, and
`source_digest`, the SHA-256 digest of the compressed snapshot. The archive
contains `workbench-attempt.json` with the attempt input. Heartbeat every 20
seconds with `POST /api/workers/v1/leases/{lease_id}/heartbeat` and a JSON body
containing `attempt_id` and `fencing_value`. The control plane extends the
90-second lease and returns the lease. A lease that has expired, been replaced,
or belongs to another worker returns `409`.

```json
{
  "attempt_id": "2f0cf0ad-ec83-4d54-8a46-0440a06f5521",
  "fencing_value": 4
}
```

## Reports

`POST /api/workers/v1/leases/{lease_id}/reports` accepts a validated stage and
curated log message. `stage` may remain unchanged to append a log, advance from
`specifying` to `generating`, advance from `generating` to `building`, or become
`failed`. A report may include `agent_result`; failed reports may include an
`error`.

```json
{
  "attempt_id": "2f0cf0ad-ec83-4d54-8a46-0440a06f5521",
  "fencing_value": 4,
  "stage": "generating",
  "message": "Generation completed"
}
```

The control plane timestamps accepted logs. Foreign, expired, stale, and
illegal-transition reports return `409` without changing the attempt.

## Artifact archives

Artifact uploads use `source` or `build` as `{kind}`. Send gzip tar bytes as
the request body with `Content-Type: application/gzip` and these required
headers:

- `X-Workbench-Attempt-Id`
- `X-Workbench-Fencing-Value`
- `X-Workbench-SHA256` (hex SHA-256 of the compressed request body)

The control plane checks the digest and limits both compressed and expanded
archives to 512 MiB. It rejects absolute paths, `..`, `.git`, symbolic links,
hard links, and special entries before storing the archive. Invalid archives
return `400`; stale leases return `409`.

```sh
curl -X PUT \
  -H 'Authorization: Bearer <worker-token>' \
  -H 'Content-Type: application/gzip' \
  -H 'X-Workbench-Attempt-Id: 2f0cf0ad-ec83-4d54-8a46-0440a06f5521' \
  -H 'X-Workbench-Fencing-Value: 4' \
  -H 'X-Workbench-SHA256: <sha256-of-compressed-archive>' \
  --data-binary @artifact.tar.gz \
  https://workbench.example/api/workers/v1/leases/<lease-id>/artifacts/source
```

`GET` on the same route returns artifact metadata for the active lease and
requires `attempt_id` and `fencing_value` query parameters. Accepted archive
files are stored under the artifact directory by attempt and digest.

## Release and errors

`DELETE /api/workers/v1/leases/{lease_id}` accepts `attempt_id` and
`fencing_value`, then returns `{"released": true}`. Keep the lease identity and
fencing value from the lease response on every mutation. Stale or invalid lease
operations return `409`; malformed payloads return `400`; missing artifact
metadata returns `404`.

Request and response component schemas are published in `/openapi.json` under
`WorkerLeaseRef`, `WorkerReport`, and `AttemptArtifactMetadata`.
