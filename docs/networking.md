# Private HTTPS ingress

Keep the receiver on a **literal loopback address**, normally `127.0.0.1:8787`,
behind private HTTPS. Transport privacy and model inference location are
separate decisions: a local CLI can still send content to a cloud provider.

## Reuse a suitable trusted VPN

The sending device must resolve and reach a private HTTPS DNS hostname with
trusted TLS and access limited to intended senders. Configure the authorized
reverse proxy to preserve exact body bytes, methods, operation paths,
authorization/signature headers and audio range/digest headers. Disable
credential/body logging and body transformations. V4 rejects content encoding;
JSON and chunks are bounded to 1 MiB with a 15-second body timeout.

Aurora's endpoint is the **receiver base**, not an individual webhook route:

```text
https://<machine>.<tailnet>.ts.net:8443
```

V4 appends `/v4/check`, `/v4/sessions` and subsequent operation paths.
A configured ingress base prefix is transport-only: strip it once before
application routing. The signed canonical route starts at `/v4`; do not
derive it from forwarded headers. Preserve canonical paths without queries,
encoding aliases, duplicate/trailing slashes or dot components.
See [V4 paths and authentication](webhook-v4.md).

## Tailscale Serve when private ingress is needed

Obtain permission before installation, sign-in, device registration, HTTPS or
tailnet policy changes. Authenticate both the host and actual sending device,
approve OS VPN permissions, and enable MagicDNS/HTTPS as authorized.
Choose a nonsensitive hostname before certificate issuance: its full name
appears in public Certificate Transparency logs, though the body stays private.

Inspect routes before changing Serve; never reset or overwrite another service:

```sh
tailscale serve status
```

If HTTPS 443 is unused and authorized:

```sh
tailscale serve --bg --https=443 http://127.0.0.1:8787
tailscale serve status
```

Otherwise choose a checked-free HTTPS port, such as 8443, using `--https=8443`.
If the backend port is occupied, review/apply a free loopback receiver port
offline and use the matching proxy target. Copy the **actual reported hostname
and port**; never guess a URL or substitute a custom hostname without TLS setup.

Have the authorized administrator restrict the selected HTTPS port to intended
identities/devices. Grants are additive: a narrow grant does not override broad
rules. Review the entire effective policy. The backend stays loopback-only.
**Never use Funnel, a public tunnel/bind or weaker URL validation as a fallback.**
Serve is private; Funnel is public, and the last mode configured on a port
determines exposure.

## Verify the intended path

`GET /healthz` is health only. An authenticated empty `POST /v4/check` returns
ready without session/replay/media writes or destination work. It does not
qualify a phone or activate Business delivery. A 405 suggests method/route
mismatch; a 401 on the correct route calls for checking credentials/proof,
canonical target, exact body and timestamp, not disabling verification or
blindly rotating the app key. Follow the [V4 error meanings](webhook-v4.md).

An accepted HTTPS DNS URL or loopback check is not actual Aurora/device/VPN
proof. When authorized, test each intended sending platform on its actual VPN
with Send test, then a deliberate fictional recording. Business qualification
and activation remain separate controlled steps.

## Availability and limits

Keep the host awake, receiver supervised, VPN connected and node credentials
valid. `--bg` persists Serve settings; it does not start/supervise the receiver
or change power policy. macOS login/reboot behavior and Linux service behavior
need deployment-specific validation; there is no universal unattended recipe.
No service, account or power configuration is installed automatically.

Tailscale is encrypted private transport, **not offline delivery**. Packets may
cross the internet or encrypted DERP relays. It is not a model sandbox or a
promise that no third-party infrastructure is involved.

## Primary references

- [Serve](https://tailscale.com/docs/reference/tailscale-cli/serve) and
  [Funnel](https://tailscale.com/docs/features/tailscale-funnel).
- [MagicDNS](https://tailscale.com/docs/features/magicdns),
  [HTTPS and certificate transparency](https://tailscale.com/docs/how-to/set-up-https-certificates).
- [Grants](https://tailscale.com/docs/reference/syntax/grants),
  [tailnet policy](https://tailscale.com/docs/features/tailnet-policy-file),
  [DERP](https://tailscale.com/docs/reference/derp-servers).
- [Unattended operation](https://tailscale.com/docs/how-to/run-unattended) and
  [macOS variants](https://tailscale.com/docs/concepts/macos-variants).
