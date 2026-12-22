#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${GITHUB_SHA:?Intended for CI}"
export TF_TAG="${GITHUB_SHA:0:8}"
export TF_HTTP_PORT=19080 TF_PUBLIC_URL=http://127.0.0.1:19080
export TF_OIDC_ISSUER=https://auth.example.org TF_OIDC_SUBJECT=ci-subject
export TF_WEB_CLIENT_ID=ci-web TF_WEB_CLIENT_SECRET=ci-only TF_DESKTOP_CLIENT_ID=ci-desktop
export TF_GATEWAY_SECRET="$(openssl rand -hex 32)"
export DATABASE_URL=postgresql://termferry:ci-only@postgres:5432/termferry

# Docker Compose resolves relative paths against deploy/ (the first YAML).
export TF_CI_ROUTES_DIR="${RUNNER_TEMP:?}/termferry-${GITHUB_RUN_ID:?}-${GITHUB_RUN_ATTEMPT:?}"
mkdir -m 755 "$TF_CI_ROUTES_DIR"
install -m 644 deploy/routes.example.json "$TF_CI_ROUTES_DIR/routes.json"
dc=(docker compose -p "termferry-ci-${GITHUB_RUN_ID:?}" -f deploy/compose.yaml -f packaging/compose.ci.yaml)
cleanup() {
    "${dc[@]}" down --remove-orphans --volumes
    unlink "$TF_CI_ROUTES_DIR/routes.json"
    rmdir "$TF_CI_ROUTES_DIR"
}
trap cleanup EXIT

"${dc[@]}" build server gateway
"${dc[@]}" up --no-build --wait --wait-timeout 150
curl -fsS --retry 5 --retry-connrefused --retry-all-errors "$TF_PUBLIC_URL/healthz" | grep -Fx ok
curl -fsS "$TF_PUBLIC_URL/" | grep -i TermFerry
test "$(curl -sS -o /dev/null -w '%{http_code}' "$TF_PUBLIC_URL/internal/web/")" = 404
test "$(curl -sS -o /dev/null -w '%{http_code}' "$TF_PUBLIC_URL/v1/me")" = 401

mkdir -p dist/services
out="TermFerry-services-linux-amd64-$TF_TAG"
for name in server gateway; do
    test "$(docker inspect --type image --format '{{.Architecture}}' "termferry-$name:$TF_TAG")" = amd64
done
docker save "termferry-server:$TF_TAG" "termferry-gateway:$TF_TAG" | gzip > "dist/services/$out.tar.gz"
printf 'Commit %s\nTF_TAG=%s\n' "$GITHUB_SHA" "$TF_TAG" > "dist/services/$out.txt"
cd dist/services
sha256sum "$out.tar.gz" "$out.txt" > SHA256SUMS
cd ../..
