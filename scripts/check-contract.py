#!/usr/bin/env python3
"""Check the sole current webhook schema/spec/examples locally, without a receiver.

Prerequisite: python -m pip install -r scripts/requirements-contract.txt
Run: python scripts/check-contract.py
Or: uv run --with 'jsonschema[format-nongpl]>=4.25.1,<5' python scripts/check-contract.py

Dependency installation is a separate development setup step. This checker never
installs packages, fetches schemas, calls a receiver, or verifies a live proof.
JSON Schema is not a replacement for the source parser or durable state machine.
"""

import base64
import copy
import hashlib
import json
from decimal import Decimal
from pathlib import Path
import re
import sys
from urllib.parse import unquote, urlsplit

try:
    from jsonschema import Draft202012Validator, FormatChecker
    from jsonschema.validators import extend
except ImportError:
    sys.exit("Contract checker requires jsonschema: python -m pip install -r scripts/requirements-contract.txt")

ROOT = Path(__file__).resolve().parents[1]
SCHEMA_PATH = ROOT / "schema/webhook.schema.json"
OPENAPI_PATH = ROOT / "schema/openapi.json"
FIXTURE_PATH = ROOT / "fixtures/webhook-v4/session.json"
FROZEN_FIXTURE_SHA256 = "c9de150c9f7dacdc49700aaba218d3532cdcb58365d3351a3cc6a4d5372a2e64"
EVENT = "40000000-0000-4000-8000-000000000001"
SESSION = "30000000-0000-4000-8000-000000000001"
ARTIFACT = "50000000-0000-4000-8000-000000000001"
HASH = "0" * 64
EMPTY_HASH = hashlib.sha256(b"").hexdigest()
META = {"event_id": EVENT, "revision": 2}


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def distinct_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"Duplicate JSON key: {key!r}")
        result[key] = value
    return result


def decimal_integer(checker, value):
    # jsonschema's default integer checker knows int/float, not exact Decimal.
    # Keep JSON Schema's mathematical-integer semantics without an f64 conversion.
    return (Draft202012Validator.TYPE_CHECKER.is_type(value, "integer")
            or isinstance(value, Decimal) and value == value.to_integral_value())


ExactDecimalValidator = extend(
    Draft202012Validator,
    type_checker=Draft202012Validator.TYPE_CHECKER.redefine("integer", decimal_integer),
)


def invalid_constant(value):
    raise ValueError(f"Non-JSON numeric constant: {value}")


def load(path):
    # Exact Decimal is essential at the safe-millisecond boundary. Reject duplicate
    # keys here because JSON Schema cannot observe them after ordinary decoding.
    return json.loads(path.read_text(encoding="utf-8"), parse_float=Decimal,
                      object_pairs_hook=distinct_object, parse_constant=invalid_constant)


def descend(value):
    yield value
    if isinstance(value, dict):
        for child in value.values():
            yield from descend(child)
    elif isinstance(value, list):
        for child in value:
            yield from descend(child)



