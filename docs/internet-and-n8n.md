# Internet / Render Hosting and n8n Outbound Webhook

`aurora-webhook` supports both private Tailscale Serve installs (`127.0.0.1:8787`, default) and internet-exposed PaaS/container deployments (such as Render, Fly.io, Cloud Run, or a Linux host behind Caddy/nginx).

## 1. Hosting modes

### Private Tailscale Serve (default)
Keep `"listen": "127.0.0.1:8787"` (no `allow_non_loopback_listen`). Expose the loopback listener privately over Tailscale Serve.

### Public HTTPS / Render / Docker
Set these fields in your downloaded `config.json`:

```json
{
  "listen": "0.0.0.0:8787",
  "allow_non_loopback_listen": true,
  "listen_port_from_env": true,
  "data_dir": "/var/lib/aurora/data",
  "consumer_enabled": false
}
```

- When `listen_port_from_env` is `true` and `PORT` is set (for example Render's `PORT=10000`), the receiver binds to `0.0.0.0:$PORT`.
- Always front the receiver with TLS termination (Render's managed HTTPS, Caddy, or nginx) that preserves canonical paths, exact raw request bytes, `Authorization`, `Content-Range`, and `X-Aurora-Chunk-Sha256` headers without compression or rewriting.
- **Render Persistent Disk required:** SQLite and optional audio media require persistent storage. Attach a Render Persistent Disk mounted at `/var/lib/aurora` (with `data_dir: "/var/lib/aurora/data"`), run a single instance, and mount your downloaded `config.json` as a Render Secret File at `/etc/secrets/config.json`.
- **Container startup:** The official `Dockerfile` runs as an unprivileged user (`aurora`, UID 10001). On Render, set the Docker command to:
  ```sh
  --config /etc/secrets/config.json serve --apply-approved
  ```
- **Admission staging:** Set `"admission_mode": "health_only"` (health only), `"qualification_only"` (allows authenticated `POST /v4/check` while holding data uploads with HTTP 503), or `"active"` (default, full V4 admission).
- **Optional prefix stripping:** If your reverse proxy serves the receiver under a fixed path prefix (for example `/company-sync`), set `"ingress_base_path": "/company-sync"`. The receiver strips that exact prefix once while verifying signed canonical `/v4/...` paths.

## 2. Durable outbound webhook for n8n

Operations V4 supports an opt-in, durable SQLite outbox (`webhook_v4.outbound_webhook`) that forwards each newly accepted V4 metadata event (including verified `org_id`, `user_id`, and `verified_user_email`) to your HTTPS n8n webhook:

```json
"outbound_webhook": {
  "enabled": true,
  "url": "https://n8n.your-company.com/webhook/aurora-v4",
  "secret_env": "N8N_WEBHOOK_SECRET",
  "timeout_seconds": 15,
  "max_attempts": 8
}
```

Set `N8N_WEBHOOK_SECRET` (at least 16 bytes; never prefixed with `AURORA_`) in your environment or `.env` file.

### Security and delivery guarantees
- **Atomic outbox:** Each delivery intent is committed in the same SQLite transaction as the accepted V4 event and dispatched after commit. Duplicate uploads never create a second intent; `POST /v4/check` and audio routes never trigger outbound webhooks.
- **Signed JSON envelope:** Every outbound `POST` carries `X-Aurora-Delivery-Id`, `X-Aurora-Event-Id`, `X-Aurora-Session-Id`, `X-Aurora-Revision`, `X-Aurora-Attempt`, `X-Aurora-Timestamp`, and `X-Aurora-Signature: sha256=<hex>`, signed with `HMAC-SHA256(N8N_WEBHOOK_SECRET, "<timestamp>.<raw_body>")`.
- **SSRF & redirect protection:** Targets must use `https://`, resolve exclusively to public IPs, and never redirect.
- **Retention & erasure:** Deleting or expiring a session cancels pending outbound intents immediately.
- **At-least-once delivery:** Deduplicate in n8n using `delivery_id` or `event_id`.

### Envelope shape

```json
{
  "schema_version": 1,
  "delivery_id": "50000000-0000-4000-8000-000000000001",
  "event_id": "40000000-0000-4000-8000-000000000001",
  "session_id": "30000000-0000-4000-8000-000000000001",
  "revision": 1,
  "method": "POST",
  "path": "/v4/sessions",
  "body_sha256": "...",
  "received_at": 1733600000,
  "verified_owner": {
    "auth_mode": "operations",
    "receiver_id": "...",
    "org_id": "...",
    "user_id": "..."
  },
  "verified_user_email": "alice@your-company.com",
  "payload": { "...": "exact accepted V4 JSON body" }
}
```

### Verifying signatures in n8n (Code node)

Configure your n8n Webhook node with **Raw Body** enabled, then verify before processing:

```js
const crypto = require('crypto');
const secret = $env.N8N_WEBHOOK_SECRET;
const ts = $json.headers['x-aurora-timestamp'];
const sig = $json.headers['x-aurora-signature'] || '';
const raw = $binary ? Buffer.from($binary.data.data, 'base64') : Buffer.from(JSON.stringify($json.body));
const expected = 'sha256=' + crypto.createHmac('sha256', secret).update(`${ts}.`).update(raw).digest('hex');
if (!crypto.timingSafeEqual(Buffer.from(sig), Buffer.from(expected))) {
  throw new Error('Invalid Aurora outbound webhook signature');
}
return items;
```
