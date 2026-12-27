#!/usr/bin/env bash
# Idempotent setup for Linux / cloud headless development environments.
# Installs the native Tauri Linux system libraries (mirroring
# .github/actions/setup-tauri-linux/action.yml) and workspace JS dependencies.
#
# Usage:
#   bash scripts/setup-linux.sh [--skip-apt] [--skip-pnpm]

set -euo pipefail

SKIP_APT=0
SKIP_PNPM=0

for arg in "$@"; do
  case "$arg" in
    --skip-apt) SKIP_APT=1 ;;
    --skip-pnpm) SKIP_PNPM=1 ;;
    -h|--help)
      echo "Usage: bash scripts/setup-linux.sh [--skip-apt] [--skip-pnpm]"
      exit 0
      ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 2
      ;;
  esac
done

APT_PACKAGES=(
  libwebkit2gtk-4.1-dev
  libappindicator3-dev
  librsvg2-dev
  patchelf
  pkg-config
)

if [[ "$SKIP_APT" -eq 0 ]]; then
  if command -v dpkg >/dev/null 2>&1 && command -v apt-get >/dev/null 2>&1; then
    missing=()
    for pkg in "${APT_PACKAGES[@]}"; do
      if ! dpkg -s "$pkg" >/dev/null 2>&1; then
        missing+=("$pkg")
      fi
    done
    if [[ "${#missing[@]}" -gt 0 ]]; then
      echo "Installing missing Linux Tauri system packages: ${missing[*]}"
      sudo apt-get update -qq
      sudo apt-get install -y --no-install-recommends "${missing[@]}"
    else
      echo "All Linux Tauri system packages already installed."
    fi
  else
    echo "Skipping apt-get (not a Debian/Ubuntu environment); ensure WebKit2GTK 4.1 dev libraries are installed."
  fi
fi

if [[ "$SKIP_PNPM" -eq 0 ]]; then
  echo "Installing JS workspace dependencies..."
  pnpm install --frozen-lockfile --prefer-offline
fi

echo "Linux environment ready:"
echo "  rustc: $(rustc --version 2>/dev/null || echo 'missing')"
echo "  node:  $(node --version 2>/dev/null || echo 'missing')"
echo "  pnpm:  $(pnpm --version 2>/dev/null || echo 'missing')"
