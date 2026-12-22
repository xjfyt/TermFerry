CREATE TABLE IF NOT EXISTS tf_web_targets (
   subject text NOT NULL, id text NOT NULL, version uuid NOT NULL,
   label text NOT NULL, group_name text NOT NULL, host text NOT NULL,
   port integer NOT NULL CHECK (port BETWEEN 1 AND 65535),
   username text NOT NULL, fingerprint text NOT NULL, identity text NOT NULL,
   PRIMARY KEY(subject, id)
);
CREATE TABLE IF NOT EXISTS tf_web_tickets (
   trace uuid PRIMARY KEY, ticket_hash text NOT NULL UNIQUE, subject text NOT NULL,
   target_id text NOT NULL, target_version uuid NOT NULL, auth_session uuid NOT NULL,
   expires_at timestamptz NOT NULL DEFAULT(now() + interval '30 seconds'),
   redeemed_at timestamptz, opened_at timestamptz, last_seen timestamptz
);
CREATE INDEX IF NOT EXISTS tf_web_tickets_by_user ON tf_web_tickets (subject, expires_at);
CREATE TABLE IF NOT EXISTS tf_web_events (
   id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, subject text NOT NULL, target_id text NOT NULL,
   session_id uuid NOT NULL, event text NOT NULL, at timestamptz NOT NULL DEFAULT(now())
);
CREATE INDEX IF NOT EXISTS tf_web_events_by_user ON tf_web_events (subject, id DESC);

CREATE TABLE IF NOT EXISTS tf_managed_accounts (
   subject text PRIMARY KEY, envelope text NOT NULL, created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS tf_web_disabled (
   subject text NOT NULL, target_id text NOT NULL, PRIMARY KEY(subject,target_id)
);
CREATE TABLE IF NOT EXISTS tf_web_pins (
   subject text NOT NULL, host text NOT NULL, port integer NOT NULL, fingerprint text NOT NULL,
   PRIMARY KEY(subject,host,port)
);
ALTER TABLE tf_web_tickets ADD COLUMN IF NOT EXISTS managed boolean NOT NULL DEFAULT false;
ALTER TABLE tf_web_tickets ADD COLUMN IF NOT EXISTS dependencies text[] NOT NULL DEFAULT '{}';

ALTER TABLE tf_managed_accounts ADD COLUMN IF NOT EXISTS terminal_style text;
ALTER TABLE tf_managed_accounts ADD COLUMN IF NOT EXISTS os_icons jsonb NOT NULL DEFAULT '{}';
