#!/usr/bin/env bash
# Never overwrite an existing database. The caller chooses an isolated cluster.
set -euo pipefail
archive=${1:?Provide an existing dump}
destination=${2:?Provide a NEW database name prefixed with termferry_restore_}
[[ "$destination" =~ ^termferry_restore_[a-z0-9_]{1,40}$ ]] || {
    echo 'Expected termferry_restore_<lowercase_identifier>' >&2
    exit 2
}
pg_restore --list "$archive" >/dev/null
createdb --template=template0 "$destination"
pg_restore --exit-on-error --single-transaction --no-owner --no-acl \
    --dbname "$destination" "$archive"
echo "Restored to isolated database $destination. Do not route live traffic to it."
