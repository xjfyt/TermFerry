#!/usr/bin/env bash
# Native GPUI and keyring dependencies for ephemeral Ubuntu 24.04 runners.
set -euo pipefail
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
    build-essential pkg-config cmake clang nasm postgresql-client libssl-dev libdbus-1-dev \
    libfontconfig-dev libwayland-dev libxkbcommon-dev libxcb1-dev \
    libxkbcommon-x11-dev libvulkan1 libasound2-dev libx11-dev \
    libxcb-xkb-dev libx11-xcb-dev libzstd-dev
