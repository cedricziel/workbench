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

## Artifact metadata

Artifact routes use `source` or `build` as `{kind}`. For now `PUT
/api/workers/v1/leases/{lease_id}/artifacts/{kind}` accepts metadata only:
`attempt_id`, `fencing_value`, a 64-character hexadecimal SHA-256 `digest`, and
non-negative `byte_size`. It returns `202` with an acknowledgement. `GET` on
the same route returns the latest metadata for that lease and requires
`attempt_id` and `fencing_value` query parameters. Archive uploads are added in
task group 5.2.

```json
{
  "attempt_id": "2f0cf0ad-ec83-4d54-8a46-0440a06f5521",
  "fencing_value": 4,
  "digest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "byte_size": 2048
}
```

## Release and errors

`DELETE /api/workers/v1/leases/{lease_id}` accepts `attempt_id` and
`fencing_value`, then returns `{"released": true}`. Keep the lease identity and
fencing value from the lease response on every mutation. Stale or invalid lease
operations return `409`; malformed payloads return `400`; missing artifact
metadata returns `404`.

Request and response component schemas are published in `/openapi.json` under
`WorkerLeaseRef`, `WorkerReport`, `ArtifactMetadataInput`, and
`AttemptArtifactMetadata`.
