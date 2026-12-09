#!/usr/bin/env bash
# Everything on this machine, for development, with one command and no .env:
# the deploy service (API), a node that runs the apps, and the console.
#
#   ./dev.sh
#
#   console   http://localhost:3000   (the first time: a link to create your admin)
#   API       http://127.0.0.1:8100
#   apps      http://<app>.localhost:8080
#
# Apps are stored in .data/bucket, accounts in .data/api.db. Delete .data to
# start over. Settings in .env (or the shell) still win, for example
# RUNTIME_BUCKET=s3://apps with the RustFS container in compose.yaml.
# Then: dod login, and dod deploy in an app's folder.
set -euo pipefail
cd "$(dirname "$0")"
ROOT="$PWD"
source ./env.sh

if [[ -f .env ]]; then set -a; . ./.env; set +a; fi
export API_ADDR="${API_ADDR:-127.0.0.1:8100}"
# Invite and setup links open the console's dev server.
export API_PUBLIC_URL="${API_PUBLIC_URL:-http://localhost:3000}"
export API_APP_URL="${API_APP_URL:-http://{app}.localhost:8080}"
export RUNTIME_BUCKET="${RUNTIME_BUCKET:-$ROOT/.data/bucket}"
export RUNTIME_API="${RUNTIME_API:-http://$API_ADDR}"
export API_URL="http://$API_ADDR"

# Dart and the rust_http library come from build.sh, the first time.
if [[ ! -x "$DART" || ! -f "$RUST_HTTP_LIB" ]]; then
  BUILD_EXAMPLES=0 ./build.sh
else
  cargo build --release -p api -p runtime -p dod
fi
if [[ ! -d web/node_modules ]]; then (cd web && pnpm install); fi

mkdir -p .data
# This machine's node token, made once.
if [[ ! -f .data/node.env ]]; then
  token="$(./target/release/api node add "$(hostname -s 2>/dev/null || echo dev)-dev" | sed -n 's/^token: //p')"
  [[ -n "$token" ]] || { echo "couldn't add a node" >&2; exit 1; }
  echo "RUNTIME_NODE_TOKEN=$token" > .data/node.env
  chmod 600 .data/node.env
fi
set -a; . .data/node.env; set +a
# This machine's node is the main one: the console can't pause or remove it.
./target/release/api node main >/dev/null

pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null || true; wait 2>/dev/null || true; }
trap cleanup EXIT INT TERM

./target/release/api serve & pids+=($!)
for _ in $(seq 60); do curl -fsS "$API_URL/health" >/dev/null 2>&1 && break; sleep 0.5; done
curl -fsS "$API_URL/health" >/dev/null || { echo "the API didn't start" >&2; exit 1; }
./run.sh & pids+=($!)
(cd web && pnpm --filter console dev) & pids+=($!)

echo
echo "  console  $API_PUBLIC_URL"
if [[ -f .data/setup-code ]]; then
  echo "  first run: create your admin at $API_PUBLIC_URL/welcome?code=$(cat .data/setup-code)"
fi
echo "  then     ./target/release/dod login && ./target/release/dod deploy examples/hello"
echo "  Ctrl-C stops everything."
echo
# Until Ctrl-C, or one of them stops (macOS's bash 3.2 has no wait -n).
while :; do
  for p in "${pids[@]}"; do kill -0 "$p" 2>/dev/null || { echo "a process stopped; stopping the rest" >&2; exit 1; }; done
  sleep 1
done
