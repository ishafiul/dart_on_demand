#!/usr/bin/env bash
# Runs run.sh with a dod and a gh that only write down what they're asked.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
t="$(mktemp -d)"
trap 'rm -rf "$t"' EXIT
mkdir "$t/bin" "$t/project"

cat > "$t/bin/dod" << 'DOD'
#!/usr/bin/env bash
echo "dod $*" >> "$CALLS"
echo "from $DOD_COMMIT: $DOD_MESSAGE" >> "$CALLS"
echo "as $DOD_TOKEN" >> "$CALLS"
if [[ "$1" == preview ]]; then echo "${DELETE_SAYS:-deleted}"; exit "${DELETE_CODE:-0}"; fi
echo '{"app":"shop-pr-7-x","version":"abc","url":"https://shop-pr-7-x.example.com","expires_at":"2030-01-08T00:00:00Z"}' > "$3"
DOD
cat > "$t/bin/gh" << 'GH'
#!/usr/bin/env bash
if [[ "$2" == --paginate ]]; then echo "${COMMENTS:-[]}"; else echo "gh $*" >> "$CALLS"; fi
GH
cat > "$t/bin/curl" << 'CURL'
#!/usr/bin/env bash
echo "curl $*" >> "$CALLS"
if [[ "$*" == *audience=* ]]; then echo '{"value":"who-i-am"}'; exit; fi
echo "sent $(cat)" >> "$CALLS"
while [[ "$1" != -o ]]; do shift; done
echo "${TOKEN_SAYS:-}" > "$2"
echo "${TOKEN_CODE:-200}"
CURL
chmod +x "$t"/bin/*

export PATH="$t/bin:$PATH" CALLS="$t/calls" RUNNER_TEMP="$t" GITHUB_OUTPUT="$t/output" GITHUB_STEP_SUMMARY="$t/summary"
unset ACTIONS_ID_TOKEN_REQUEST_URL ACTIONS_ID_TOKEN_REQUEST_TOKEN
export GITHUB_REPOSITORY=me/shop DOD_API=https://deploy.example.com DOD_TOKEN=x APP_PATH="$t/project" APP_NAME=shop
export PREVIEW="" SHARE_DATA=false DAYS="" CHECK=false COMMENT=true GH_TOKEN=x EVENT=pull_request EVENT_ACTION=opened PR=7 DOD_COMMIT=0123456789abcdef DOD_MESSAGE="Fix the cart"

run() { : > "$CALLS"; : > "$GITHUB_OUTPUT"; env "$@" bash "$here/run.sh" > "$t/log" 2>&1; }
has() { grep -qF -- "$1" "$CALLS" || { echo "FAILED: $what: no '$1' in:"; cat "$CALLS" "$t/log"; exit 1; }; }
hasnt() { ! grep -qF -- "$1" "$CALLS" || { echo "FAILED: $what: '$1' in:"; cat "$CALLS"; exit 1; }; }

what="a pull request gets a preview and a comment"
run X=
has "--name shop --preview pr-7"
has "gh api repos/me/shop/issues/7/comments -f body=Preview **pr-7**: https://shop-pr-7-x.example.com"
has "of commit 0123456."
has "from 0123456789abcdef: Fix the cart"
hasnt "--share-data"
hasnt "--check"
grep -qx "url=https://shop-pr-7-x.example.com" "$GITHUB_OUTPUT"

what="its next run changes that comment"
old='[{"id":1,"body":"hi"}]
[{"id":42,"body":"<!-- dod-preview pr-7 shop '"$APP_PATH"' -->"}]'
run COMMENTS="$old" SHARE_DATA=true DAYS=3 CHECK=true
has "--check --preview pr-7 --share-data --days 3"
has "gh api -X PATCH repos/me/shop/issues/comments/42"

what="closing it deletes the preview"
run COMMENTS="$old" EVENT_ACTION=closed
has "dod preview delete pr-7 --app shop"
hasnt "dod deploy"
has "comments/42"

what="closing it when the preview is gone is fine"
run EVENT_ACTION=closed DELETE_CODE=1 DELETE_SAYS="dod: shop has no preview pr-7"
hasnt "gh"

what="another problem isn't"
if run EVENT_ACTION=closed DELETE_CODE=1 DELETE_SAYS="dod: cannot reach the deploy service"; then echo "FAILED: $what"; exit 1; fi

what="a push deploys the app itself"
run EVENT=push EVENT_ACTION="" PR=""
has "dod deploy --json"
hasnt "--preview"
hasnt "gh"

what="without a token it stops"
if run DOD_TOKEN=; then echo "FAILED: $what"; exit 1; fi
hasnt "dod "

what="without a token, GitHub says which repository this is"
id=(DOD_TOKEN= DOD_API=https://deploy.example.com/ ACTIONS_ID_TOKEN_REQUEST_URL=https://id.example.com/?v=1 ACTIONS_ID_TOKEN_REQUEST_TOKEN=y)
run "${id[@]}" APP_NAME= TOKEN_SAYS='{"token":"dod_short","app":"shop-k3f9x2"}'
has "audience=https://deploy.example.com -H"
has "https://deploy.example.com/v1/github/token"
has 'sent {"token":"who-i-am"}'
has "--name shop-k3f9x2 --preview pr-7"
has "as dod_short"
grep -qx "::add-mask::dod_short" "$t/log"
run "${id[@]}" TOKEN_SAYS='{"token":"dod_short","app":"shop-k3f9x2"}'
has 'sent {"token":"who-i-am","app":"shop"}'

what="it says why there's no token"
if run "${id[@]}" TOKEN_CODE=403 TOKEN_SAYS='{"error":"no app here is connected to me/shop"}'; then echo "FAILED: $what"; exit 1; fi
hasnt "dod deploy"
grep -qF "no app here is connected to me/shop (403)" "$t/log"
echo "action: all good"
