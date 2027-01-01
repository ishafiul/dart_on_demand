#!/usr/bin/env bash
# Deploys a preview for a pull request, deletes it when the pull request is
# closed, and deploys the app itself for anything else. See docs/previews.md.
set -euo pipefail

# Without a token: GitHub says which repository this runs in, and the deploy
# service gives a token for the app that is connected to it.
connected_token() {
  local said code api="${DOD_API%/}"
  if ! said="$(curl -sS --fail --retry 3 --get --data-urlencode "audience=$api" \
    -H "Authorization: Bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" "$ACTIONS_ID_TOKEN_REQUEST_URL")"; then
    echo "::error::GitHub didn't say which repository this is: run it again"
    exit 1
  fi
  said="$(jq -c --arg app "$APP_NAME" '{token: .value} + (if $app == "" then {} else {app: $app} end)' <<< "$said")"
  # From stdin, so it isn't among the arguments others could see.
  if ! code="$(curl -sS --retry 3 -o "$RUNNER_TEMP/dod-token.json" -w '%{http_code}' \
    -H 'Content-Type: application/json' --data-binary @- "$api/v1/github/token" <<< "$said")"; then
    echo "::error::can't reach $api"
    exit 1
  fi
  said="$(cat "$RUNNER_TEMP/dod-token.json")"
  rm -f "$RUNNER_TEMP/dod-token.json"
  if [[ "$code" != 200 ]]; then
    echo "::error::$api gave no token: $(jq -r '.error // empty' <<< "$said" 2> /dev/null || true) ($code)"
    exit 1
  fi
  DOD_TOKEN="$(jq -r .token <<< "$said")"
  echo "::add-mask::$DOD_TOKEN"
  export DOD_TOKEN
  [[ -n "$APP_NAME" ]] || APP_NAME="$(jq -r .app <<< "$said")"
}

if [[ -z "$DOD_TOKEN" && -n "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" ]]; then
  connected_token
elif [[ -z "$DOD_TOKEN" ]]; then
  echo "::error::there's no token. If the app is connected to this repository in the console, give the job 'id-token: write'; else set the secret. Pull requests from forks and from Dependabot get neither, so skip this step for them."
  exit 1
fi

slot="$PREVIEW"
[[ -z "$slot" && -n "$PR" ]] && slot="pr-$PR"
out="$RUNNER_TEMP/dod-deployed.json"
cd "$APP_PATH"

# One comment for each app and preview, changed by each run.
comment() {
  [[ "$COMMENT" == true && -n "$PR" ]] || return 0
  local mark="<!-- dod-preview $slot $APP_NAME $APP_PATH -->" id text
  text="$1"$'\n\n'"$mark"
  local all="repos/$GITHUB_REPOSITORY/issues/$PR/comments"
  # The mark goes in as data, so it can't change the filter.
  if ! id="$(gh api --paginate "$all" | MARK="$mark" jq -rs '[.[][] | select(.body | contains(env.MARK))][0].id // empty')"; then
    echo "::warning::can't read the pull request's comments: give the job 'pull-requests: write'"
    return 0
  fi
  if [[ -n "$id" ]]; then
    gh api -X PATCH "repos/$GITHUB_REPOSITORY/issues/comments/$id" -f body="$text" > /dev/null
  elif [[ "${2:-}" != only-change ]]; then
    gh api "$all" -f body="$text" > /dev/null
  fi || echo "::warning::can't comment on the pull request: give the job 'pull-requests: write'"
}

if [[ "$EVENT" == pull_request* && "$EVENT_ACTION" == closed ]]; then
  args=(preview delete "$slot")
  [[ -n "$APP_NAME" ]] && args+=(--app "$APP_NAME")
  if ! said="$(dod "${args[@]}" 2>&1)"; then
    # Deleted by hand, or its time was over.
    [[ "$said" == *"has no preview"* ]] || { echo "::error::$said"; exit 1; }
  fi
  echo "$said"
  comment "The preview **$slot** is deleted." only-change
  exit 0
fi

args=(deploy --json "$out")
[[ -n "$APP_NAME" ]] && args+=(--name "$APP_NAME")
[[ "$CHECK" == true ]] && args+=(--check)
if [[ -n "$slot" ]]; then
  args+=(--preview "$slot")
  [[ "$SHARE_DATA" == true ]] && args+=(--share-data)
  [[ -n "$DAYS" ]] && args+=(--days "$DAYS")
fi
dod "${args[@]}"

url="$(jq -r '.url // empty' "$out")"
version="$(jq -r .version "$out")"
{
  echo "url=$url"
  echo "version=$version"
} >> "$GITHUB_OUTPUT"
if [[ -n "$slot" ]]; then
  text="Preview **$slot**: ${url:-$(jq -r .app "$out")}"$'\n\n'"Version \`$version\` of commit ${DOD_COMMIT:0:7}. Deleted on $(jq -r '.expires_at[:10]' "$out"), or when this pull request is closed."
  comment "$text"
else
  text="Version \`$version\` is live: $url"
fi
echo "$text" >> "$GITHUB_STEP_SUMMARY"
