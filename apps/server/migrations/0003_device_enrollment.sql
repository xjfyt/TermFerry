-- Only used after a master-holding desktop has provisioned managed sync.
ALTER TABLE tf_vaults ADD COLUMN auto_enroll boolean NOT NULL DEFAULT true;
ALTER TABLE tf_devices ADD COLUMN authorized_until timestamptz;