def check_documents(schema, spec):
    Draft202012Validator.check_schema(schema)
    require(schema["$schema"] == "https://json-schema.org/draft/2020-12/schema", "Wrong schema dialect")
    require(spec["openapi"] == "3.1.0", "OpenAPI must be 3.1.0")
    require(spec["jsonSchemaDialect"] == schema["$schema"], "Schema dialect disagreement")
    require("date-time" in FormatChecker.checkers,
            "date-time assertion is unavailable: install scripts/requirements-contract.txt (format-nongpl extra)")
    require(schema.get("x-validation-limitations"), "Schema must disclose lexical/stateful limits")
    documents = {SCHEMA_PATH.resolve(): schema, OPENAPI_PATH.resolve(): spec}

    def resolve(value, owner):
        uri = urlsplit(value)
        require(not uri.scheme and not uri.netloc and not uri.query,
                f"Network/non-file reference is forbidden: {value}")
        target_path = (owner.parent / unquote(uri.path)).resolve() if uri.path else owner
        require(target_path in documents, f"Reference leaves the two contract documents: {value}")
        target = documents[target_path]
        if uri.fragment:
            require(uri.fragment.startswith("/"), f"Expected JSON Pointer: {value}")
            for token in unquote(uri.fragment)[1:].split("/"):
                token = token.replace("~1", "/").replace("~0", "~")
                target = target[int(token)] if isinstance(target, list) else target[token]
        return target

    for path, document in documents.items():
        for value in descend(document):
            if isinstance(value, dict) and "$ref" in value:
                resolve(value["$ref"], path)

    methods = {"get", "post", "put", "patch", "delete", "head", "options", "trace"}
    actual = {(method, path) for path, item in spec["paths"].items()
              for method in item if method in methods}
    expected = {
        ("post", "/v4/check"),
        ("post", "/v4/sessions"),
        ("put", "/v4/sessions/{session}/transcript"),
        ("patch", "/v4/sessions/{session}/speakers/{speaker}"),
        ("patch", "/v4/sessions/{session}/notes"),
        ("post", "/v4/sessions/{session}/notes/action-items"),
        ("patch", "/v4/sessions/{session}/notes/action-items/{item}"),
        ("delete", "/v4/sessions/{session}/notes/action-items/{item}"),
        ("post", "/v4/sessions/{session}/audio"),
        ("get", "/v4/sessions/{session}/audio"),
        ("put", "/v4/sessions/{session}/audio/chunks/{index}"),
        ("post", "/v4/sessions/{session}/audio/complete"),
    }
    require(actual == expected, f"OpenAPI route mismatch; missing={expected-actual}, extra={actual-expected}")
    operation_ids = set()
    example_defs = {}
    for method, path in sorted(actual):
        operation = spec["paths"][path][method]
        operation_id = operation["operationId"]
        require(operation_id not in operation_ids, f"Duplicate operationId {operation_id}")
        operation_ids.add(operation_id)
        require(operation.get("security"), f"Missing configured auth modes: {method} {path}")
        modes = operation.get("x-aurora-auth-modes", {})
        require(set(modes) == {"consumer", "operations"}, f"Missing auth mode details: {operation_id}")
        resolve(modes["operations"]["claims"]["$ref"], OPENAPI_PATH.resolve())
        parameter_values = [resolve(p["$ref"], OPENAPI_PATH.resolve()) if "$ref" in p else p
                            for p in operation["parameters"]]
        names = {p["name"] for p in parameter_values}
        require({"webhook-id", "webhook-timestamp", "webhook-signature"} <= names,
                f"Missing Consumer headers: {operation_id}")
        if operation_id == "uploadAudioChunk":
            require({"Content-Range", "X-Aurora-Chunk-SHA256"} <= names, "Missing chunk headers")
        placeholders = set(re.findall(r"\{([^}]+)\}", path))
        require(placeholders == {p["name"] for p in parameter_values if p["in"] == "path"},
                f"Path parameter mismatch: {operation_id}")
        if operation.get("x-aurora-empty-body"):
            require("requestBody" not in operation, f"Empty operation declares a JSON body: {operation_id}")
        else:
            body = operation["requestBody"]
            require(body["required"], f"Body must be required: {operation_id}")
            for media in body["content"].values():
                reference = media["schema"]["$ref"]
                require(reference.startswith("./webhook.schema.json#/$defs/"),
                        f"Body must reference shared schema: {operation_id}")
                definition = reference.rsplit("/", 1)[1]
                for example in media.get("examples", {}).values():
                    uri = urlsplit(example["externalValue"])
                    require(not uri.scheme and not uri.netloc and not uri.query and not uri.fragment,
                            "Examples must be offline file references")
                    example_path = (OPENAPI_PATH.parent / unquote(uri.path)).resolve()
                    require(example_path.parent == (ROOT / "examples/webhook-v4").resolve(),
                            "Example must live in current examples directory")
                    require(example_path not in example_defs or example_defs[example_path] == definition,
                            f"Conflicting example definitions: {example_path.name}")
                    example_defs[example_path] = definition
        statuses = operation["responses"]
        require("200" in statuses, f"Missing success receipt: {operation_id}")
        for status, response in statuses.items():
            if "$ref" in response:
                response = resolve(response["$ref"], OPENAPI_PATH.resolve())
            reference = response["content"]["application/json"]["schema"]["$ref"]
            require(reference.startswith("./webhook.schema.json#/$defs/"),
                    f"Response must reference shared schema: {operation_id}/{status}")
            resolve(reference, OPENAPI_PATH.resolve())
            require({"Cache-Control", "X-Content-Type-Options"} <= set(response["headers"]),
                    f"Missing protected response headers: {operation_id}/{status}")
            if status == "429":
                require(response["headers"]["Retry-After"]["schema"]["const"] == "1", "Wrong busy retry delay")
    return example_defs, len(actual)


