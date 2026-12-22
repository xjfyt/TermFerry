-- Existing trusted devices retain full master envelopes. Pending devices
-- only opt into delegation through a fresh, explicitly capable desktop login.
ALTER TABLE tf_devices ADD COLUMN delegated boolean NOT NULL DEFAULT false;
ALTER TABLE tf_devices ADD CONSTRAINT tf_delegate_trusted CHECK (NOT delegated OR status='trusted');
ALTER TABLE tf_sessions ADD COLUMN managed_v1 boolean NOT NULL DEFAULT false;
ALTER TABLE tf_sessions ADD COLUMN authenticated_at timestamptz;
-- Leave old sessions without a login time so migration cannot elevate them.
ALTER TABLE tf_sessions ALTER COLUMN authenticated_at SET DEFAULT now();
