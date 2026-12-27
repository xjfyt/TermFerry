#!/bin/bash
# Run browser routing, file staging and credential/sync routing with an isolated cache,
# simulated picker and in-memory keychain on macOS.
set -euo pipefail
cd "$(dirname "$0")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
xcrun --sdk macosx swiftc -swift-version 5 FileTransfers.swift tests/FileTransfersTests.swift -o "$work/tests"
"$work/tests" "$work"
xcrun --sdk macosx swiftc -swift-version 5 CredentialVault.swift tests/CredentialVaultTests.swift -o "$work/vault"
"$work/vault"
xcrun --sdk macosx swiftc -swift-version 5 CredentialVault.swift SyncVault.swift tests/SyncVaultTests.swift -o "$work/sync"
"$work/sync" "$work"
xcrun --sdk macosx swiftc -swift-version 5 BrowserRoute.swift tests/BrowserRouteTests.swift -o "$work/browser"
"$work/browser" "$work"
