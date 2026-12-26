#!/bin/bash
# Run the staging code on macOS with an isolated cache and simulated picker.
set -euo pipefail
cd "$(dirname "$0")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
xcrun --sdk macosx swiftc -swift-version 5 FileTransfers.swift tests/FileTransfersTests.swift -o "$work/tests"
"$work/tests" "$work"
xcrun --sdk macosx swiftc -swift-version 5 CredentialVault.swift tests/CredentialVaultTests.swift -o "$work/vault"
"$work/vault"
