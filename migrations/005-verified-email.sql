-- Offline additive migration. Existing receipts have no historical email to infer.
ALTER TABLE webhook_v4_events ADD COLUMN user_email TEXT
    CHECK (user_email IS NULL OR length(CAST(user_email AS BLOB)) BETWEEN 1 AND 254);
ALTER TABLE webhook_v4_audio ADD COLUMN user_email TEXT
    CHECK (user_email IS NULL OR length(CAST(user_email AS BLOB)) BETWEEN 1 AND 254);

-- First-admission attribution is immutable; local erasure/expiry may clear it.
CREATE TRIGGER webhook_v4_event_email BEFORE UPDATE OF user_email ON webhook_v4_events
WHEN NEW.user_email IS NOT NULL AND NEW.user_email IS NOT OLD.user_email
BEGIN SELECT RAISE(ABORT, 'immutable V4 event email'); END;
CREATE TRIGGER webhook_v4_audio_email BEFORE UPDATE OF user_email ON webhook_v4_audio
WHEN NEW.user_email IS NOT NULL AND NEW.user_email IS NOT OLD.user_email
BEGIN SELECT RAISE(ABORT, 'immutable V4 audio email'); END;
