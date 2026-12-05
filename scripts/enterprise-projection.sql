-- Read-only projection of retained, completed receiver data, not a financial ledger.
-- :as_of is optional Unix seconds; NULL uses the current receiver-owner clock.
WITH retained AS (
    SELECT e.*, s.user_id, CAST(e.manifest AS TEXT) AS payload
    FROM enterprise_receipts AS e
    JOIN enterprise_sessions AS s USING (org_id, receiver_id, session_id)
    WHERE e.state = 'complete' AND e.expires_at > COALESCE(:as_of, unixepoch())
), sessions AS (
    SELECT DISTINCT org_id, receiver_id, session_id, user_id FROM retained
), texts AS (
    SELECT org_id, receiver_id, session_id, event_id, row_number() OVER (
        PARTITION BY org_id, receiver_id, session_id ORDER BY revision DESC
    ) AS newest FROM retained
    WHERE json_type(payload, '$.text.title') = 'text'
       OR json_type(payload, '$.text.transcript') IN ('text', 'object')
       OR json_type(payload, '$.text.summary') = 'text'
       OR json_type(payload, '$.text.action_items') = 'array'
), recordings AS (
    SELECT org_id, receiver_id, session_id, event_id, row_number() OVER (
        PARTITION BY org_id, receiver_id, session_id ORDER BY revision DESC
    ) AS newest FROM retained WHERE audio_length > 0
), outcomes AS (
    SELECT org_id, receiver_id, session_id, event_id, revision, outcome,
           json_extract(payload, '$.sale_amount.currency') AS currency,
           json_extract(payload, '$.sale_amount.amount_minor') AS amount_minor,
           json_extract(payload, '$.sale_amount.fraction_digits') AS fraction_digits,
           row_number() OVER (
        PARTITION BY org_id, receiver_id, session_id ORDER BY revision DESC
    ) AS newest FROM retained WHERE outcome IS NOT NULL
), timing AS (
    SELECT org_id, receiver_id, session_id,
           json_extract(payload, '$.recorded_duration_ms') AS recorded_duration_ms,
           json_extract(payload, '$.recording_started_at_ms') AS recording_started_at_ms,
           row_number() OVER (
        PARTITION BY org_id, receiver_id, session_id ORDER BY revision DESC
    ) AS newest FROM retained WHERE json_extract(payload, '$.version') IN (2, 3)
)
SELECT s.org_id, s.receiver_id, s.user_id, s.session_id,
       t.event_id AS text_event_id, a.event_id AS audio_event_id,
       o.event_id AS outcome_event_id, o.revision AS outcome_revision, o.outcome,
       CASE WHEN o.outcome = 'won' THEN o.currency END AS currency,
       CASE WHEN o.outcome = 'won' THEN o.amount_minor END AS amount_minor,
       CASE WHEN o.outcome = 'won' THEN o.fraction_digits END AS fraction_digits,
       m.recorded_duration_ms, m.recording_started_at_ms
FROM sessions AS s
LEFT JOIN (SELECT * FROM texts WHERE newest = 1) AS t USING (org_id, receiver_id, session_id)
LEFT JOIN (SELECT * FROM recordings WHERE newest = 1) AS a USING (org_id, receiver_id, session_id)
LEFT JOIN (SELECT * FROM outcomes WHERE newest = 1) AS o USING (org_id, receiver_id, session_id)
LEFT JOIN (SELECT * FROM timing WHERE newest = 1) AS m USING (org_id, receiver_id, session_id)
ORDER BY s.org_id, s.user_id, s.session_id;
