-- Everything the shared ID service keeps. No email address, name, age, internet address, server or play history.
-- `id`, `subject` and `hash` are keyed or plain hashes (assertion.js); times are Unix seconds.
CREATE TABLE accounts (
  id TEXT PRIMARY KEY,
  created INTEGER NOT NULL,
  blocked INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- One row for each way to sign in: a provider and a keyed hash of its user number.
CREATE TABLE logins (
  provider TEXT NOT NULL,
  subject TEXT NOT NULL,
  account TEXT NOT NULL,
  added INTEGER NOT NULL,
  PRIMARY KEY (provider, subject)
) WITHOUT ROWID;
CREATE INDEX logins_account ON logins (account);

-- A launcher that is signed in.
CREATE TABLE sessions (
  hash TEXT PRIMARY KEY,
  account TEXT NOT NULL,
  expires INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX sessions_account ON sessions (account);

-- A finished browser sign-in that the launcher has not collected yet; it lives two minutes and works once.
CREATE TABLE codes (
  hash TEXT PRIMARY KEY,
  provider TEXT NOT NULL,
  subject TEXT NOT NULL,
  challenge TEXT NOT NULL,
  expires INTEGER NOT NULL
) WITHOUT ROWID;
