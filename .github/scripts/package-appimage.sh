#!/usr/bin/env bash
set -euo pipefail
umask 022

# cargo-packager 0.11.8 caches the x86-64 launcher with mode 0764.
app_run="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage/AppRun-x86_64"
if [[ -f "$app_run" ]]; then
  chmod 0755 "$app_run"
fi

packaging_log=$(mktemp)
trap 'rm -f -- "$packaging_log"' EXIT
if cargo packager --release --formats appimage "$@" >"$packaging_log" 2>&1; then
  cat "$packaging_log"
  exit 0
else
  status=$?
fi

if [[ -f "$app_run" ]] && grep -Fq '.AppDir/AppRun' "$packaging_log" \
  && grep -Fq 'has mode 0744' "$packaging_log"; then
  echo 'Retrying AppImage packaging with an executable AppRun launcher.'
  chmod 0755 "$app_run"
  cargo packager --release --formats appimage "$@"
else
  cat "$packaging_log" >&2
  exit "$status"
fi
