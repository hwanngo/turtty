set shell := ["sh", "-eu", "-c"]

[private]
default:
    @just --list

# Install the web app's and the Worker's dependencies
setup:
    cd web && pnpm install --frozen-lockfile
    cd crates/hub-worker && pnpm install --frozen-lockfile --ignore-scripts

# Run the hub and this machine's service at http://localhost:5173, with live reload for the web app
dev: setup
    #!/bin/sh
    set -eu
    mkdir -p web/dist
    cargo build -p tmux-browser
    target/debug/tmux-browser --config-dir target/dev/config serve \
        --public-url http://localhost:5173 --data-dir target/dev/data &
    trap 'kill $!' EXIT
    cd web && pnpm dev --strictPort

# Run the Cloudflare hub at http://localhost:8787 with a local database
dev-worker: setup web
    @echo "Setup link: http://localhost:8787/#/join/LOCALDEVELOPMENTSETUP234"
    scripts/worker-dev 8787 "$PWD/target/dev/worker" LOCALDEVELOPMENTSETUP234

# Build the web app
web:
    cd web && pnpm build

# Build the release binary, with the web app inside
build: setup web
    cargo build --release --locked -p tmux-browser
    @ls -lh target/release/tmux-browser

# Run the fast tests
test:
    cargo test --workspace --locked
    cd web && pnpm test

# Run both hubs with real browsers and tmux (needs `just browsers` once)
test-e2e: setup web
    cargo build --locked -p tmux-browser
    scripts/test-worker
    cd web && pnpm exec playwright test

# Download the browser used by the end-to-end tests
browsers: setup
    cd web && pnpm exec playwright install chromium

# Check formatting, lints and types
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cd crates/hub-worker && cargo fmt --check && cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings
    cd web && pnpm lint && pnpm typecheck
    scripts/check-vendored

# Format everything
fmt:
    cargo fmt --all
    cd crates/hub-worker && cargo fmt

# Everything a change has to pass
check: setup web lint test test-e2e

# Install as a service that starts at login: `just install-service agent` or `just install-service serve --public-url https://...`
install-service +args: build
    scripts/install-service {{ args }}

# Stop and remove the service; keeps keys, data and running sessions
uninstall-service:
    scripts/uninstall-service

# Build the container image of the direct hub
docker tag="tmux-browser:latest":
    docker build -t {{ tag }} .

# Create the hub in your Cloudflare account (once; run `pnpm exec wrangler login` in crates/hub-worker first)
cloudflare-setup: setup web
    scripts/cloudflare-setup

# Deploy a new version of the Cloudflare hub
deploy: setup web
    cd crates/hub-worker && pnpm exec wrangler d1 migrations apply DB --remote
    cd crates/hub-worker && pnpm exec wrangler deploy
