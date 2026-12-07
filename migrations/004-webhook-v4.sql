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
