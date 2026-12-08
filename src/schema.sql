-- Current receiver storage. Created once for a new, empty inbox.

CREATE TABLE metadata(key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE configurations(digest TEXT PRIMARY KEY, snapshot TEXT NOT NULL, approved_at INTEGER NOT NULL) STRICT;
CREATE TABLE events(
 sequence INTEGER PRIMARY KEY AUTOINCREMENT,
 receipt_id TEXT NOT NULL UNIQUE,
 event_id TEXT NOT NULL UNIQUE,
 meeting_id TEXT,
 received_at INTEGER NOT NULL,
 expires_at INTEGER NOT NULL,
 metadata_expires_at INTEGER NOT NULL CHECK(metadata_expires_at >= expires_at),
 test INTEGER NOT NULL CHECK(test IN (0,1)),
 disposition TEXT NOT NULL CHECK(disposition IN ('received','held','deleted','expired')),
 digest TEXT NOT NULL,
 raw BLOB,
 CHECK(raw IS NULL OR length(raw) <= 8388608)
) STRICT;
CREATE INDEX events_expiry ON events(expires_at) WHERE raw IS NOT NULL;
CREATE INDEX events_metadata_expiry ON events(metadata_expires_at);
CREATE INDEX events_meeting ON events(meeting_id,received_at DESC,sequence DESC);
CREATE INDEX events_received ON events(received_at,sequence);
CREATE TRIGGER immutable_receipt BEFORE UPDATE OF receipt_id,event_id,digest,received_at,expires_at,metadata_expires_at ON events
BEGIN SELECT RAISE(ABORT,'immutable receipt'); END;
CREATE TRIGGER immutable_raw BEFORE UPDATE OF raw ON events
WHEN NEW.raw IS NOT NULL AND (OLD.raw IS NULL OR NEW.raw != OLD.raw)
BEGIN SELECT RAISE(ABORT,'immutable payload'); END;
CREATE TABLE deliveries(
 delivery_id TEXT PRIMARY KEY,
 receipt_id TEXT NOT NULL REFERENCES events(receipt_id) ON DELETE CASCADE,
 destination_id TEXT NOT NULL,
 destination_revision TEXT NOT NULL,
 destination_json TEXT NOT NULL,
 generation INTEGER NOT NULL CHECK(generation >= 0),
 state TEXT NOT NULL CHECK(state IN ('pending','running','completed','handed_off','needs_review','expired','deleted')),
 due_at INTEGER NOT NULL,
 attempts INTEGER NOT NULL DEFAULT 0,
 attempt_id TEXT,
 code TEXT,
 external_id TEXT,
 submission_state TEXT NOT NULL DEFAULT 'not_started' CHECK(submission_state IN ('not_started','in_flight','not_admitted','admitted','completed','unknown')),
 result BLOB CHECK(result IS NULL OR length(result) <= 65536),
 result_reserve INTEGER NOT NULL DEFAULT 65536 CHECK(result_reserve IN (0,65536)),
 UNIQUE(receipt_id,destination_id,generation)
) STRICT;
CREATE INDEX deliveries_due ON deliveries(state,due_at,destination_id);
CREATE INDEX deliveries_receipt ON deliveries(receipt_id);
CREATE UNIQUE INDEX one_running_per_destination ON deliveries(destination_id) WHERE state='running';
CREATE TABLE plans(plan_id TEXT PRIMARY KEY, serialized TEXT NOT NULL, approve_before INTEGER NOT NULL, applied INTEGER NOT NULL DEFAULT 0 CHECK(applied IN (0,1))) STRICT;
CREATE INDEX plans_expiry ON plans(approve_before);
CREATE TABLE usage_counters(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 logical_bytes INTEGER NOT NULL CHECK(logical_bytes>=0),
 records INTEGER NOT NULL CHECK(records>=0),
 pending INTEGER NOT NULL CHECK(pending>=0),
 running INTEGER NOT NULL CHECK(running>=0),
 plans INTEGER NOT NULL CHECK(plans>=0)
) STRICT;
INSERT INTO usage_counters VALUES(1,12288,0,0,0,0);
CREATE TRIGGER usage_event_insert AFTER INSERT ON events BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+4096+coalesce(length(NEW.raw),0),records=records+1 WHERE singleton=1;
END;
CREATE TRIGGER usage_event_delete AFTER DELETE ON events BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes-4096-coalesce(length(OLD.raw),0),records=records-1 WHERE singleton=1;
END;
CREATE TRIGGER usage_event_payload AFTER UPDATE OF raw ON events BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+coalesce(length(NEW.raw),0)-coalesce(length(OLD.raw),0) WHERE singleton=1;
 UPDATE deliveries SET result_reserve=0 WHERE receipt_id=NEW.receipt_id AND NEW.raw IS NULL AND result_reserve!=0;
END;
CREATE TRIGGER usage_delivery_insert AFTER INSERT ON deliveries BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+4096+length(CAST(NEW.destination_json AS BLOB))+NEW.result_reserve,
 pending=pending+(NEW.state IN ('pending','running')),running=running+(NEW.state='running') WHERE singleton=1;
END;
CREATE TRIGGER usage_delivery_delete AFTER DELETE ON deliveries BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes-4096-length(CAST(OLD.destination_json AS BLOB))-OLD.result_reserve,
 pending=pending-(OLD.state IN ('pending','running')),running=running-(OLD.state='running') WHERE singleton=1;
END;
CREATE TRIGGER usage_delivery_update AFTER UPDATE OF destination_json,result_reserve,state ON deliveries BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+length(CAST(NEW.destination_json AS BLOB))-length(CAST(OLD.destination_json AS BLOB))+NEW.result_reserve-OLD.result_reserve,
 pending=pending+(NEW.state IN ('pending','running'))-(OLD.state IN ('pending','running')),
 running=running+(NEW.state='running')-(OLD.state='running') WHERE singleton=1;
END;
CREATE TRIGGER usage_plan_insert AFTER INSERT ON plans BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+4096+length(CAST(NEW.serialized AS BLOB)),plans=plans+1 WHERE singleton=1;
END;
CREATE TRIGGER usage_plan_delete AFTER DELETE ON plans BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes-4096-length(CAST(OLD.serialized AS BLOB)),plans=plans-1 WHERE singleton=1;
END;
CREATE TRIGGER usage_plan_update AFTER UPDATE OF serialized ON plans BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+length(CAST(NEW.serialized AS BLOB))-length(CAST(OLD.serialized AS BLOB)) WHERE singleton=1;
END;
CREATE TRIGGER usage_config_insert AFTER INSERT ON configurations BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+4096+length(CAST(NEW.snapshot AS BLOB)) WHERE singleton=1;
END;
CREATE TRIGGER usage_config_delete AFTER DELETE ON configurations BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes-4096-length(CAST(OLD.snapshot AS BLOB)) WHERE singleton=1;
END;
CREATE TRIGGER usage_config_update AFTER UPDATE OF snapshot ON configurations BEGIN
 UPDATE usage_counters SET logical_bytes=logical_bytes+length(CAST(NEW.snapshot AS BLOB))-length(CAST(OLD.snapshot AS BLOB)) WHERE singleton=1;
END;
CREATE VIEW receipt_metadata AS
 SELECT sequence,receipt_id,event_id,meeting_id,received_at,expires_at,metadata_expires_at,test,digest,
 CASE WHEN disposition='deleted' THEN 'deleted' WHEN expires_at<=unixepoch() THEN 'expired' ELSE disposition END AS disposition,
 raw IS NOT NULL AND expires_at>unixepoch() AS payload_available
 FROM events;
CREATE VIEW delivery_metadata AS
 SELECT d.delivery_id,d.receipt_id,e.event_id,d.destination_id,d.destination_revision,d.generation,
 CASE WHEN e.disposition='deleted' THEN 'deleted' WHEN e.expires_at<=unixepoch() THEN 'expired' ELSE d.state END AS state,
 d.due_at,d.attempts,d.code,e.expires_at,d.submission_state,d.external_id
 FROM deliveries d JOIN events e USING(receipt_id);

CREATE TABLE enterprise_sessions (
    org_id TEXT NOT NULL,
    receiver_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    latest_revision INTEGER NOT NULL CHECK (latest_revision BETWEEN 1 AND 2147483647),
    PRIMARY KEY (org_id, receiver_id, session_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE enterprise_receipts (
    event_id TEXT PRIMARY KEY NOT NULL,
    org_id TEXT NOT NULL,
    receiver_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision BETWEEN 1 AND 2147483647),
    manifest_sha256 TEXT NOT NULL CHECK (length(manifest_sha256) = 64),
    manifest BLOB,
    outcome TEXT CHECK (outcome IN ('won', 'not_won', 'unknown', 'skipped')),
    storage_id TEXT UNIQUE CHECK (length(storage_id) = 32),
    artifact_id TEXT,
    audio_sha256 TEXT CHECK (length(audio_sha256) = 64),
    audio_length INTEGER NOT NULL CHECK (audio_length >= 0),
    received_bytes INTEGER NOT NULL DEFAULT 0 CHECK (received_bytes BETWEEN 0 AND audio_length),
    state TEXT NOT NULL CHECK (state IN ('uploading', 'complete', 'expired')),
    admitted_at INTEGER NOT NULL,
    completed_at INTEGER,
    expires_at INTEGER NOT NULL,
    purge_at INTEGER NOT NULL CHECK (purge_at > expires_at),
    completed_ttl INTEGER NOT NULL CHECK (completed_ttl > 0),
    payload_bytes INTEGER NOT NULL CHECK (payload_bytes >= 0),
    FOREIGN KEY (org_id, receiver_id, session_id)
        REFERENCES enterprise_sessions (org_id, receiver_id, session_id),
    UNIQUE (org_id, receiver_id, session_id, revision),
    CHECK ((state = 'expired') = (manifest IS NULL)),
    CHECK (state != 'expired' OR outcome IS NULL),
    CHECK (state != 'uploading' OR (audio_length > 0 AND completed_at IS NULL)),
    CHECK (state != 'complete' OR (received_bytes = audio_length AND completed_at IS NOT NULL)),
    CHECK (state = 'expired' OR payload_bytes = length(manifest) + audio_length),
    CHECK (payload_bytes >= audio_length),
    CHECK (
        (audio_length = 0 AND storage_id IS NULL AND artifact_id IS NULL AND audio_sha256 IS NULL)
        OR (audio_length > 0 AND storage_id IS NOT NULL AND artifact_id IS NOT NULL AND audio_sha256 IS NOT NULL)
    )
) STRICT;

CREATE INDEX enterprise_live_expiry ON enterprise_receipts (expires_at) WHERE state != 'expired';
CREATE INDEX enterprise_pending_cleanup ON enterprise_receipts (event_id) WHERE state = 'expired' AND payload_bytes > 0;
CREATE INDEX enterprise_tombstone_expiry ON enterprise_receipts (purge_at) WHERE state = 'expired' AND payload_bytes = 0;
CREATE UNIQUE INDEX enterprise_one_upload ON enterprise_receipts (org_id, receiver_id, session_id) WHERE state = 'uploading';

-- A proof may first be used before its event exists, and its independent expiry
-- must survive deletion of any associated event. No user identifiers are stored here.
CREATE TABLE enterprise_replay (
    jti TEXT PRIMARY KEY NOT NULL,
    binding BLOB NOT NULL CHECK (length(binding) = 32),
    expires_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX enterprise_replay_expiry ON enterprise_replay (expires_at);

CREATE TABLE enterprise_usage (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    payload_bytes INTEGER NOT NULL CHECK (payload_bytes >= 0),
    unwritten_bytes INTEGER NOT NULL CHECK (unwritten_bytes BETWEEN 0 AND payload_bytes),
    records INTEGER NOT NULL CHECK (records >= 0),
    replay_records INTEGER NOT NULL CHECK (replay_records >= 0)
) STRICT;
INSERT INTO enterprise_usage VALUES (1, 0, 0, 0, 0);

CREATE TRIGGER enterprise_receipt_insert AFTER INSERT ON enterprise_receipts BEGIN
    UPDATE enterprise_usage SET
        payload_bytes = payload_bytes + NEW.payload_bytes,
        unwritten_bytes = unwritten_bytes + NEW.audio_length - NEW.received_bytes,
        records = records + 1 WHERE singleton = 1;
END;
CREATE TRIGGER enterprise_receipt_update
AFTER UPDATE OF payload_bytes, audio_length, received_bytes ON enterprise_receipts BEGIN
    UPDATE enterprise_usage SET
        payload_bytes = payload_bytes - OLD.payload_bytes + NEW.payload_bytes,
        unwritten_bytes = unwritten_bytes - (OLD.audio_length - OLD.received_bytes)
            + (NEW.audio_length - NEW.received_bytes) WHERE singleton = 1;
END;
CREATE TRIGGER enterprise_receipt_delete AFTER DELETE ON enterprise_receipts BEGIN
    UPDATE enterprise_usage SET
        payload_bytes = payload_bytes - OLD.payload_bytes,
        unwritten_bytes = unwritten_bytes - (OLD.audio_length - OLD.received_bytes),
        records = records - 1 WHERE singleton = 1;
    DELETE FROM enterprise_sessions
        WHERE (org_id, receiver_id, session_id) = (OLD.org_id, OLD.receiver_id, OLD.session_id)
        AND NOT EXISTS (
            SELECT 1 FROM enterprise_receipts
            WHERE (org_id, receiver_id, session_id) = (OLD.org_id, OLD.receiver_id, OLD.session_id)
        );
END;
CREATE TRIGGER enterprise_replay_insert AFTER INSERT ON enterprise_replay BEGIN
    UPDATE enterprise_usage SET replay_records = replay_records + 1 WHERE singleton = 1;
END;
CREATE TRIGGER enterprise_replay_delete AFTER DELETE ON enterprise_replay BEGIN
    UPDATE enterprise_usage SET replay_records = replay_records - 1 WHERE singleton = 1;
END;

-- NULL means no Enterprise identity has ever been bound in this inbox.
-- A non-NULL identity is independent of the active config and never replaced.
CREATE TABLE enterprise_identity (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    binding TEXT
) STRICT;
INSERT INTO enterprise_identity (singleton, binding) VALUES (1, NULL);

-- Applied offline under the inbox owner lock; never from the HTTP writer.
CREATE TABLE webhook_v4_identity (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    binding TEXT
) STRICT;
INSERT INTO webhook_v4_identity VALUES (1, NULL);
CREATE TRIGGER webhook_v4_identity_immutable BEFORE UPDATE OF binding ON webhook_v4_identity
WHEN OLD.binding IS NOT NULL AND NEW.binding IS NOT OLD.binding
BEGIN SELECT RAISE(ABORT, 'immutable V4 inbox identity'); END;

CREATE TABLE webhook_v4_sessions (
    session_id TEXT PRIMARY KEY NOT NULL,
    owner TEXT NOT NULL CHECK (json_valid(owner)),
    latest_revision INTEGER NOT NULL DEFAULT 0 CHECK (latest_revision BETWEEN 0 AND 2147483647),
    action_high_water INTEGER NOT NULL DEFAULT 0 CHECK (action_high_water BETWEEN 0 AND 2147483647),
    snapshot BLOB,
    state TEXT NOT NULL CHECK (state IN ('shell', 'live', 'erased')),
    admitted_at INTEGER NOT NULL,
    completed_at INTEGER,
    expires_at INTEGER,
    purge_at INTEGER,
    CHECK ((state = 'live') = (snapshot IS NOT NULL)),
    CHECK (state != 'shell' OR (latest_revision = 0 AND completed_at IS NULL)),
    CHECK (state != 'live' OR (latest_revision > 0 AND completed_at IS NOT NULL)),
    CHECK (state != 'erased' OR purge_at IS NOT NULL)
) STRICT;
CREATE INDEX webhook_v4_session_expiry ON webhook_v4_sessions (expires_at) WHERE state = 'live' AND expires_at IS NOT NULL;
CREATE INDEX webhook_v4_session_purge ON webhook_v4_sessions (purge_at) WHERE state = 'erased';
CREATE TRIGGER webhook_v4_session_identity BEFORE UPDATE OF session_id,owner,admitted_at ON webhook_v4_sessions
BEGIN SELECT RAISE(ABORT, 'immutable V4 session identity'); END;
CREATE TRIGGER webhook_v4_high_water BEFORE UPDATE OF latest_revision,action_high_water ON webhook_v4_sessions
WHEN NEW.latest_revision < OLD.latest_revision OR NEW.action_high_water < OLD.action_high_water
BEGIN SELECT RAISE(ABORT, 'V4 high water cannot decrease'); END;
CREATE TRIGGER webhook_v4_session_erasure BEFORE UPDATE OF state ON webhook_v4_sessions
WHEN OLD.state = 'erased' AND NEW.state != 'erased'
BEGIN SELECT RAISE(ABORT, 'terminal V4 session erasure'); END;
CREATE TRIGGER webhook_v4_session_deadline BEFORE UPDATE OF completed_at,expires_at ON webhook_v4_sessions
WHEN OLD.completed_at IS NOT NULL AND (NEW.completed_at IS NOT OLD.completed_at OR NEW.expires_at IS NOT OLD.expires_at)
BEGIN SELECT RAISE(ABORT, 'immutable V4 completion deadline'); END;

CREATE TABLE webhook_v4_events (
    event_id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES webhook_v4_sessions(session_id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision BETWEEN 1 AND 2147483647),
    owner TEXT NOT NULL CHECK (json_valid(owner)),
    user_email TEXT CHECK (user_email IS NULL OR length(CAST(user_email AS BLOB)) BETWEEN 1 AND 254),
    body_sha256 TEXT NOT NULL CHECK (length(body_sha256) = 64),
    method TEXT NOT NULL CHECK (method IN ('POST', 'PUT', 'PATCH', 'DELETE')),
    path TEXT NOT NULL,
    raw BLOB CHECK (raw IS NULL OR length(raw) <= 1048576),
    received_at INTEGER NOT NULL,
    UNIQUE (session_id, revision)
) STRICT;
CREATE TRIGGER webhook_v4_event_identity BEFORE UPDATE OF event_id,session_id,revision,owner,body_sha256,method,path,received_at ON webhook_v4_events
BEGIN SELECT RAISE(ABORT, 'immutable V4 event receipt'); END;
CREATE TRIGGER webhook_v4_event_raw BEFORE UPDATE OF raw ON webhook_v4_events
WHEN NEW.raw IS NOT NULL AND (OLD.raw IS NULL OR NEW.raw != OLD.raw)
BEGIN SELECT RAISE(ABORT, 'immutable V4 raw event'); END;

CREATE TABLE webhook_v4_audio (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES webhook_v4_sessions(session_id) ON DELETE CASCADE,
    artifact_id TEXT NOT NULL UNIQUE,
    user_email TEXT CHECK (user_email IS NULL OR length(CAST(user_email AS BLOB)) BETWEEN 1 AND 254),
    length INTEGER NOT NULL CHECK (length BETWEEN 1 AND 1099511627776),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    media_type TEXT NOT NULL CHECK (media_type IN ('audio/mp4', 'audio/wav')),
    storage_id TEXT NOT NULL UNIQUE CHECK (length(storage_id) = 32),
    received_bytes INTEGER NOT NULL DEFAULT 0 CHECK (received_bytes BETWEEN 0 AND length),
    reserved_bytes INTEGER NOT NULL CHECK (reserved_bytes IN (0, length)),
    state TEXT NOT NULL CHECK (state IN ('uploading', 'complete', 'expired')),
    admitted_at INTEGER NOT NULL,
    completed_at INTEGER,
    expires_at INTEGER,
    purge_at INTEGER,
    CHECK (state != 'uploading' OR (completed_at IS NULL AND expires_at IS NOT NULL)),
    CHECK (state != 'complete' OR (received_bytes = length AND completed_at IS NOT NULL)),
    CHECK (state = 'expired' OR reserved_bytes = length),
    CHECK (state != 'expired' OR purge_at IS NOT NULL)
) STRICT;
CREATE INDEX webhook_v4_audio_expiry ON webhook_v4_audio (expires_at) WHERE state != 'expired' AND expires_at IS NOT NULL;
CREATE INDEX webhook_v4_audio_cleanup ON webhook_v4_audio (session_id) WHERE state = 'expired' AND reserved_bytes > 0;
CREATE TRIGGER webhook_v4_audio_identity BEFORE UPDATE OF session_id,artifact_id,length,sha256,media_type,storage_id,admitted_at ON webhook_v4_audio
BEGIN SELECT RAISE(ABORT, 'immutable V4 audio descriptor'); END;
CREATE TRIGGER webhook_v4_audio_terminal BEFORE UPDATE OF state ON webhook_v4_audio
WHEN (OLD.state = 'expired' AND NEW.state != 'expired') OR (OLD.state = 'complete' AND NEW.state = 'uploading')
BEGIN SELECT RAISE(ABORT, 'terminal V4 audio state'); END;
CREATE TRIGGER webhook_v4_audio_deadline BEFORE UPDATE OF completed_at,expires_at ON webhook_v4_audio
WHEN OLD.completed_at IS NOT NULL AND (NEW.completed_at IS NOT OLD.completed_at OR NEW.expires_at IS NOT OLD.expires_at)
BEGIN SELECT RAISE(ABORT, 'immutable V4 audio completion deadline'); END;

CREATE TABLE webhook_v4_replay (
    jti TEXT PRIMARY KEY NOT NULL,
    binding BLOB NOT NULL CHECK (length(binding) = 32),
    expires_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX webhook_v4_replay_expiry ON webhook_v4_replay (expires_at);

CREATE TABLE webhook_v4_usage (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    logical_bytes INTEGER NOT NULL CHECK (logical_bytes >= 0),
    unwritten_bytes INTEGER NOT NULL CHECK (unwritten_bytes >= 0),
    records INTEGER NOT NULL CHECK (records >= 0),
    replay_records INTEGER NOT NULL CHECK (replay_records >= 0)
) STRICT;
INSERT INTO webhook_v4_usage VALUES (1, 0, 0, 0, 0);
CREATE TRIGGER webhook_v4_session_insert AFTER INSERT ON webhook_v4_sessions BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes+4096+coalesce(length(NEW.snapshot),0),records=records+1 WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_session_snapshot AFTER UPDATE OF snapshot ON webhook_v4_sessions BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes+coalesce(length(NEW.snapshot),0)-coalesce(length(OLD.snapshot),0) WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_session_delete AFTER DELETE ON webhook_v4_sessions BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes-4096-coalesce(length(OLD.snapshot),0),records=records-1 WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_event_insert AFTER INSERT ON webhook_v4_events BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes+4096+coalesce(length(NEW.raw),0),records=records+1 WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_event_payload AFTER UPDATE OF raw ON webhook_v4_events BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes+coalesce(length(NEW.raw),0)-coalesce(length(OLD.raw),0) WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_event_delete AFTER DELETE ON webhook_v4_events BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes-4096-coalesce(length(OLD.raw),0),records=records-1 WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_audio_insert AFTER INSERT ON webhook_v4_audio BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes+4096+NEW.reserved_bytes,unwritten_bytes=unwritten_bytes+max(NEW.reserved_bytes-NEW.received_bytes,0),records=records+1 WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_audio_update AFTER UPDATE OF reserved_bytes,received_bytes ON webhook_v4_audio BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes+NEW.reserved_bytes-OLD.reserved_bytes,unwritten_bytes=unwritten_bytes+max(NEW.reserved_bytes-NEW.received_bytes,0)-max(OLD.reserved_bytes-OLD.received_bytes,0) WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_audio_delete AFTER DELETE ON webhook_v4_audio BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes-4096-OLD.reserved_bytes,unwritten_bytes=unwritten_bytes-max(OLD.reserved_bytes-OLD.received_bytes,0),records=records-1 WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_replay_insert AFTER INSERT ON webhook_v4_replay BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes+1024,replay_records=replay_records+1 WHERE singleton=1;
END;
CREATE TRIGGER webhook_v4_replay_delete AFTER DELETE ON webhook_v4_replay BEGIN
    UPDATE webhook_v4_usage SET logical_bytes=logical_bytes-1024,replay_records=replay_records-1 WHERE singleton=1;
END;

-- First-admission attribution is immutable; local erasure/expiry may clear it.
CREATE TRIGGER webhook_v4_event_email BEFORE UPDATE OF user_email ON webhook_v4_events
WHEN NEW.user_email IS NOT NULL AND NEW.user_email IS NOT OLD.user_email
BEGIN SELECT RAISE(ABORT, 'immutable V4 event email'); END;
CREATE TRIGGER webhook_v4_audio_email BEFORE UPDATE OF user_email ON webhook_v4_audio
WHEN NEW.user_email IS NOT NULL AND NEW.user_email IS NOT OLD.user_email
BEGIN SELECT RAISE(ABORT, 'immutable V4 audio email'); END;

-- Durable company outbound webhook delivery intents (default-off, Operations V4 only).
CREATE TABLE webhook_v4_outbound (
    delivery_id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL UNIQUE REFERENCES webhook_v4_events(event_id) ON DELETE CASCADE,
    session_id TEXT NOT NULL REFERENCES webhook_v4_sessions(session_id) ON DELETE CASCADE,
    target_url TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'in_flight', 'delivered', 'failed', 'cancelled')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL CHECK (max_attempts BETWEEN 1 AND 20),
    due_at INTEGER NOT NULL,
    last_status INTEGER,
    last_error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    delivered_at INTEGER
) STRICT;
CREATE INDEX webhook_v4_outbound_due ON webhook_v4_outbound (state, due_at);

PRAGMA application_id=0x41555234;
PRAGMA user_version=1;
