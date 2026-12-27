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
  libayatana-appindicator3-dev
  librsvg2-dev
  patchelf
  pkg-config
)

if [[ "$SKIP_APT" -eq 0 ]]; then
  if command -v dpkg >/dev/null 2>&1 && command -v apt-get >/dev/null 2>&1; then
    installed() {
      [[ "$(dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null || true)" == installed ]]
    }
    missing=()
    for pkg in "${APT_PACKAGES[@]}"; do
      # Ubuntu images may already provide the equivalent legacy package.
      if [[ "$pkg" == libayatana-appindicator3-dev ]] && installed libappindicator3-dev; then
        continue
      fi
      if ! installed "$pkg"; then
        missing+=("$pkg")
      fi
    done
    if [[ "${#missing[@]}" -gt 0 ]]; then
      echo "Installing missing Linux Tauri system packages: ${missing[*]}"
      as_root=()
      if (( EUID != 0 )); then
        if ! command -v sudo >/dev/null; then
          echo "Install the listed packages as root, or use --skip-apt with local libraries." >&2
          exit 1
        fi
        as_root=(sudo)
      fi
      "${as_root[@]}" apt-get update -qq
      "${as_root[@]}" apt-get install -y --no-remove --no-install-recommends "${missing[@]}"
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

echo "Linux tool versions:"
echo "  rustc: $(rustc --version 2>/dev/null || echo 'missing')"
echo "  node:  $(node --version 2>/dev/null || echo 'missing')"
echo "  pnpm:  $(pnpm --version 2>/dev/null || echo 'missing')"
