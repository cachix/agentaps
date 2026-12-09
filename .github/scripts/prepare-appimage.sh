#!/usr/bin/env bash
set -euo pipefail

# cargo-packager 0.11.8 downloads AppRun without execute permission for all users.
appimage_tools="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage"
app_run=$(mktemp)
trap 'rm -f -- "$app_run"' EXIT

curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
  https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64 \
  --output "$app_run"
printf '%s  %s\n' f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f "$app_run" \
  | sha256sum --check
install -D -m 0755 "$app_run" "$appimage_tools/AppRun-x86_64"
