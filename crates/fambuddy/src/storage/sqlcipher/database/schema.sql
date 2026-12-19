BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS devices (
 id TEXT PRIMARY KEY, family TEXT NOT NULL, token_hash TEXT NOT NULL UNIQUE,
 revoked INTEGER NOT NULL DEFAULT 0, muted INTEGER NOT NULL DEFAULT 1,
 wake_word TEXT NOT NULL DEFAULT 'hey buddy'
);
CREATE TABLE IF NOT EXISTS phones (
 id TEXT PRIMARY KEY, family TEXT NOT NULL, token_hash TEXT NOT NULL UNIQUE,
 expires INTEGER NOT NULL, revoked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS pairings (
 token_hash TEXT PRIMARY KEY, family TEXT NOT NULL, expires INTEGER NOT NULL, used INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS providers (
 id TEXT PRIMARY KEY, family TEXT NOT NULL UNIQUE, config TEXT NOT NULL, destination TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS device_providers (
 device TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
 id TEXT NOT NULL UNIQUE, config TEXT NOT NULL, destination TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS turns (
 id TEXT PRIMARY KEY, device TEXT NOT NULL REFERENCES devices(id), expires INTEGER NOT NULL,
 stage TEXT NOT NULL, body TEXT, actor TEXT REFERENCES phones(id), destination TEXT NOT NULL, completed INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS turns_device_expiry ON turns(device,expires);
CREATE TABLE IF NOT EXISTS talks (
 device TEXT PRIMARY KEY REFERENCES devices(id), id TEXT NOT NULL UNIQUE,
 owner TEXT NOT NULL REFERENCES phones(id), expires INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS speakers (
 id TEXT PRIMARY KEY, device TEXT NOT NULL REFERENCES devices(id), samples TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS remote_channels (
 id TEXT PRIMARY KEY, parent TEXT NOT NULL REFERENCES phones(id),
 device TEXT NOT NULL REFERENCES devices(id), origin TEXT NOT NULL, credential TEXT NOT NULL, state TEXT NOT NULL
);
PRAGMA user_version=1;
COMMIT;

CREATE TABLE IF NOT EXISTS endpoint_grants (
 id TEXT PRIMARY KEY,
 device TEXT NOT NULL REFERENCES devices(id),
 token_hash TEXT NOT NULL UNIQUE,
 revoked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS setup_invitations (
 id TEXT PRIMARY KEY,
 device TEXT NOT NULL REFERENCES devices(id),
 code TEXT NOT NULL,
 expires INTEGER NOT NULL,
 request_hash TEXT,
 response BLOB
);
CREATE TABLE IF NOT EXISTS pending_enrollments (
 invite TEXT PRIMARY KEY REFERENCES setup_invitations(id) ON DELETE CASCADE,
 parent TEXT NOT NULL REFERENCES endpoint_grants(id) ON DELETE CASCADE,
 channel TEXT NOT NULL UNIQUE REFERENCES remote_channels(id) ON DELETE CASCADE
);
-- Approved exchanges of a speaker's conversation on a device (domain::conversation), with
-- the destination revision they were approved for and whether the question went to an AI
-- away from the device. Deleted after the conversation window, on mute, revoke or provider
-- change, when the turn is cancelled, the voice removed or the parent device revoked.
CREATE TABLE IF NOT EXISTS conversation_exchanges (
 turn TEXT PRIMARY KEY,
 device TEXT NOT NULL REFERENCES devices(id),
 speaker TEXT NOT NULL,
 at INTEGER NOT NULL,
 body TEXT NOT NULL,
 revision TEXT NOT NULL DEFAULT '',
 away INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS conversation_exchanges_speaker ON conversation_exchanges(device,speaker,at);
