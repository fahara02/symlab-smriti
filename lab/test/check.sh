#!/bin/sh
# The lab's whole check on Linux: build the engine, its Rust tests and lints, the site, the page's
# word tests, and the smoke test in headless Chromium. Needs cargo, rustup, Node 22 and npm.
#
#   sh lab/test/check.sh            screenshots in lab/test/out, or in $SHOT_DIR
set -e
cd "$(dirname "$0")/../.."
echo "== engine"; sh lab/build-engine.sh | tail -3
echo "== rust"
(cd lab/engine && cargo fmt --check && cargo clippy --release --all-targets --locked -q -- -D warnings && cargo test --release --locked -q 2>&1 | grep -E "test result|FAILED|panicked")
echo "== site"; node site/build.mjs
echo "== words"; (cd lab && npm install --no-audit --no-fund --loglevel=error >/dev/null && node --test test/words.test.mjs 2>&1 | grep -E "^. (tests|pass|fail)|✖")
echo "== browser"; (cd lab && npx playwright install --with-deps chromium >/dev/null 2>&1)
echo "== smoke"; (cd lab && timeout 300 node test/smoke.mjs)
