#!/usr/bin/env bash
# Install Playwright and Chromium into /opt/playwright and $PLAYWRIGHT_BROWSERS_PATH
# after the dev container Node feature is installed (runs via onCreateCommand).
set -euo pipefail

PW_PREFIX="${PLAYWRIGHT_PREFIX:-/opt/playwright}"
PW_BROWSERS="${PLAYWRIGHT_BROWSERS_PATH:-/ms-playwright}"

if ! command -v npm >/dev/null 2>&1; then
    echo "error: npm not found; ensure the devcontainer Node feature is enabled." >&2
    exit 1
fi

for dir in "$PW_PREFIX" "$PW_BROWSERS"; do
    if [[ ! -d "$dir" ]]; then
        if [[ -w "$(dirname "$dir")" ]]; then
            mkdir -p "$dir"
        else
            sudo mkdir -p "$dir"
            sudo chown -R "$(id -un):$(id -gn)" "$dir"
        fi
    fi
done

if [[ ! -d "$PW_PREFIX/node_modules/playwright" ]]; then
    npm install --prefix "$PW_PREFIX" --no-save playwright
fi

export PLAYWRIGHT_BROWSERS_PATH="$PW_BROWSERS"
if ! find "$PW_BROWSERS" -maxdepth 2 -type d \( -name 'chromium-*' -o -name 'chromium_headless_shell-*' \) 2>/dev/null | grep -q .; then
    "$PW_PREFIX/node_modules/.bin/playwright" install chromium
fi
