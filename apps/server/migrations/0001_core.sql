-- Serialize changes and revocations per vault, avoiding sequence/commit reordering.
CREATE TABLE tf_vaults (
 id uuid PRIMARY KEY,
 subject text NOT NULL UNIQUE,
 epoch uuid NOT NULL,
 revision bigint NOT NULL DEFAULT 0 CHECK (revision >= 0),
 recovery_hash text NOT NULL,
 UNIQUE (subject, id)
);
CREATE TABLE tf_devices (
 id uuid PRIMARY KEY,
 subject text NOT NULL REFERENCES tf_vaults(subject),
 name text NOT NULL,
 platform text NOT NULL,
 arch text NOT NULL,
 version text NOT NULL,
 public_key text NOT NULL,
 secret_hash text NOT NULL,
 status text NOT NULL CHECK (status IN ('pending','trusted','revoked')),
 envelope text,
 requested_at timestamptz NOT NULL DEFAULT now(),
 last_active timestamptz NOT NULL DEFAULT now(),
 last_sync timestamptz,
 UNIQUE(subject,public_key),
 UNIQUE(subject,id),
 CHECK ((status = 'trusted') = (envelope IS NOT NULL))
);
CREATE TABLE tf_sessions (
 id uuid PRIMARY KEY,
 token_hash text NOT NULL UNIQUE,
 subject text NOT NULL,
 kind text NOT NULL CHECK (kind IN ('web','desktop')),
 device_id uuid,
 csrf text NOT NULL,
 expires_at timestamptz NOT NULL,
 FOREIGN KEY (subject,device_id) REFERENCES tf_devices(subject,id),
 CHECK (kind = 'desktop' OR device_id IS NULL)
);
CREATE INDEX tf_sessions_expiry ON tf_sessions(expires_at);
CREATE TABLE tf_oidc (
 state_hash text PRIMARY KEY,
 nonce text NOT NULL,
 redirect_uri text NOT NULL,
 challenge text NOT NULL,
 -- Only web login stores a verifier. Desktop keeps it until code exchange.
 verifier text,
 browser_hash text,
 expires_at timestamptz NOT NULL,
 CHECK ((verifier IS NULL) = (browser_hash IS NULL))
);
CREATE INDEX tf_oidc_expiry ON tf_oidc(expires_at);
CREATE TABLE tf_changes (
 vault_id uuid NOT NULL,
 subject text NOT NULL,
 revision bigint NOT NULL,
 device_id uuid NOT NULL,
 operation_id uuid NOT NULL,
 record_id text NOT NULL,
 base_revision bigint NOT NULL,
 schema_version int NOT NULL,
 key_version int NOT NULL,
 ciphertext text NOT NULL,
 deleted boolean NOT NULL,
 request_digest text NOT NULL,
 PRIMARY KEY(vault_id,revision),
 UNIQUE(vault_id,device_id,operation_id),
 FOREIGN KEY(subject,vault_id) REFERENCES tf_vaults(subject,id),
 FOREIGN KEY(subject,device_id) REFERENCES tf_devices(subject,id)
);
CREATE INDEX tf_changes_by_record ON tf_changes(vault_id, record_id, revision DESC);
