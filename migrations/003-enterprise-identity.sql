-- NULL means no Enterprise identity has ever been bound in this inbox.
-- A non-NULL identity is independent of the active config and never replaced.
CREATE TABLE enterprise_identity (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    binding TEXT
) STRICT;
INSERT INTO enterprise_identity (singleton, binding) VALUES (1, NULL);
