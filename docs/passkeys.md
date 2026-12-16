# Passkeys in the Worker

Both hubs verify passkeys with [webauthn-rs](https://github.com/kanidm/webauthn-rs). Version 0.6.3 reads the system clock with `std::time::SystemTime`, which panics on `wasm32-unknown-unknown`. The Worker therefore builds against a patched copy in `crates/hub-worker/vendor/webauthn-rs-core`. The direct hub uses the published crate.

The patch replaces two calls with `crypto_glue::time::now()`, which the crate already uses elsewhere and which works in both environments. It is recorded in `vendor/webauthn-rs-core.patch`. `scripts/check-vendored` verifies that the copy equals the published crate plus that patch, and that both hubs use the same version.

## Updating

1. Look for a release that no longer calls `SystemTime::now()` on this path. If there is one, delete the vendored copy, its `[patch.crates-io]` entry and the check.
2. Otherwise raise the exact version in `hub-core`, replace the copy with the new published source, and commit it unchanged.
3. Apply the patch in a second commit, and update the version and checksum in `scripts/check-vendored`.
4. Run `just check`.

The vendored crate stays under its own license, MPL-2.0.