def main():
    schema, spec = load(SCHEMA_PATH), load(OPENAPI_PATH)
    example_defs, route_count = check_documents(schema, spec)
    validators = {}
    count = 0

    def validate(definition, value, valid=True, label=""):
        nonlocal count
        if definition not in validators:
            validators[definition] = ExactDecimalValidator(
                {"$schema": schema["$schema"], "$defs": schema["$defs"],
                 "$ref": "#/$defs/" + definition}, format_checker=FormatChecker())
        errors = list(validators[definition].iter_errors(value))
        require(bool(errors) != valid,
                f"{definition}: {'unexpected rejection' if valid else 'unexpected acceptance'} ({label or repr(value)})"
                + (f": {errors[0].message}" if errors else ""))
        count += 1

    pretty_files = set((ROOT / "examples/webhook-v4").glob("*.json"))
    require(pretty_files, "No current pretty examples found")
    for path in sorted(pretty_files):
        require(path.resolve() in example_defs, f"Example has no OpenAPI schema mapping: {path.name}")
        require(len(path.read_text(encoding="utf-8").splitlines()) > 1, f"Example is not readable/pretty: {path.name}")
        validate(example_defs[path.resolve()], load(path), label=path.name)
    require(set(example_defs) <= {p.resolve() for p in pretty_files}, "OpenAPI references a missing example")
    frozen_bytes = FIXTURE_PATH.read_bytes()
    require(hashlib.sha256(frozen_bytes).hexdigest() == FROZEN_FIXTURE_SHA256,
            "Frozen compact V4 parity fixture bytes changed")
    require(load(FIXTURE_PATH) == load(ROOT / "examples/webhook-v4/session.json"),
            "Pretty session example differs from compact parity fixture")
    validate("SessionCreate", load(FIXTURE_PATH), label="frozen compact fixture")

    shell = {"version": 4, "event_id": EVENT, "session_id": SESSION, "revision": 1,
             "duration_seconds": 0}
    validate("SessionCreate", shell)
    for field in ("event_id", "session_id", "version", "revision", "duration_seconds"):
        candidate = dict(shell)
        del candidate[field]
        validate("SessionCreate", candidate, False, f"missing {field}")
    for field in ("recorded_at", "languages", "speaker_count", "speakers", "transcript", "notes", "extensions"):
        validate("SessionCreate", {**shell, field: None}, False, f"null optional {field}")
    validate("SessionCreate", {**shell, "languages": [], "speaker_count": 0,
                               "speakers": {}, "transcript": [], "notes": {}, "extensions": {}})
    for timestamp in ("2026-12-07T12:34:56Z", "2026-12-07T12:34:56.123+01:30"):
        validate("SessionCreate", {**shell, "recorded_at": timestamp})
    for timestamp in ("2026-12-07T12:34:56", "2026-02-30T12:34:56Z", "2026-12-07", "not-a-date"):
        validate("SessionCreate", {**shell, "recorded_at": timestamp}, False)
    for value in (Decimal("0"), Decimal("0.001"), Decimal("1.2300"), Decimal("1e-3"), Decimal("9007199254740.991")):
        validate("Seconds", value)
    for value in (Decimal("-0.001"), Decimal("0.0001"), Decimal("1.00001"), Decimal("9007199254740.992"), "1", None):
        validate("Seconds", value, False)
    # Explicit limitation probes: mathematical values cannot retain these raw-token
    # distinctions. The Rust parser, not JSON Schema, rejects -0 and 1.0 IDs.
    validate("Seconds", Decimal("-0"), label="schema cannot distinguish negative-zero lexeme")
    validate("PositiveId", Decimal("1.0"), label="schema integer is mathematical, not integer token syntax")
    validate("Uuid", "00000000-0000-0000-0000-000000000001")
    for value in ("00000000-0000-0000-0000-000000000000", "A0000000-0000-0000-0000-000000000001", EVENT+"\n"):
        validate("Uuid", value, False)
    for value in (1, 2147483647):
        validate("PositiveId", value)
        validate("PathId", str(value))
    for value in (0, 2147483648, -1, Decimal("1.5")):
        validate("PositiveId", value, False)
    for value in ("0", "01", "+1", "2147483648", "1\n"):
        validate("PathId", value, False)
    validate("SessionCreate", {**shell, "revision": 2}, False)
    validate("ActionRemove", {**META, "revision": 2147483648}, False)
    row = {"start": 0, "end": Decimal("0.001"), "speaker": None, "text": "  \n日本語\t"}
    validate("Turn", row)
    validate("Turn", {**row, "text": ""})
    missing_speaker = dict(row)
    del missing_speaker["speaker"]
    validate("Turn", missing_speaker, False)
    for field, value in (("speaker", 0), ("speaker", 2147483648), ("speaker", "1"), ("text", None), ("id", 1), ("end", 0)):
        validate("Turn", {**row, field: value}, False)
    overlapping = [{**row, "end": 2, "speaker": 1},
                   {**row, "start": 1, "end": 3, "speaker": 2},
                   {**row, "start": 1, "end": Decimal("1.001")}]
    validate("SessionCreate", {**shell, "duration_seconds": 3, "transcript": overlapping, "speaker_count": 2})
    validate("SessionCreate", {**shell, "transcript": [row]}, False)
    validate("SessionCreate", {**shell, "duration_seconds": 1, "speaker_count": 0,
                               "transcript": [{**row, "speaker": 1}]}, False)
    for speakers in ({"01": "Alex"}, {"0": "Alex"}, {"2147483648": "Alex"}, {"1": " \n\t\u0085"}, {"1": None}):
        validate("Speakers", speakers, False)
    validate("Speakers", {"2147483647": "  Alex  "})
    for languages in (["en", "en"], ["en_US"], [""], ["日本語"], ["a"*65], ["en\n"]):
        validate("Languages", languages, False)
    validate("Languages", ["en-US", "123", "-", "EN"])
    validate("SessionCreate", {**shell, "unknown": 1}, False)
    validate("SessionCreate", {**shell, "notes": {"unknown": "x"}}, False)
    validate("SessionCreate", {**shell, "extensions": {"unknown": {}}}, False)
    validate("SessionCreate", {**shell, "extensions": {"business.sales": None}}, False)
    for definition, patch in (("NotesPatch", {"title": None}), ("NotesPatch", {"summary": ""}),
                              ("ActionPatch", {"completed": False}), ("ActionPatch", {"text": "  "})):
        validate(definition, {**META, **patch})
    for definition in ("NotesPatch", "ActionPatch"):
        validate(definition, META, False, "empty content patch")
        validate(definition, {**META, "unknown": True}, False)
    for field in ("text", "completed"):
        validate("ActionPatch", {**META, field: None}, False)
    validate("NotesPatch", {**META, "action_items": []}, False)
    validate("ActionRemove", META)
    validate("ActionRemove", {**META, "text": "x"}, False)
    validate("ActionAdd", {**META, "id": 2147483647, "text": "", "completed": False})
    validate("SessionCreate", {**shell, "extensions": {"business.sales": {"completed": True}}}, False)
    legacy = load(ROOT / "fixtures/webhook-v4/legacy-definitions.json")
    current_defs = schema["$defs"]
    schema["$defs"] = {**current_defs, **legacy}
    validators.clear()
    validate("SessionCreate", {**shell, "extensions": {"business.sales": {"completed": True}}})
    for amount in ("0", "0.00", "9223372036854775807", "9999999999999999999.123456789"):
        validate("Sale", {"completed": True, "amount": amount, "currency": "PLN"})
    for amount in ("-1", "+1", "01", "1e3", "1.", ".1", "1.1234567890", "10000000000000000000", "1\n"):
        validate("Amount", amount, False)
    for sale in ({}, {"completed": None}, {"completed": True, "amount": "1"},
                 {"completed": True, "currency": "PLN"},
                 {"completed": False, "amount": "0", "currency": "PLN"},
                 {"completed": True, "amount": None, "currency": None},
                 {"completed": True, "amount": "1", "currency": "pln"},
                 {"completed": True, "unknown": False}):
        validate("Sale", sale, False)
    validate("Sale", {"completed": False})
    for patch in ({"completed": None, "amount": None, "currency": None},
                  {"amount": None, "currency": None}, {"completed": False},
                  {"completed": False, "amount": None, "currency": None},
                  {"amount": "1"}, {"currency": "PLN"}):
        validate("SalesPatch", {**META, **patch})
    for patch in ({"completed": None}, {"completed": None, "amount": None},
                  {"completed": None, "amount": "1", "currency": "PLN"},
                  {"amount": None}, {"currency": None}, {"amount": None, "currency": "PLN"},
                  {"completed": False, "amount": "1"}, {"amount": "01"}, {"currency": "pln"}):
        validate("SalesPatch", {**META, **patch}, False)
    schema["$defs"] = current_defs
    validators.clear()
    descriptor = {"artifact_id": ARTIFACT, "length": 1, "sha256": HASH, "media_type": "audio/mp4"}
    validate("AudioInit", descriptor)
    validate("AudioInit", {**descriptor, "length": 1099511627776, "media_type": "audio/wav"})
    for field, value in (("artifact_id", None), ("length", 0), ("length", 1099511627777),
                         ("length", Decimal("1.5")), ("sha256", "A"*64),
                         ("media_type", "audio/mpeg"), ("event_id", EVENT), ("revision", 1)):
        validate("AudioInit", {**descriptor, field: value}, False)
    receipt = {"version": 4, "session_id": SESSION, "artifact_id": ARTIFACT, "state": "complete",
               "received_bytes": 1, "length": 1, "sha256": HASH, "chunk_size": 1048576, "expires_at": None}
    validate("AudioReceipt", receipt)
    validate("AudioReceipt", {**receipt, "state": "uploading", "received_bytes": 0, "expires_at": 2000000000})
    validate("AudioReceipt", {**receipt, "state": "uploading"}, False)
    validate("AudioReceipt", {**receipt, "revision": 1}, False)
    validate("MetadataReceipt", {"version": 4, "event_id": EVENT, "session_id": SESSION,
                                 "revision": 2147483647, "body_sha256": HASH, "state": "complete"})
    check_receipt = {"version": 4, "state": "ready", "auth_mode": "operations",
                     "binding_sha256": HASH, "chunk_size": 1048576, "attribution_version": 1}
    validate("CheckReceipt", check_receipt)
    validate("CheckReceipt", {**check_receipt, "user_id": EVENT}, False)
    validate("CheckReceipt", {**check_receipt, "user_email": "employee@example.test"}, False)
    missing_attribution = dict(check_receipt)
    del missing_attribution["attribution_version"]
    validate("CheckReceipt", missing_attribution, False)
    validate("CheckReceipt", {**check_receipt, "attribution_version": 2}, False)
    consumer_ready = {**missing_attribution, "auth_mode": "consumer"}
    validate("CheckReceipt", consumer_ready)
    validate("CheckReceipt", {**consumer_ready, "attribution_version": 1}, False)
    validate("Error", {"error": "invalid"})
    validate("Error", {"error": "success"}, False)
    validate("Error400", {"error": "unauthorized"}, False)
    signature = "v4," + base64.b64encode(bytes(32)).decode("ascii")
    for value in (signature, " "+signature+"\t", " ".join([signature]*8), signature+" v4,undecodable"):
        validate("WebhookSignature", value)
    for value in (signature.replace("v4,", "v1,"), " ".join([signature]*9), signature[:-1],
                  "v4,"+"0"*64, signature+" v1,bad", "", "v4,undecodable"):
        validate("WebhookSignature", value, False)
    validate("WebhookTimestamp", "9223372036854775807")
    for value in ("01", "-0", "9223372036854775808", "1\n"):
        validate("WebhookTimestamp", value, False)
    validate("ContentRange", "bytes 0-1048575/1048577")
    for value in ("bytes 00-1/2", "bytes 0-1/*", "bytes 0-1/2\n"):
        validate("ContentRange", value, False)
    features = {key: False for key in schema["$defs"]["Features"]["required"]}
    validate("Features", features)
    validate("Features", {**features, "unknown": False}, False)
    partial_features = dict(features)
    del partial_features["recording.audio"]
    validate("Features", partial_features, False)
    validate("Features", {**features, "notes.title": None}, False)
    check_claims = {"v": 2, "contract_version": 4, "iss": "https://issuer.example.test/aurora",
                    "aud": "aurora-company-sync-local",
                    "org_id": "configured-org", "receiver_id": "configured-receiver", "method": "POST",
                    "path": "/v4/check", "body_sha256": EMPTY_HASH, "scopes": ["check"],
                    "jti": EVENT, "iat": 100, "nbf": 100, "exp": 200}
    validate("OperationsCheckClaims", check_claims)
    validate("OperationsCheckClaims", {**check_claims, "aud": "aurora-company-sync-production"}, False)
    validate("OperationsCheckClaims", {**check_claims, "receiver_id": ""}, False)
    for field, value in (("user_id", EVENT), ("user_email", "employee@example.test"), ("features", features), ("binding_sha256", HASH),
                         ("session_id", SESSION), ("event_id", EVENT), ("scopes", ["manifest"])):
        validate("OperationsCheckClaims", {**check_claims, field: value}, False)
    data_claims = {**check_claims, "path": "/v4/sessions", "body_sha256": HASH, "scopes": ["manifest"],
                   "user_id": EVENT, "user_email": "employee@example.test", "session_id": SESSION, "event_id": EVENT,
                   "features": features, "binding_sha256": HASH}
    validate("OperationsDataClaims", data_claims)
    missing_email = dict(data_claims)
    del missing_email["user_email"]
    validate("OperationsDataClaims", missing_email, False)
    for value in (None, 1, False, [], {}, "", "Employee@example.test", "employee@EXAMPLE.test",
                  " employee@example.test", "employee@example.test ", "employee@example.test\n",
                  "employee\0@example.test", "élève@example.test", "employee@example",
                  "employee@-example.test", "employee@example..test", "employee@@example.test",
                  "a" * 242 + "@example.test"):
        validate("VerifiedUserEmail", value, False)
        validate("OperationsDataClaims", {**data_claims, "user_email": value}, False)
    for value in ("employee@example.test", "employee+alias@example.test", "a" * 241 + "@example.test",
                  "a.!#$%&'*+/=?^_`{|}~-@example.test"):
        validate("VerifiedUserEmail", value)
    validate("SessionCreate", {**shell, "user_email": "employee@example.test"}, False)
    validate("OperationsDataClaims", {**data_claims, "features": partial_features}, False)
    validate("OperationsDataClaims", {**data_claims, "unknown": True}, False)
    validate("OperationsDataClaims", {**data_claims, "scopes": ["check"]}, False)
    validate("OperationsProtectedHeader", {"alg": "EdDSA", "typ": "aurora-upload+jwt", "kid": "configured-key"})
    validate("OperationsProtectedHeader", {"alg": "HS256", "typ": "aurora-upload+jwt", "kid": "x"}, False)
    for field in ("transcript", "speakers", "speaker_count", "languages"):
        validate("TranscriptReplace", {**META, "transcript": [], field: None}, False)
    validate("TranscriptReplace", {**META, "transcript": []})
    validate("ActionItems", [{"id": 1, "text": "x", "completed": False}] * 2, False)
    validate("Error", {"error": "invalid", "unknown": True}, False)
    consumer_headers = {"webhook-id": EVENT, "webhook-timestamp": "100", "webhook-signature": signature}
    validate("ConsumerHeaders", consumer_headers)
    validate("ConsumerHeaders", {**consumer_headers, "webhook-signature": signature.replace("v4,", "v1,")}, False)
    protected = base64.urlsafe_b64encode(
        b'{"alg":"EdDSA","typ":"aurora-upload+jwt","kid":"configured-key"}').decode("ascii").rstrip("=")
    payload = base64.urlsafe_b64encode(b"{}").decode("ascii").rstrip("=")
    jwt_signature = base64.urlsafe_b64encode(bytes(64)).decode("ascii").rstrip("=")
    token = f"Bearer {protected}.{payload}.{jwt_signature}"
    validate("OperationsAuthorization", token, label="lexical JWT shape, not valid authority")
    for value in (token + "=", token + ".extra", token[:-1], "Basic " + token[7:]):
        validate("OperationsAuthorization", value, False)
    audio_claims = {**data_claims, "path": f"/v4/sessions/{SESSION}/audio", "scopes": ["audio"]}
    validate("OperationsDataClaims", audio_claims)
    validate("OperationsDataClaims", {**audio_claims, "method": "GET"})
    validate("OperationsDataClaims", {**audio_claims, "scopes": ["manifest"]}, False)
    validate("OperationsDataClaims", {**data_claims, "method": "GET"}, False)
    for path in ("/v4/sessions/", "/v4/sessions?x=1", "/v4/check",
                 f"/v4/sessions/{SESSION}/unknown",
                 "/v4/sessions/00000000-0000-0000-0000-000000000000/audio"):
        validate("OperationsDataClaims", {**data_claims, "path": path}, False)
    sales_features = {**features, "business.sales": True}
    validate("OperationsDataClaims", {**data_claims, "features": sales_features, "scopes": ["manifest", "outcome"]}, False)
    schema["$defs"] = {**current_defs, **legacy}
    validators.clear()
    validate("OperationsDataClaims", {**data_claims, "features": sales_features, "scopes": ["manifest", "outcome"]})
    validate("OperationsDataClaims", {**data_claims, "features": sales_features}, False)
    sales_claims = {**data_claims, "method": "PATCH",
                    "path": f"/v4/sessions/{SESSION}/extensions/business.sales",
                    "features": sales_features, "scopes": ["manifest", "outcome"]}
    validate("OperationsDataClaims", sales_claims)
    validate("OperationsDataClaims", {**sales_claims, "scopes": ["manifest"]}, False)
    print(f"Contract OK: {route_count} documented operations, {len(pretty_files)} pretty examples, "
          f"{count} schema assertions; frozen compact fixture bytes and parity preserved.")
    print("Schema limits remain source-enforced: raw lexemes/duplicate keys, timing/order, speaker union, "
          "action identity, retained-state/revisions, digests/authentication, byte limits and audio state.")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, KeyError, ValueError, OSError) as error:
        sys.exit(f"Contract check failed: {error}")
