#!/usr/bin/env bash
# Host-side only. Select PostgreSQL with standard libpq PG* variables, not argv.
set -euo pipefail
umask 077
: "${PGDATABASE:?Set PGDATABASE to the dedicated database name}"
dir=${1:?Provide a secure backup directory outside the repository}
mkdir -p "$dir"
tmp=$(mktemp -d "$dir/.staging-XXXXXXXX")
trap 'if [[ -f "$tmp/database.dump" ]]; then unlink "$tmp/database.dump"; fi; rmdir "$tmp"' EXIT
archive="$dir/TermFerry-$(date -u +%Y%m%dT%H%M%SZ)-$$.dump"
pg_dump --format=custom --no-owner --no-acl -f "$tmp/database.dump"
pg_restore --list "$tmp/database.dump" >/dev/null
mv -n "$tmp/database.dump" "$archive"
test ! -f "$tmp/database.dump"
printf '%s\n' "$archive"
