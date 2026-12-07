#!/usr/bin/env python3
"""Send the bundled fictional recording, or an authenticated no-write check."""
import argparse
import base64
import binascii
import hashlib
import hmac
import json
import os
from pathlib import Path
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def canonical_uuid(value):
    try:
        parsed = uuid.UUID(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("Use a canonical lowercase non-nil UUID") from error
    if not parsed.int or str(parsed) != value:
        raise argparse.ArgumentTypeError("Use a canonical lowercase non-nil UUID")
    return value


def receiver_base(value):
    try:
        target = urllib.parse.urlsplit(value)
        _ = target.port
    except ValueError as error:
        raise argparse.ArgumentTypeError("Use a valid receiver base URL") from error
    if (not target.hostname or target.username is not None or target.password is not None
            or "?" in value or "#" in value or target.scheme not in ("http", "https")
            or (target.scheme == "http" and target.hostname not in ("127.0.0.1", "::1"))
            or "%" in target.path or "//" in target.path
            or any(part in (".", "..") for part in target.path.split("/"))):
        raise argparse.ArgumentTypeError(
            "Use loopback HTTP or approved private HTTPS, with an optional base prefix only")
    return value.rstrip("/")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--url", type=receiver_base, default="http://127.0.0.1:8787",
                        help="Receiver base URL, not a per-operation path")
    parser.add_argument("--test", action="store_true", help="Empty POST /v4/check; never dispatch")
    parser.add_argument("--event-id", type=canonical_uuid,
                        default="40000000-0000-4000-8000-000000000001")
    parser.add_argument("--session-id", type=canonical_uuid,
                        default="30000000-0000-4000-8000-000000000001")
    args = parser.parse_args()
    secret = os.environ.get("AURORA_WEBHOOK_SECRET", "")
    if secret.startswith("whsec_"):
        secret = secret[6:]
    try:
        key = base64.b64decode(secret, validate=True)
    except (ValueError, binascii.Error):
        parser.error("AURORA_WEBHOOK_SECRET must be base64")
    if len(key) != 32:
        parser.error("AURORA_WEBHOOK_SECRET must decode to 32 bytes")

    path = "/v4/check" if args.test else "/v4/sessions"
    if args.test:
        body = b""
    else:
        fixture = Path(__file__).resolve().parent.parent / "fixtures/webhook-v4/session.json"
        event = json.loads(fixture.read_text(encoding="utf-8"))
        event["event_id"] = args.event_id
        event["session_id"] = args.session_id
        body = json.dumps(event, sort_keys=True, ensure_ascii=False,
                          separators=(",", ":")).encode("utf-8")
    stamp = str(int(time.time()))
    digest = hashlib.sha256(body).hexdigest()
    preimage = "\n".join(("aurora-webhook-v4", "POST", path, digest, args.event_id, stamp))
    signature = base64.b64encode(hmac.new(key, preimage.encode("utf-8"), hashlib.sha256).digest())
    headers = {
        "webhook-id": args.event_id,
        "webhook-timestamp": stamp,
        "webhook-signature": "v4," + signature.decode("ascii"),
    }
    token = os.environ.get("AURORA_BEARER_TOKEN")
    if token:
        headers["Authorization"] = "Bearer " + token
    if not args.test:
        headers["Content-Type"] = "application/json"
    request = urllib.request.Request(args.url + path, None if args.test else body, headers, method="POST")
    try:
        with urllib.request.build_opener(NoRedirect).open(request, timeout=15) as response:
            print("Synthetic check HTTP" if args.test else "Synthetic recording HTTP", response.status)
    except urllib.error.HTTPError as error:
        print("Synthetic request HTTP", error.code)
        raise SystemExit(1)
    except urllib.error.URLError:
        print("Synthetic delivery failed; check the approved base URL and connectivity")
        raise SystemExit(1)


if __name__ == "__main__":
    main()
