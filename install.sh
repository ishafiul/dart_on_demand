#!/usr/bin/env bash
# Install Dart on Demand on a Linux server: the deploy service (API and
# console) and a node that runs the apps, both under systemd.
#
#   curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash
#
# With options (after `bash -s --`):
#
#   curl -fsSL .../install.sh | sudo bash -s -- \
#     --public-url https://deploy.example.com \
#     --apps-url 'https://{app}.example.com'
#
# Run it again to update to the latest release. Your settings and data are
# kept, and the last three releases stay in /opt/dod/releases for rollback.
#
# It downloads a release built by GitHub Actions (.github/workflows/release.yml)
# and checks it against the release's SHA256SUMS: a few seconds, no compilers.
# --from-source builds instead, as before: Rust and Node go into
# /opt/dod/toolchain, and it takes several minutes and about 4 GB of memory.
#
# Starting on an S3-compatible bucket (RustFS, Cloudflare R2, AWS S3), so more
# machines can join later, instead of a folder on this server:
#
#   curl -fsSL .../install.sh | sudo bash -s -- \
#     --public-url https://deploy.example.com \
#     --bucket s3://dod-production --s3-endpoint http://10.0.0.5:9000
#
# The keys are asked for on the terminal (or DOD_S3_ACCESS_KEY_ID and
# DOD_S3_SECRET_ACCESS_KEY), so they stay out of your shell history. The
# bucket is checked (and created if missing) before anything starts.
#
# When it's done it prints a link: open it to create your admin account in
# the browser. Everyone else is invited from the console.
#
# Caddy serves ports 80 and 443 in front of both services. Until you add a
# domain, the console is at http://<server ip> and apps at
# http://<app>.<server ip>.sslip.io (no DNS setup). Add your domains in the
# console, under Domains: certificates come from Let's Encrypt on their own.
#
# Options (or the environment variable in brackets):
#   --no-caddy            no Caddy: you put your own proxy or tunnel in front
#                         [DOD_NO_CADDY=1], and set these:
#   --public-url URL      where people reach the console and API [DOD_PUBLIC_URL]
#                         default: http://<listen address>:8100
#   --apps-url PATTERN    where apps are reached, with {app} [DOD_APPS_URL]
#                         e.g. https://{app}.example.com
#   --listen ADDR         the address both services listen on [DOD_LISTEN]
#                         default 127.0.0.1; 0.0.0.0 serves on every
#                         interface, without HTTPS (implies --no-caddy)
#   --caddy               add Caddy to a server installed without it, so its
#                         domains and HTTPS are set in the console; ports 80
#                         and 443 must be free (stop your own proxy first)
#   --public-ip IP        this server's public IPv4 address [DOD_PUBLIC_IP]
#                         (found on its own)
#   --peer-address ADDR   how this server's other machines reach this one, like
#                         10.0.0.5 or node.example.com:9091 [DOD_PEER_ADDRESS];
#                         default: its public address, on port 8091
#
# Another machine for the same apps (a second node): the console's Fleet page
# gives the command, with this machine's token:
#
#   curl -fsSL .../install.sh | sudo bash -s -- --join https://deploy.example.com --token dodn_...
#
# It installs only the node, which gets the shared bucket's settings from the
# deploy service. The apps must be in an S3 bucket first (dod-server bucket move).
#   --bucket s3://NAME    keep apps in this S3 bucket, on a first install [DOD_BUCKET]
#                         (any bucket name; an installed server moves with
#                         dod-server bucket move instead)
#   --s3-endpoint URL     the bucket's S3 endpoint [DOD_S3_ENDPOINT]
#                         RustFS: http://<host>:9000, R2: https://<account>.r2.cloudflarestorage.com
#   --s3-region REGION    [DOD_S3_REGION], default us-east-1 (R2: auto)
#   --join URL            join the deploy service at URL as a node [DOD_JOIN]
#                         On a machine that joined already, it gets the
#                         bucket's settings again (after its keys changed)
#   --token TOKEN         this node's token, from the Fleet page [DOD_NODE_TOKEN]
#                         (not needed to join again)
#   --allow-http          join over plain HTTP: the bucket's keys and app
#                         secrets travel unencrypted, so only on a private
#                         network [DOD_ALLOW_HTTP=1]
#
#   --take-over           make this machine, which joined, the main server: for
#                         when the main server is lost. Puts back the newest
#                         backup from the bucket, so it asks for the recovery
#                         key [DOD_TAKE_OVER=1, DOD_BACKUP_KEY]
#
#   --version TAG         install this release, like v0.4.0 [DOD_VERSION],
#                         default: the latest one
#   --from-source         build from source instead of downloading a release
#                         [DOD_FROM_SOURCE=1]; --branch and --src imply it
#   --branch NAME         the git branch to build [DOD_BRANCH], default main
#   --repo URL            the git repository [DOD_REPO]
#   --src DIR             build this source tree instead of cloning (development)
#   --no-sandbox          install even if apps can't be sandboxed on this
#                         machine [DOD_NO_SANDBOX=1]: apps then aren't kept
#                         apart, so only run apps you trust
#   --uninstall           stop and remove the services and programs; keeps
#                         /etc/dod and /var/lib/dod (add --purge to remove them)
#
# What goes where:
#   /opt/dod/current        the installed release (bin/, console/, dart-sdk, lib/)
#   /opt/dod/releases       it and the two before it
#   /opt/dod/src            the source, with --from-source
#   /etc/dod/dod.env        settings for both services (edit, then restart)
#   /etc/dod/node.env       this node's token for the deploy service
#   /var/lib/dod            data: accounts, secrets key, bucket, app data
#   dod-api, dod-node       the systemd services (and dod-caddy, ports 80 and 443)
#   dod-update.path         updates this machine when the console's Fleet page asks
#   dod-server              the deploy service's server commands (bucket move, node add)
#   dod                     the CLI
set -euo pipefail

REPO="${DOD_REPO:-https://github.com/ishafiul/dart_on_demand.git}"
BRANCH="${DOD_BRANCH:-main}"
WANTED="${DOD_VERSION:-latest}"
FROM_SOURCE="${DOD_FROM_SOURCE:-0}"
# Where releases are downloaded from (another fork's, or a mirror).
RELEASES="${DOD_RELEASES:-https://github.com/ishafiul/dart_on_demand/releases}"
PUBLIC_URL="${DOD_PUBLIC_URL:-}"
APPS_URL="${DOD_APPS_URL:-}"
LISTEN="${DOD_LISTEN:-127.0.0.1}"
PUBLIC_IP="${DOD_PUBLIC_IP:-}"
PEER_ADDRESS="${DOD_PEER_ADDRESS:-}"
NO_SANDBOX="${DOD_NO_SANDBOX:-0}"
# auto: on a first install unless --no-caddy, --listen 0.0.0.0 or your own
# URLs; on an update, as installed. 1: --caddy, 0: --no-caddy.
CADDY="${DOD_CADDY:-auto}"
[[ "${DOD_NO_CADDY:-0}" == 1 ]] && CADDY=0
JOIN="${DOD_JOIN:-}"
BUCKET="${DOD_BUCKET:-}"
S3_ENDPOINT_OPT="${DOD_S3_ENDPOINT:-}"
S3_REGION_OPT="${DOD_S3_REGION:-us-east-1}"
S3_KEY_ID="${DOD_S3_ACCESS_KEY_ID:-}"
S3_SECRET="${DOD_S3_SECRET_ACCESS_KEY:-}"
JOIN_TOKEN="${DOD_NODE_TOKEN:-}"
ALLOW_HTTP="${DOD_ALLOW_HTTP:-0}"
TAKE_OVER="${DOD_TAKE_OVER:-0}"
BACKUP_KEY="${DOD_BACKUP_KEY:-}"
SRC_DIR=""
UNINSTALL=0
PURGE=0

PREFIX=/opt/dod
ETC=/etc/dod
DATA=/var/lib/dod
SERVICE_USER=dod
API_PORT=8100
NODE_PORT=8080
# The node's Postgres pool, for apps whose clients can't use its Unix socket;
# the apps firewall lets apps reach this port.
PG_PORT=8090
FIREWALL=/usr/local/lib/dod/apps-firewall
# Run by dod-update.service when the console asks this machine to update.
UPDATER=/usr/local/lib/dod/update
# Caddy, from its GitHub releases, checked against its published SHA-512s.
CADDY_VERSION=2.11.9
CADDY_SOCKET=/run/dod-caddy/admin.sock

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[33mwarning:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

while [[ $# -gt 0 ]]; do
  case "$1" in
    # Older instructions: the admin is now made in the browser.
    --admin-email) shift 2 ;;
    --public-url) PUBLIC_URL="${2:?}"; shift 2 ;;
    --apps-url) APPS_URL="${2:?}"; shift 2 ;;
    --listen) LISTEN="${2:?}"; shift 2 ;;
    --public-ip) PUBLIC_IP="${2:?}"; shift 2 ;;
    --peer-address) PEER_ADDRESS="${2:?}"; shift 2 ;;
    --version) WANTED="${2:?}"; shift 2 ;;
    --from-source) FROM_SOURCE=1; shift ;;
    --branch) BRANCH="${2:?}"; FROM_SOURCE=1; shift 2 ;;
    --repo) REPO="${2:?}"; shift 2 ;;
    --src) SRC_DIR="${2:?}"; FROM_SOURCE=1; shift 2 ;;
    --no-sandbox) NO_SANDBOX=1; shift ;;
    --caddy) CADDY=1; shift ;;
    --no-caddy) CADDY=0; shift ;;
    --bucket) BUCKET="${2:?}"; shift 2 ;;
    --s3-endpoint) S3_ENDPOINT_OPT="${2:?}"; shift 2 ;;
    --s3-region) S3_REGION_OPT="${2:?}"; shift 2 ;;
    --join) JOIN="${2:?}"; shift 2 ;;
    --token) JOIN_TOKEN="${2:?}"; shift 2 ;;
    --allow-http) ALLOW_HTTP=1; shift ;;
    --take-over) TAKE_OVER=1; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    --purge) PURGE=1; shift ;;
    -h|--help)
      if [[ -f "$0" ]]; then sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'
      else echo "Options: see the top of install.sh in the repository."; fi
      exit 0 ;;
    *) die "unknown option: $1 (--help lists them)" ;;
  esac
done

# --- checks -----------------------------------------------------------------

[[ "$(uname -s)" == Linux ]] || die "this installer is for Linux"
[[ "$(id -u)" == 0 ]] || die "run it as root: curl -fsSL ... | sudo bash"
[[ -d /run/systemd/system ]] || die "systemd isn't running here; the services need it"
case "$(uname -m)" in
  x86_64|amd64) NODE_ARCH=x64 ;;
  aarch64|arm64) NODE_ARCH=arm64 ;;
  *) die "unsupported CPU: $(uname -m) (x86_64 and arm64 are)" ;;
esac
# Where apps are reached. Only what an address is made of: it goes into
# dod.env, which root's shell reads too.
is_apps_url() {
  local re='^https?://[A-Za-z0-9._-]*\{app\}[A-Za-z0-9._-]*(:[0-9]{1,5})?/?$'
  [[ "$1" =~ $re ]]
}
[[ -z "$APPS_URL" ]] || is_apps_url "$APPS_URL" || die "--apps-url wants an address with {app} in it, like https://{app}.example.com"
is_ipv4() { [[ "$1" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]]; }
[[ -z "$PUBLIC_IP" ]] || is_ipv4 "$PUBLIC_IP" || die "--public-ip wants an IPv4 address, like 203.0.113.5"
[[ -z "$PEER_ADDRESS" || "$PEER_ADDRESS" =~ ^[A-Za-z0-9.:-]+$ || "$PEER_ADDRESS" =~ ^\[[0-9a-fA-F:]+\](:[0-9]{1,5})?$ ]] ||
  die "--peer-address wants an address or a name, with or without a port: 10.0.0.5, node.example.com:9091"
if [[ -n "$BUCKET" ]]; then
  [[ -z "$JOIN" ]] || die "--bucket is for the first server; a machine that joins gets the bucket from it"
  [[ "$BUCKET" =~ ^s3://[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$ ]] ||
    die "--bucket wants s3://<name>: 3-63 lowercase letters, digits, dots and hyphens, like s3://dod-production"
  [[ -n "$S3_ENDPOINT_OPT" ]] || die "--bucket needs --s3-endpoint, like http://10.0.0.5:9000 (RustFS) or https://<account>.r2.cloudflarestorage.com (R2)"
  [[ "$S3_ENDPOINT_OPT" == http://* || "$S3_ENDPOINT_OPT" == https://* ]] || die "--s3-endpoint wants a URL, like http://10.0.0.5:9000"
  # Asked now, before the downloads, and only for a first install.
  if [[ ! -f "$ETC/dod.env" ]]; then
    if [[ -z "$S3_KEY_ID" || -z "$S3_SECRET" ]]; then
      (: </dev/tty) 2>/dev/null || die "no terminal to ask for the bucket's keys: set DOD_S3_ACCESS_KEY_ID and DOD_S3_SECRET_ACCESS_KEY"
    fi
    [[ -n "$S3_KEY_ID" ]] || { read -rp "Access key ID for $BUCKET: " S3_KEY_ID </dev/tty; }
    [[ -n "$S3_SECRET" ]] || { read -rsp "Secret access key for $BUCKET: " S3_SECRET </dev/tty; echo >/dev/tty; }
    [[ -n "$S3_KEY_ID" && -n "$S3_SECRET" ]] || die "the bucket's access key ID and secret are both needed"
    [[ "$S3_KEY_ID$S3_SECRET$S3_ENDPOINT_OPT$S3_REGION_OPT" != *"'"* ]] || die "the S3 settings can't contain a single quote"
  fi
fi
if [[ -n "$JOIN" ]]; then
  [[ "$JOIN" == http://* || "$JOIN" == https://* ]] || die "--join wants the deploy service's address, like https://deploy.example.com"
  JOIN="${JOIN%/}"
  if [[ -f "$ETC/dod.env" ]]; then
    ! grep -q '^API_ADDR=' "$ETC/dod.env" || die "this machine runs the deploy service itself, so it can't join another one"
    [[ -n "$JOIN_TOKEN" ]] || JOIN_TOKEN="$(sed -n 's/^RUNTIME_NODE_TOKEN=//p' "$ETC/node.env" 2>/dev/null | tail -1)"
  fi
  if [[ "$JOIN" == http://* && "$ALLOW_HTTP" != 1 && ! "$JOIN" =~ ^http://(localhost|127\.0\.0\.1)(:|/|$) ]]; then
    die "$JOIN is plain HTTP: this machine would get the bucket's keys and app secrets unencrypted.
  Set the console's domain first (under Domains) and use the https:// address, or add --allow-http on a private network"
  fi
  [[ "$JOIN_TOKEN" == dodn_* ]] || die "--join needs --token dodn_...: add the node on the console's Fleet page to get both"
fi

if [[ "$TAKE_OVER" == 1 && "$UNINSTALL" == 0 ]]; then
  [[ -z "$JOIN$BUCKET" ]] || die "--take-over uses the bucket this machine has: leave out --join and --bucket"
  [[ -f "$ETC/dod.env" ]] || die "--take-over is for a machine that joined. On a new one: install with --bucket, then sudo dod-server restore latest"
  ! grep -q '^API_ADDR=' "$ETC/dod.env" || die "this machine is a main server already"
  if [[ -z "$BACKUP_KEY" ]]; then
    (: </dev/tty) 2>/dev/null || die "no terminal to ask for the recovery key: set DOD_BACKUP_KEY"
    read -rsp "Recovery key of the main server (from: dod-server backup key): " BACKUP_KEY </dev/tty; echo >/dev/tty
  fi
  [[ -n "$BACKUP_KEY" ]] || die "the recovery key is needed: no backup opens without it"
  # As on a first install.
  if [[ "$CADDY" == auto ]]; then [[ -n "$PUBLIC_URL$APPS_URL" ]] && CADDY=0 || CADDY=1; fi
  [[ "$CADDY" == 1 || -n "$PUBLIC_URL" ]] || die "without Caddy, say where people reach the console: --public-url https://deploy.example.com"
fi

# Caddy in front (ports 80 and 443, certificates), or a proxy of your own.
if [[ "$TAKE_OVER" == 1 ]]; then
  :
elif [[ -n "$JOIN" ]] || { [[ -f "$ETC/dod.env" ]] && ! grep -q '^API_ADDR=' "$ETC/dod.env"; }; then
  [[ "$CADDY" != 1 || "$UNINSTALL" == 1 ]] || die "--caddy is for the server with the console; a machine that joined runs apps only"
  CADDY=0
elif [[ "$CADDY" == auto ]]; then
  if [[ -f "$ETC/dod.env" ]]; then
    if grep -q '^API_CADDY_ADMIN=' "$ETC/dod.env"; then CADDY=1; else CADDY=0; fi
  elif [[ "$LISTEN" != 127.0.0.1 || -n "$PUBLIC_URL$APPS_URL" ]]; then
    CADDY=0
  else
    CADDY=1
  fi
fi
if [[ "$CADDY" == 1 && "$UNINSTALL" == 0 ]]; then
  [[ "$LISTEN" == 127.0.0.1 ]] || die "--listen is for serving without Caddy: with Caddy, it serves ports 80 and 443 and both services stay on 127.0.0.1"
  if [[ ! -f "$ETC/dod.env" && -n "$PUBLIC_URL$APPS_URL" ]]; then
    die "with Caddy, set your domains in the console after installing (under Domains); or install with --no-caddy and your own proxy"
  fi
  if ! systemctl is-active -q dod-caddy.service 2>/dev/null; then
    # Without ss (a minimal system), Caddy itself says so when it starts.
    busy="$(ss -Hltn '( sport = :80 or sport = :443 )' 2>/dev/null | awk '{ print $4 }' | tr '\n' ' ')" || busy=""
    [[ -z "$busy" ]] ||
      die "Caddy needs ports 80 and 443, and something listens there already ($busy). Stop it (nginx, apache?), or install with --no-caddy and keep your own proxy"
  fi
fi

# --- uninstall --------------------------------------------------------------

if [[ "$UNINSTALL" == 1 ]]; then
  say "Removing Dart on Demand"
  systemctl disable --now dod-update.path dod-node.service dod-api.service dod-caddy.service 2>/dev/null || true
  rm -f /etc/systemd/system/dod-api.service /etc/systemd/system/dod-node.service /etc/systemd/system/dod-caddy.service \
    /etc/systemd/system/dod-update.path /etc/systemd/system/dod-update.service "$UPDATER"
  systemctl daemon-reload
  rm -f /usr/local/bin/dod /usr/local/bin/dod-server /etc/apparmor.d/dod-bwrap "$FIREWALL"
  nft delete table inet dod_apps 2>/dev/null || true
  rm -rf "$PREFIX"
  if [[ "$PURGE" == 1 ]]; then
    rm -rf "$ETC" "$DATA"
    userdel "$SERVICE_USER" 2>/dev/null || true
    echo "Removed everything, settings and data included."
  else
    echo "Kept your settings ($ETC) and data ($DATA). --uninstall --purge removes them too."
  fi
  exit 0
fi

# --- system packages --------------------------------------------------------

say "Installing system packages"
if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  pkgs=(curl ca-certificates unzip tar bubblewrap util-linux nftables)
  [[ "$FROM_SOURCE" == 1 ]] && pkgs+=(git xz-utils build-essential pkg-config)
  apt-get install -y -qq "${pkgs[@]}" >/dev/null
elif command -v dnf >/dev/null; then
  pkgs=(curl ca-certificates unzip tar bubblewrap util-linux nftables)
  [[ "$FROM_SOURCE" == 1 ]] && pkgs+=(git xz gcc gcc-c++ make pkgconf-pkg-config)
  dnf install -y -q "${pkgs[@]}"
else
  die "no apt-get or dnf here: install curl, unzip, tar and bubblewrap (and git, xz and a C compiler for --from-source), then run this again"
fi

# --- a release, or the source -----------------------------------------------

mkdir -p "$PREFIX"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# Downloads $1 to $2, or explains why it can't.
fetch() { curl -fsSL --retry 3 -o "$2" "$1" || die "can't download $1"; }

if [[ "$FROM_SOURCE" == 0 ]]; then
  asset="dod-server-linux-$NODE_ARCH.tar.gz"
  if [[ "$WANTED" == latest ]]; then base="$RELEASES/latest/download"; else base="$RELEASES/download/$WANTED"; fi
  say "Downloading Dart on Demand ($WANTED, linux-$NODE_ARCH)"
  curl -fsSL --retry 3 -o "$TMP/$asset" "$base/$asset" ||
    die "can't download $base/$asset: is $WANTED a release? They're listed at $RELEASES (or install with --from-source)"
  fetch "$base/SHA256SUMS" "$TMP/SHA256SUMS"
  want="$(awk -v f="$asset" '$2 == f || $2 == "*" f { print $1 }' "$TMP/SHA256SUMS")"
  got="$(sha256sum "$TMP/$asset" | cut -d' ' -f1)"
  [[ -n "$want" && "$want" == "$got" ]] || die "$asset doesn't match the release's SHA256SUMS: not installing it"
  # SHA256SUMS comes from the same place as the download. The attestation says
  # that the release workflow built it; reading one takes a signed-in gh.
  if [[ "$RELEASES" == "${REPO%.git}/releases" && "${DOD_SKIP_ATTESTATION:-}" != 1 ]] &&
    command -v gh >/dev/null && gh attestation verify --help >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
    slug="${REPO#https://github.com/}"
    slug="${slug%.git}"
    gh attestation verify "$TMP/$asset" --repo "$slug" --signer-workflow "$slug/.github/workflows/release.yml" >/dev/null 2>"$TMP/attest" ||
      die "gh can't confirm that $slug's release workflow built $asset: $(tail -n 1 "$TMP/attest") (DOD_SKIP_ATTESTATION=1 installs it without this check)"
    echo "  built by $slug's release workflow (checked with gh)"
  fi
  tar -xzf "$TMP/$asset" -C "$TMP"
  PKG="$TMP/dod-server-linux-$NODE_ARCH"
  VERSION="$(cat "$PKG/VERSION")"
  DART_VERSION="$(cat "$PKG/DART_VERSION")"
  BIN_DIR="$PKG/bin"
  CONSOLE_DIR="$PKG/console"
  RUST_HTTP_SO="$PKG/lib/librust_http.so"

  # The Dart SDK the node runs apps with, from Dart's own archive.
  DART_HOME="$PREFIX/dart/$DART_VERSION"
  if [[ ! -x "$DART_HOME/bin/dartaotruntime" ]]; then
    say "Downloading Dart $DART_VERSION"
    zip="dartsdk-linux-$NODE_ARCH-release.zip"
    url="https://storage.googleapis.com/dart-archive/channels/stable/release/$DART_VERSION/sdk/$zip"
    fetch "$url" "$TMP/$zip"
    fetch "$url.sha256sum" "$TMP/$zip.sha256sum"
    [[ "$(cut -d' ' -f1 "$TMP/$zip.sha256sum")" == "$(sha256sum "$TMP/$zip" | cut -d' ' -f1)" ]] ||
      die "$zip doesn't match its published SHA-256: not installing it"
    unzip -q "$TMP/$zip" -d "$TMP/dart"
    mkdir -p "$PREFIX/dart"
    rm -rf "$DART_HOME"
    mv "$TMP/dart/dart-sdk" "$DART_HOME"
  fi
  if [[ -d "$PREFIX/toolchain" || -d "$PREFIX/src" ]]; then
    echo "  (only --from-source uses $PREFIX/toolchain and $PREFIX/src: remove them to free a few GB)"
  fi
else
  # --- source -----------------------------------------------------------------

  if [[ -n "$SRC_DIR" ]]; then
    SRC="$(cd "$SRC_DIR" && pwd)"
    say "Building the source in $SRC"
  else
    SRC="$PREFIX/src"
    if [[ -d "$SRC/.git" ]]; then
      say "Updating the source ($BRANCH)"
      git -C "$SRC" remote set-url origin "$REPO"
      git -C "$SRC" fetch --depth 1 origin "$BRANCH"
      git -C "$SRC" checkout -q -B "$BRANCH" FETCH_HEAD
      git -C "$SRC" reset -q --hard FETCH_HEAD
    else
      say "Getting the source ($REPO, $BRANCH)"
      rm -rf "$SRC"
      git clone -q --depth 1 --branch "$BRANCH" "$REPO" "$SRC"
    fi
  fi
  VERSION="$(git -C "$SRC" rev-parse --short HEAD 2>/dev/null || echo local)"

  tool_version() { awk -v t="$1" '$1 == t { print $2 }' "$SRC/.tool-versions"; }
  RUST_VERSION="$(tool_version rust)"
  NODE_VERSION="$(tool_version nodejs)"
  PNPM_VERSION="$(tool_version pnpm)"
  [[ -n "$RUST_VERSION" && -n "$NODE_VERSION" && -n "$PNPM_VERSION" ]] || die "can't read the tool versions from $SRC/.tool-versions"

  # --- toolchains (kept in /opt/dod/toolchain, not on the system PATH) --------

  TOOLS="$PREFIX/toolchain"
  export RUSTUP_HOME="$TOOLS/rustup" CARGO_HOME="$TOOLS/cargo"
  NODE_HOME="$TOOLS/node-$NODE_VERSION"
  export PATH="$CARGO_HOME/bin:$NODE_HOME/bin:$PATH"

  if [[ ! -x "$CARGO_HOME/bin/rustup" ]]; then
    say "Installing Rust $RUST_VERSION"
    curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --no-modify-path --profile minimal --default-toolchain "$RUST_VERSION" >/dev/null
  else
    rustup toolchain list | grep -q "^$RUST_VERSION" || { say "Installing Rust $RUST_VERSION"; rustup toolchain install -q --profile minimal "$RUST_VERSION"; }
    rustup default "$RUST_VERSION" >/dev/null
  fi

  if [[ ! -x "$NODE_HOME/bin/node" ]]; then
    say "Installing Node $NODE_VERSION"
    tmp="$(mktemp -d)"
    curl -fsSL "https://nodejs.org/dist/v$NODE_VERSION/node-v$NODE_VERSION-linux-$NODE_ARCH.tar.xz" | tar -xJ -C "$tmp"
    rm -rf "$NODE_HOME"
    mv "$tmp/node-v$NODE_VERSION-linux-$NODE_ARCH" "$NODE_HOME"
    rmdir "$tmp"
  fi
  if [[ "$(pnpm --version 2>/dev/null || true)" != "$PNPM_VERSION" ]]; then
    say "Installing pnpm $PNPM_VERSION"
    npm install -g --silent "pnpm@$PNPM_VERSION" >/dev/null
  fi

  # --- build ------------------------------------------------------------------

  say "Building the services (several minutes the first time)"
  (cd "$SRC" && BUILD_EXAMPLES=0 ./build.sh)

  say "Building the console"
  (cd "$SRC/web" && CI=1 pnpm install --frozen-lockfile --silent && pnpm --filter console build >/dev/null)

  # The Dart SDK the build used (env.sh picks its version).
  # shellcheck disable=SC1091
  DART_VERSION="$(cd "$SRC" && unset DART_SDK RUST_HTTP_LIB && source ./env.sh && echo "$DART_VERSION")"
  DART_HOME="$PREFIX/dart/$DART_VERSION"
  if [[ ! -x "$DART_HOME/bin/dartaotruntime" ]]; then
    mkdir -p "$PREFIX/dart"
    rm -rf "$DART_HOME"
    cp -a "$SRC/.cache/dart-sdk" "$DART_HOME"
  fi
  BIN_DIR="$SRC/target/release"
  CONSOLE_DIR="$SRC/web/apps/console/dist/client"
  RUST_HTTP_SO="$SRC/.cache/lib/librust_http.so"
fi

# --- install the release ----------------------------------------------------

RELEASE="$PREFIX/releases/$VERSION-$(date +%Y%m%d%H%M%S)"
say "Installing release $(basename "$RELEASE")"
mkdir -p "$RELEASE/bin" "$RELEASE/lib"
for b in api runtime dod; do install -m 755 "$BIN_DIR/$b" "$RELEASE/bin/$b"; done
cp -a "$CONSOLE_DIR" "$RELEASE/console"
install -m 644 "$RUST_HTTP_SO" "$RELEASE/lib/librust_http.so"
ln -s "$DART_HOME" "$RELEASE/dart-sdk"
ln -sfn "$RELEASE" "$PREFIX/current.new"
mv -T "$PREFIX/current.new" "$PREFIX/current"
# Keep the last three releases, to roll back by pointing current at one.
ls -1dt "$PREFIX"/releases/*/ | tail -n +4 | xargs -r rm -rf

# --- Caddy -------------------------------------------------------------------

if [[ "$CADDY" == 1 ]]; then
  CADDY_BIN="$PREFIX/caddy/$CADDY_VERSION/caddy"
  if [[ ! -x "$CADDY_BIN" ]]; then
    say "Downloading Caddy $CADDY_VERSION"
    if [[ "$NODE_ARCH" == arm64 ]]; then caddy_arch=arm64; else caddy_arch=amd64; fi
    tgz="caddy_${CADDY_VERSION}_linux_$caddy_arch.tar.gz"
    base="https://github.com/caddyserver/caddy/releases/download/v$CADDY_VERSION"
    fetch "$base/$tgz" "$TMP/$tgz"
    fetch "$base/caddy_${CADDY_VERSION}_checksums.txt" "$TMP/caddy-sums.txt"
    want="$(awk -v f="$tgz" '$2 == f { print $1 }' "$TMP/caddy-sums.txt")"
    [[ -n "$want" && "$want" == "$(sha512sum "$TMP/$tgz" | cut -d' ' -f1)" ]] ||
      die "$tgz doesn't match Caddy's published SHA-512: not installing it"
    mkdir -p "$TMP/caddy" "$(dirname "$CADDY_BIN")"
    tar -xzf "$TMP/$tgz" -C "$TMP/caddy" caddy
    install -m 755 "$TMP/caddy/caddy" "$CADDY_BIN"
  fi
fi

# --- user, directories, settings --------------------------------------------

id "$SERVICE_USER" >/dev/null 2>&1 || useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin "$SERVICE_USER"
install -d -m 750 -o "$SERVICE_USER" -g "$SERVICE_USER" "$DATA" "$DATA/bucket" "$DATA/node" "$DATA/cache" "$DATA/tmp"
install -d -m 750 -o root -g "$SERVICE_USER" "$ETC"


# This server's public IPv4 address. On a cloud server the machine's own
# address is usually a private one (10.x), so ask Cloudflare's trace page
# what address our requests come from, and fall back to the local one.
public_ip() {
  local ip
  ip="$(curl -4 -fsS --max-time 5 https://1.1.1.1/cdn-cgi/trace 2>/dev/null | sed -n 's/^ip=//p')"
  is_ipv4 "$ip" || ip="$(hostname -I 2>/dev/null | tr ' ' '\n' | grep -E '^([0-9]{1,3}\.){3}[0-9]{1,3}$' | head -1)"
  is_ipv4 "$ip" && echo "$ip"
}

# For new installs' dod.env: what apps may reach on private networks.
private_network() {
  echo
  echo "# Apps can't reach other machines on private networks (10.x, 192.168.x and"
  echo "# such), except those listed here: addresses, networks or address:port,"
  echo "# for all apps or for one by its id: 10.0.0.5,shop-k3f9x2=10.0.0.6:5432"
  echo "RUNTIME_APPS_PRIVATE_NETWORK=off"
  echo "RUNTIME_APPS_PRIVATE_ALLOW="
}

# A value for dod.env, quoted for both systemd and bash.
quoted() { [[ "$1" != *"'"* ]] || die "a setting can't contain a single quote: $1"; printf "'%s'" "$1"; }

if [[ -n "$BUCKET" && -f "$ETC/dod.env" ]]; then
  current="$(sed -n "s/^RUNTIME_BUCKET=//p" "$ETC/dod.env" | tr -d "'\"" | tail -1)"
  [[ "$current" == "$BUCKET" ]] ||
    die "this server is installed already and keeps apps in $current. To move them: sudo dod-server bucket move $BUCKET"
elif [[ -n "$BUCKET" ]]; then
  say "Checking $BUCKET at $S3_ENDPOINT_OPT"
  # Exported in a subshell, so the keys never show in the process list.
  ( export S3_ENDPOINT="$S3_ENDPOINT_OPT" AWS_REGION="$S3_REGION_OPT" AWS_ACCESS_KEY_ID="$S3_KEY_ID" AWS_SECRET_ACCESS_KEY="$S3_SECRET"
    cd "$DATA" && runuser -p -u "$SERVICE_USER" -- "$PREFIX/current/bin/api" bucket check "$BUCKET" ) ||
    die "can't use $BUCKET: check the endpoint and keys (nothing was set up; run this again to retry)"
fi

if [[ -n "$JOIN" ]]; then
  say "Getting the shared bucket's settings from $JOIN"
  resp="$(curl -sS --max-time 20 -w '\n%{http_code}' -H "authorization: Bearer $JOIN_TOKEN" "$JOIN/v1/node/config")" ||
    die "can't reach $JOIN"
  code="${resp##*$'\n'}"
  body="${resp%$'\n'*}"
  field() { sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p" <<<"$body"; }
  case "$code" in
    200) ;;
    401) die "$JOIN doesn't know this token: add the node again on the Fleet page and use the new command" ;;
    *) die "$JOIN answered $code: $(field error)" ;;
  esac
  bucket="$(field bucket)"
  [[ "$bucket" == s3://* ]] || die "no shared bucket in $JOIN's answer: $body"
  APPS_URL="${APPS_URL:-$(field apps_url)}"
  [[ -z "$APPS_URL" ]] || is_apps_url "$APPS_URL" || die "$JOIN gave an address for apps that isn't one: $APPS_URL"
  shared_settings() {
    echo "RUNTIME_BUCKET=$(quoted "$bucket")"
    echo "S3_ENDPOINT=$(quoted "$(field s3_endpoint)")"
    echo "AWS_REGION=$(quoted "$(field s3_region)")"
    echo "AWS_ACCESS_KEY_ID=$(quoted "$(field s3_access_key_id)")"
    echo "AWS_SECRET_ACCESS_KEY=$(quoted "$(field s3_secret_access_key)")"
  }
fi

if [[ "$TAKE_OVER" == 1 ]]; then
  if [[ "$CADDY" == 1 ]]; then
    [[ -n "$PUBLIC_IP" ]] || PUBLIC_IP="$(public_ip || true)"
    [[ -n "$PUBLIC_IP" ]] || die "couldn't find this server's public IP: pass --public-ip"
    # The domains set in the console are in the backup, and win over these.
    PUBLIC_URL="http://$PUBLIC_IP"
    APPS_URL="http://{app}.$PUBLIC_IP.sslip.io"
  fi
  [[ -n "$APPS_URL" ]] || APPS_URL="$(sed -n 's/^RUNTIME_PUBLIC_URL=//p' "$ETC/dod.env" | tr -d "'\"" | tail -1)"
  [[ -z "$APPS_URL" ]] || is_apps_url "$APPS_URL" || die "RUNTIME_PUBLIC_URL in $ETC/dod.env isn't an address with {app} in it: $APPS_URL"
  deploy_service() {
    echo
    echo "# The deploy service and console, since this machine took over."
    echo "API_ADDR=127.0.0.1:$API_PORT"
    echo "API_PUBLIC_URL=$PUBLIC_URL"
    [[ -z "$APPS_URL" ]] || echo "API_APP_URL=$(quoted "$APPS_URL")"
    echo "API_CONSOLE_DIR=$PREFIX/current/console"
    echo "API_SECRET_KEY_FILE=$DATA/secret.key"
    echo "API_TMP=$DATA/tmp"
    echo "DATABASE_URL=sqlite://$DATA/api.db?mode=rwc"
  }
  say "Putting back the newest backup"
  deploy_service > "$TMP/deploy-service.env"
  # Before any setting changes, so that this can be run again if it fails.
  # Its own node keeps its token: the backup knows this machine.
  ( set -a; . "$ETC/dod.env"; . "$ETC/node.env"; . "$TMP/deploy-service.env"; API_BACKUP_KEY="$BACKUP_KEY"; set +a
    cd "$DATA" && runuser -p -u "$SERVICE_USER" -- "$PREFIX/current/bin/api" restore latest --replace ) ||
    die "nothing was changed: this machine still runs apps as before"
  say "Adding the deploy service to $ETC/dod.env"
  tmp="$(mktemp "$ETC/.dod.env.XXXXXX")"
  # An address made of the old server's IP leads nowhere now.
  old_url="$(sed -n '/^RUNTIME_PUBLIC_URL=.*sslip\.io/p' "$ETC/dod.env" | tail -1)"
  { grep -v '^RUNTIME_API=' "$ETC/dod.env" | { if [[ -n "$old_url" ]]; then sed "s|^RUNTIME_PUBLIC_URL=.*|RUNTIME_PUBLIC_URL=$(quoted "$APPS_URL")|"; else cat; fi; }; cat "$TMP/deploy-service.env"; echo "RUNTIME_API=http://127.0.0.1:$API_PORT"; } > "$tmp"
  chown root:"$SERVICE_USER" "$tmp"
  chmod 640 "$tmp"
  mv "$tmp" "$ETC/dod.env"
elif [[ -n "$JOIN" && -f "$ETC/dod.env" ]]; then
  say "Updating the shared bucket's settings in $ETC/dod.env"
  settings="$(shared_settings)" || exit 1
  tmp="$(mktemp "$ETC/.dod.env.XXXXXX")"
  grep -vE '^(RUNTIME_BUCKET|S3_ENDPOINT|AWS_REGION|AWS_ACCESS_KEY_ID|AWS_SECRET_ACCESS_KEY|RUNTIME_API)=' "$ETC/dod.env" > "$tmp" || true
  printf '%s\nRUNTIME_API=%s\n' "$settings" "$JOIN" >> "$tmp"
  chown root:"$SERVICE_USER" "$tmp"
  chmod 640 "$tmp"
  mv "$tmp" "$ETC/dod.env"
elif [[ -n "$JOIN" ]]; then
  settings="$(shared_settings)" || exit 1
  say "Writing $ETC/dod.env"
  {
    echo "# Dart on Demand settings for this node, which joined $JOIN."
    echo "# Edit, then: systemctl restart dod-node"
    echo
    echo "# The shared bucket, from the deploy service."
    echo "$settings"
    echo
    echo "# The node that runs apps."
    if [[ "$LISTEN" == 127.0.0.1 ]]; then echo "RUNTIME_PORT=$NODE_PORT"; else echo "RUNTIME_LISTEN=$LISTEN:$NODE_PORT"; fi
    [[ -n "$APPS_URL" ]] && echo "RUNTIME_PUBLIC_URL=$(quoted "$APPS_URL")"
    echo "RUNTIME_API=$JOIN"
    echo "RUNTIME_DATA=$DATA/node"
    echo "RUNTIME_CACHE=$DATA/cache"
    echo "RUNTIME_AOT_BIN=$PREFIX/current/dart-sdk/bin/dartaotruntime"
    echo "RUST_HTTP_LIB=$PREFIX/current/lib/librust_http.so"
    echo "DART_SDK=$PREFIX/current/dart-sdk"
    private_network
  } > "$ETC/dod.env"
  chown root:"$SERVICE_USER" "$ETC/dod.env"
  chmod 640 "$ETC/dod.env"
elif [[ ! -f "$ETC/dod.env" ]]; then
  host="$LISTEN"
  if [[ "$LISTEN" == 0.0.0.0 ]]; then
    [[ -n "$PUBLIC_IP" ]] || PUBLIC_IP="$(public_ip || true)"
    host="${PUBLIC_IP:-127.0.0.1}"
    # No domain: sslip.io resolves <app>.<ip>.sslip.io to <ip>, and the node
    # takes the app's name from the first part of the address.
    if [[ -z "$APPS_URL" && -n "$PUBLIC_IP" ]]; then APPS_URL="http://{app}.$PUBLIC_IP.sslip.io:$NODE_PORT"; fi
  fi
  if [[ "$CADDY" == 1 ]]; then
    # Until a domain is set in the console: the console at the IP, and apps
    # at <app>.<ip>.sslip.io (which resolves to <ip>), all through Caddy.
    [[ -n "$PUBLIC_IP" ]] || PUBLIC_IP="$(public_ip || true)"
    [[ -n "$PUBLIC_IP" ]] || die "couldn't find this server's public IP: pass --public-ip"
    PUBLIC_URL="http://$PUBLIC_IP"
    APPS_URL="http://{app}.$PUBLIC_IP.sslip.io"
  fi
  PUBLIC_URL="${PUBLIC_URL:-http://$host:$API_PORT}"
  say "Writing $ETC/dod.env"
  {
    echo "# Dart on Demand settings, read by dod-api, dod-node and dod-server."
    echo "# Edit, then: systemctl restart dod-api dod-node"
    echo "# Every setting is in the README: https://github.com/ishafiul/dart_on_demand"
    echo
    if [[ -n "$BUCKET" ]]; then
      echo "# Where apps are stored: an S3 bucket every node reaches."
      echo "RUNTIME_BUCKET=$(quoted "$BUCKET")"
      echo "S3_ENDPOINT=$(quoted "$S3_ENDPOINT_OPT")"
      echo "AWS_REGION=$(quoted "$S3_REGION_OPT")"
      echo "AWS_ACCESS_KEY_ID=$(quoted "$S3_KEY_ID")"
      echo "AWS_SECRET_ACCESS_KEY=$(quoted "$S3_SECRET")"
    else
      echo "# Where apps are stored. A directory works for one machine; for more,"
      echo "# move them to an S3 bucket: sudo dod-server bucket move s3://<name>"
      echo "RUNTIME_BUCKET=$DATA/bucket"
    fi
    echo
    echo "# The deploy service and console."
    echo "API_ADDR=$LISTEN:$API_PORT"
    echo "API_PUBLIC_URL=$PUBLIC_URL"
    [[ -n "$APPS_URL" ]] && echo "API_APP_URL=$(quoted "$APPS_URL")"
    echo "API_CONSOLE_DIR=$PREFIX/current/console"
    echo "API_SECRET_KEY_FILE=$DATA/secret.key"
    echo "API_TMP=$DATA/tmp"
    echo "DATABASE_URL=sqlite://$DATA/api.db?mode=rwc"
    if [[ "$CADDY" == 1 ]]; then
      echo
      echo "# Caddy serves ports 80 and 443. Domains and HTTPS: in the console, under Domains."
      echo "API_CADDY_ADMIN=$CADDY_SOCKET"
      echo "API_PUBLIC_IP=$PUBLIC_IP"
      echo "API_NODE_ADDR=127.0.0.1:$NODE_PORT"
    fi
    echo
    echo "# The node that runs apps."
    if [[ "$LISTEN" == 127.0.0.1 ]]; then echo "RUNTIME_PORT=$NODE_PORT"; else echo "RUNTIME_LISTEN=$LISTEN:$NODE_PORT"; fi
    [[ -n "$APPS_URL" ]] && echo "RUNTIME_PUBLIC_URL=$(quoted "$APPS_URL")"
    echo "RUNTIME_API=http://127.0.0.1:$API_PORT"
    echo "RUNTIME_DATA=$DATA/node"
    echo "RUNTIME_CACHE=$DATA/cache"
    echo "RUNTIME_AOT_BIN=$PREFIX/current/dart-sdk/bin/dartaotruntime"
    echo "RUST_HTTP_LIB=$PREFIX/current/lib/librust_http.so"
    echo "DART_SDK=$PREFIX/current/dart-sdk"
    private_network
  } > "$ETC/dod.env"
  chown root:"$SERVICE_USER" "$ETC/dod.env"
  chmod 640 "$ETC/dod.env"
else
  say "Keeping your settings in $ETC/dod.env"
  [[ -z "$PUBLIC_URL$APPS_URL" ]] || warn "--public-url and --apps-url only apply to a first install; edit $ETC/dod.env to change them"
fi

if [[ -n "$JOIN" ]]; then
  umask 027
  echo "RUNTIME_NODE_TOKEN=$JOIN_TOKEN" > "$ETC/node.env"
  umask 022
  chown root:"$SERVICE_USER" "$ETC/node.env"
  chmod 640 "$ETC/node.env"
fi

# Settings added by later versions of this script: written once, then yours.
env_default() { # NAME VALUE COMMENT
  grep -q "^$1=" "$ETC/dod.env" || printf '\n# %s\n%s=%s\n' "$3" "$1" "$2" >> "$ETC/dod.env"
}
env_default RUNTIME_PG_LISTEN "127.0.0.1:$PG_PORT" "The node's Postgres pool, for clients that can't use its Unix socket."
env_default RUNTIME_APPS_FIREWALL /run/dod-node/firewall \
  "Apps start only once the firewall blocks this machine's own services and cloud metadata for them ($FIREWALL)."

env_default RUNTIME_X_APP off \
  "Requests choose their app by address only, not with an x-app header, and error pages don't list the apps."
env_default RUNTIME_UPDATE_FILE "$DATA/node/update-request" \
  "The console's Fleet page updates this machine: the node writes the release here, and dod-update.path installs it."

# Caddy added to a server installed without it (--caddy).
if [[ "$CADDY" == 1 ]]; then
  [[ -n "$PUBLIC_IP" ]] || PUBLIC_IP="$(public_ip || true)"
  env_default API_CADDY_ADMIN "$CADDY_SOCKET" "Caddy serves ports 80 and 443. Domains and HTTPS: in the console, under Domains."
  [[ -z "$PUBLIC_IP" ]] || env_default API_PUBLIC_IP "$PUBLIC_IP" "This server's public IP, shown for DNS records."
  env_default API_NODE_ADDR "127.0.0.1:$NODE_PORT" "This machine's node, where Caddy sends apps' requests."
fi

# A node that joined another machine's deploy service runs no deploy service.
NODE_ONLY=0
grep -q '^API_ADDR=' "$ETC/dod.env" || NODE_ONLY=1

# How the other machines reach this one. The deploy service knows a joined
# machine's address from its reports, and its own from API_PUBLIC_IP.
if [[ -n "$PEER_ADDRESS" ]]; then
  sed -i "s|^RUNTIME_PEER_ADDRESS=.*|RUNTIME_PEER_ADDRESS=$PEER_ADDRESS|" "$ETC/dod.env"
elif [[ "$NODE_ONLY" == 0 ]] && ! grep -q '^API_PUBLIC_IP=' "$ETC/dod.env"; then
  [[ -n "$PUBLIC_IP" ]] || PUBLIC_IP="$(public_ip || true)"
  PEER_ADDRESS="$PUBLIC_IP"
fi
[[ -z "$PEER_ADDRESS" ]] || env_default RUNTIME_PEER_ADDRESS "$PEER_ADDRESS" \
  "How this server's other machines reach this one's node (on port 8091, unless it says another)."

# --- commands ---------------------------------------------------------------

if [[ "$NODE_ONLY" == 0 ]]; then
cat > /usr/local/bin/dod-server <<EOF
#!/usr/bin/env bash
# The deploy service's server commands, with the installed settings, as the
# $SERVICE_USER user:
#   dod-server bucket move s3://<bucket>   move the apps to an S3 bucket (RustFS, R2, S3)
#   dod-server bucket keys                 use new S3 keys for the bucket
#   dod-server node add <name>             a node token (the console's Fleet page does it too)
#   dod-server user recover <email>        for an admin locked out: a password link, two-step sign-in off
#   dod-server backup [--to <file>]        back up accounts, settings and the secrets key now
#   dod-server backup key                  the key that opens backups: keep it off this server
#   dod-server restore latest              put a backup back (or its name, or a file)
#   dod-server take-over                   use the bucket again after another server replaced this one
#   dod-server --help
set -euo pipefail
ETC=$ETC DATA=$DATA PREFIX=$PREFIX SERVICE_USER=$SERVICE_USER
EOF
cat >> /usr/local/bin/dod-server <<'EOF'
[[ "$(id -u)" == 0 ]] || exec sudo "$0" "$@"
set -a; . "$ETC/dod.env"; set +a
cd "$DATA"

# Sets NAME='value' in dod.env, replacing its line.
set_setting() {
  local tmp
  tmp="$(mktemp "$ETC/.dod.env.XXXXXX")"
  grep -v "^$1=" "$ETC/dod.env" > "$tmp" || true
  printf "%s='%s'\n" "$1" "$2" >> "$tmp"
  chown "root:$SERVICE_USER" "$tmp"
  chmod 640 "$tmp"
  mv "$tmp" "$ETC/dod.env"
}

# Asks for a value on the terminal unless the variable is set already.
ask() { # VAR PROMPT DEFAULT [secret]
  local v="${!1:-}"
  if [[ -z "$v" ]]; then
    if [[ -n "${4:-}" ]]; then read -rsp "$2: " v </dev/tty; echo >/dev/tty
    else read -rp "$2${3:+ [$3]}: " v </dev/tty; fi
    v="${v:-$3}"
  fi
  [[ -n "$v" ]] || { echo "$2: required" >&2; exit 2; }
  [[ "$v" != *"'"* ]] || { echo "$2 can't contain a single quote" >&2; exit 2; }
  printf -v "$1" '%s' "$v"
  export "${1?}"
}

if [[ "${1:-}" == bucket && "${2:-}" == move ]]; then
  to="${3:-}"
  [[ "$to" == s3://?* ]] || { echo "usage: dod-server bucket move s3://<bucket>  (the S3 settings are asked for, or set TO_S3_ENDPOINT, TO_AWS_REGION, TO_AWS_ACCESS_KEY_ID, TO_AWS_SECRET_ACCESS_KEY)" >&2; exit 2; }
  ask TO_S3_ENDPOINT "S3 endpoint (RustFS: http://<host>:9000, R2: https://<account>.r2.cloudflarestorage.com)" ""
  ask TO_AWS_REGION "Region (R2: auto)" "us-east-1"
  ask TO_AWS_ACCESS_KEY_ID "Access key ID" ""
  ask TO_AWS_SECRET_ACCESS_KEY "Secret access key" "" secret
  old="$RUNTIME_BUCKET"
  echo "Stopping dod-api and dod-node while the apps are copied; they start again after."
  systemctl stop dod-node dod-api
  trap 'systemctl start dod-api dod-node' EXIT
  runuser -p -u "$SERVICE_USER" -- "$PREFIX/current/bin/api" bucket copy "$to"
  set_setting RUNTIME_BUCKET "$to"
  set_setting S3_ENDPOINT "$TO_S3_ENDPOINT"
  set_setting AWS_REGION "$TO_AWS_REGION"
  set_setting AWS_ACCESS_KEY_ID "$TO_AWS_ACCESS_KEY_ID"
  set_setting AWS_SECRET_ACCESS_KEY "$TO_AWS_SECRET_ACCESS_KEY"
  echo "Apps are now in $to (settings: $ETC/dod.env). Other machines can join from the console's Fleet page."
  peer_port="${RUNTIME_PEER_PORT:-8091}"
  if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q '^Status: active'; then
    ufw allow "$peer_port/tcp" >/dev/null && echo "Opened port $peer_port in ufw, for those machines."
  fi
  if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
    firewall-cmd -q --permanent --add-port="$peer_port/tcp" && firewall-cmd -q --reload && echo "Opened port $peer_port in firewalld, for those machines."
  fi
  echo "If your cloud provider has a firewall, allow TCP port $peer_port there before one joins."
  echo "The old copy stays in $old: delete it once everything works."
  exit 0
fi
if [[ "${1:-}" == bucket && "${2:-}" == keys ]]; then
  [[ "$RUNTIME_BUCKET" == s3://* ]] || { echo "the apps are in $RUNTIME_BUCKET, a folder: it has no keys" >&2; exit 2; }
  ask TO_AWS_ACCESS_KEY_ID "New access key ID for $RUNTIME_BUCKET" ""
  ask TO_AWS_SECRET_ACCESS_KEY "New secret access key" "" secret
  # Checked before anything changes; exported, so they never show in the process list.
  ( export AWS_ACCESS_KEY_ID="$TO_AWS_ACCESS_KEY_ID" AWS_SECRET_ACCESS_KEY="$TO_AWS_SECRET_ACCESS_KEY"
    runuser -p -u "$SERVICE_USER" -- "$PREFIX/current/bin/api" bucket check "$RUNTIME_BUCKET" ) ||
    { echo "these keys don't work for $RUNTIME_BUCKET: nothing was changed" >&2; exit 1; }
  set_setting AWS_ACCESS_KEY_ID "$TO_AWS_ACCESS_KEY_ID"
  set_setting AWS_SECRET_ACCESS_KEY "$TO_AWS_SECRET_ACCESS_KEY"
  systemctl restart dod-api dod-node
  echo "This server uses the new keys. On each machine that joined, as root:"
  echo "  curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash -s -- --join <this server's https:// address>"
  echo "Then delete the old keys at your storage provider: until you do, they still work."
  exit 0
fi
# Files are opened here: the service's user can't reach every folder.
here() { if [[ "$1" == /* ]]; then echo "$1"; else echo "$OLDPWD/$1"; fi; }
if [[ "${1:-}" == backup && "${2:-}" == --to && "${3:--}" != - ]]; then
  file="$(here "$3")"
  [[ ! -e "$file" ]] || { echo "$file exists already" >&2; exit 1; }
  umask 077
  runuser -u "$SERVICE_USER" -- "$PREFIX/current/bin/api" backup --to - > "$file" || { rm -f "$file"; exit 1; }
  echo "$file"
  exit 0
fi
if [[ "${1:-}" == restore && "${2:-}" != "" && "$*" != *--help* ]]; then
  if [[ -z "${API_BACKUP_KEY:-}" ]]; then
    read -rsp "Recovery key (Enter: the one of this server): " API_BACKUP_KEY </dev/tty; echo >/dev/tty
  fi
  export API_BACKUP_KEY
  # The backup's main node becomes this machine.
  if [[ -f "$ETC/node.env" ]]; then set -a; . "$ETC/node.env"; set +a; fi
  args=() file=""
  for a in "${@:2}"; do
    if [[ "$a" == */* ]]; then file="$(here "$a")"; args+=(-); else args+=("$a"); fi
  done
  [[ -z "$file" || -r "$file" ]] || { echo "$file: can't read it" >&2; exit 1; }
  echo "Stopping dod-api and dod-node; they start again after."
  systemctl stop dod-node dod-api
  trap 'systemctl start dod-api dod-node' EXIT
  if [[ -n "$file" ]]; then exec 0<"$file"; fi
  runuser -p -u "$SERVICE_USER" -- "$PREFIX/current/bin/api" restore "${args[@]}"
  exit 0
fi
exec runuser -u "$SERVICE_USER" -- "$PREFIX/current/bin/api" "$@"
EOF
chmod 755 /usr/local/bin/dod-server
fi
ln -sfn "$PREFIX/current/bin/dod" /usr/local/bin/dod

# --- sandbox: apps run under bubblewrap, which needs user namespaces --------

bwrap_works() { runuser -u "$SERVICE_USER" -- "$@" bwrap --ro-bind / / --unshare-user --unshare-pid --proc /proc true >/dev/null 2>&1; }
if ! bwrap_works && [[ "$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2>/dev/null)" == 1 ]] && command -v apparmor_parser >/dev/null; then
  # Ubuntu 24.04+ only lets programs with an AppArmor profile make user namespaces.
  say "Allowing bubblewrap to sandbox apps (AppArmor)"
  cat > /etc/apparmor.d/dod-bwrap <<EOF
abi <abi/4.0>,
include <tunables/global>

profile dod-bwrap $(command -v bwrap) flags=(unconfined) {
  userns,
}
EOF
  apparmor_parser -r /etc/apparmor.d/dod-bwrap || true
fi
set_env() { # NAME VALUE: replaces the line, or adds it
  if grep -q "^$1=" "$ETC/dod.env"; then sed -i "s|^$1=.*|$1=$2|" "$ETC/dod.env"; else printf '\n%s=%s\n' "$1" "$2" >> "$ETC/dod.env"; fi
}
if bwrap_works; then
  # The node refuses to start rather than run apps without their sandbox.
  set_env RUNTIME_SANDBOX required
elif [[ "$NO_SANDBOX" == 1 ]]; then
  warn "bubblewrap can't create a sandbox here, and --no-sandbox was given: apps run WITHOUT one (RUNTIME_SANDBOX=none)."
  warn "Any app can then read the others' secrets and files and reach their data. Only run apps you trust."
  set_env RUNTIME_SANDBOX none
else
  die "bubblewrap can't create a sandbox on this machine, so apps wouldn't be kept apart: one could read another's secrets.
  Enable unprivileged user namespaces (sysctl kernel.unprivileged_userns_clone=1, or user.max_user_namespaces > 0) and run this again,
  or run it with --no-sandbox if you'll only run apps you trust."
fi

# --- apps firewall: what apps with network access may not reach -------------

mkdir -p "$(dirname "$FIREWALL")"
cat > "$FIREWALL" <<'SCRIPT'
#!/usr/bin/env bash
# Run as root by systemd each time dod-node starts (ExecStartPost=+...).
# Apps may not reach this machine's own addresses (the deploy service, other
# apps' ports, databases on this machine), except DNS, the node's Postgres pool
# (RUNTIME_PG_LISTEN) and RUNTIME_APPS_LOCAL_PORTS; nor link-local and cloud
# metadata addresses (169.254.169.254: the server's cloud credentials). With
# RUNTIME_APPS_PRIVATE_NETWORK=off, nor other machines on private networks,
# except this machine's DNS servers and RUNTIME_APPS_PRIVATE_ALLOW:
# "10.0.0.5,10.1.0.0/16,shop-k3f9x2=10.0.0.6:5432" (the last for one app only).
# The rule names the apps' cgroup, which is new each start, so it's reloaded
# then, and the node waits for this script's word (RUNTIME_APPS_FIREWALL)
# before it starts any app.
set -euo pipefail
pid="${1:?usage: apps-firewall <node pid>}"
unit="$(systemctl show -p ControlGroup --value dod-node.service)"
apps="${unit#/}/apps"
for _ in $(seq 100); do [[ -d "/sys/fs/cgroup/$apps" ]] && break; sleep 0.1; done
[[ -d "/sys/fs/cgroup/$apps" ]] || { echo "apps-firewall: no /sys/fs/cgroup/$apps: the node has no cgroups for apps" >&2; exit 1; }
level=$(( $(tr -cd / <<<"$apps" | wc -c) + 1 ))
allow=""
# Either may be unset (set -u): no extra local ports is the usual case.
pg="${RUNTIME_PG_LISTEN:-}"
local_ports="${RUNTIME_APPS_LOCAL_PORTS:-}"
for p in ${pg##*:} ${local_ports//,/ }; do
  [[ "$p" =~ ^[0-9]+$ && "$p" != 0 ]] && allow+="${allow:+, }$p"
done
# Built here: a `}` inside ${allow:+...} would end the expansion early.
allow_rule=""
[[ -z "$allow" ]] || allow_rule="fib daddr type local tcp dport { $allow } accept"

fail() { echo "apps-firewall: $*" >&2; exit 1; }
# `10.0.0.5`, `10.1.0.0/16`, `10.0.0.5:5432`, `fd00::5`, `[fd00::5]:5432`,
# as an nftables match.
match() {
  local v4='^([0-9]{1,3}(\.[0-9]{1,3}){3}(/[0-9]{1,2})?)(:([0-9]{1,5}))?$'
  local v6='^([0-9a-fA-F:]*:[0-9a-fA-F:]*(/[0-9]{1,3})?)$' v6port='^\[([0-9a-fA-F:]+)\]:([0-9]{1,5})$'
  local family to port=""
  if [[ "$1" =~ $v4 ]]; then family=ip to="${BASH_REMATCH[1]}" port="${BASH_REMATCH[5]}"
  elif [[ "$1" =~ $v6port ]]; then family=ip6 to="${BASH_REMATCH[1]}" port="${BASH_REMATCH[2]}"
  elif [[ "$1" =~ $v6 ]]; then family=ip6 to="$1"
  else fail "RUNTIME_APPS_PRIVATE_ALLOW: '$1' isn't an address, a network or address:port"; fi
  [[ -z "$port" ]] || port=" meta l4proto { tcp, udp } th dport $port"
  echo "$family daddr $to$port"
}
private_rules=""
rule() { private_rules+="    $1"$'\n'; }
case "${RUNTIME_APPS_PRIVATE_NETWORK:-on}" in
  on) ;;
  off)
    IFS=', ' read -ra entries <<<"${RUNTIME_APPS_PRIVATE_ALLOW:-}"
    for e in "${entries[@]}"; do
      [[ -n "$e" ]] || continue
      if [[ "$e" == *=* ]]; then
        app="${e%%=*}"
        [[ "$app" =~ ^[A-Za-z0-9_-]+$ ]] || fail "RUNTIME_APPS_PRIVATE_ALLOW: '$app' isn't an app's id"
        # The node starts apps with a list of their own in a cgroup of theirs.
        group="$apps/net-$app"
        for _ in $(seq 100); do [[ -d "/sys/fs/cgroup/$group" ]] && break; sleep 0.1; done
        [[ -d "/sys/fs/cgroup/$group" ]] || fail "no /sys/fs/cgroup/$group: this node is too old for lists per app"
        m="$(match "${e#*=}")"
        rule "socket cgroupv2 level $((level + 1)) \"$group\" $m accept"
      else
        m="$(match "$e")"
        rule "$m accept"
      fi
    done
    # Names must still resolve when the DNS server is on the private network.
    while read -r key ns _; do
      [[ "$key" == nameserver ]] || continue
      if [[ "$ns" =~ ^[0-9.]+$ ]]; then rule "ip daddr $ns meta l4proto { tcp, udp } th dport 53 accept"
      elif [[ "$ns" =~ ^[0-9a-fA-F:]+$ ]]; then rule "ip6 daddr $ns meta l4proto { tcp, udp } th dport 53 accept"; fi
    done < /etc/resolv.conf
    rule "ip daddr { 10.0.0.0/8, 100.64.0.0/10, 172.16.0.0/12, 192.168.0.0/16, 198.18.0.0/15 } counter reject"
    rule "ip6 daddr { fc00::/7, fec0::/10 } counter reject"
    ;;
  *) fail "RUNTIME_APPS_PRIVATE_NETWORK is on or off, not '$RUNTIME_APPS_PRIVATE_NETWORK'" ;;
esac
nft -f - <<EOF
table inet dod_apps
delete table inet dod_apps
table inet dod_apps {
  chain output {
    type filter hook output priority filter; policy accept;
    socket cgroupv2 level $level "$apps" jump apps
  }
  chain apps {
    # Answers on connections the app didn't open: the node reaching an app
    # that serves a TCP port (listen = "port"). The app's own connections
    # still go through the rules below.
    ct direction reply accept
    ip daddr { 169.254.0.0/16, 100.100.100.200 } counter reject
    ip6 daddr { fe80::/10, fd00:ec2::254 } counter reject
    fib daddr type local meta l4proto { tcp, udp } th dport 53 accept
    $allow_rule
    fib daddr type local counter reject
$private_rules
  }
}
EOF
dir="$(dirname "${RUNTIME_APPS_FIREWALL:-/run/dod-node/firewall}")"
echo "$pid" > "$dir/.firewall.tmp" && mv "$dir/.firewall.tmp" "${RUNTIME_APPS_FIREWALL:-/run/dod-node/firewall}"
SCRIPT
chmod 755 "$FIREWALL"

# --- updates from the console -----------------------------------------------

# Where this script and its releases come from, baked into the updater.
repo_slug="${REPO#https://github.com/}"
repo_slug="${repo_slug%.git}"
[[ "$REPO" == https://github.com/* ]] || repo_slug=""
mkdir -p "$(dirname "$UPDATER")"
updater_tmp="$(mktemp "$(dirname "$UPDATER")/.update.XXXXXX")"
cat > "$updater_tmp" <<EOF
#!/usr/bin/env bash
# Updates Dart on Demand to the release asked for on the console's Fleet
# page. Run as root by dod-update.service when the node writes the request
# file. It installs only an official release newer than this machine's,
# with that release's own installer, so the request (which the dod user
# writes) can't make it run anything else.
set -uo pipefail
REQUEST=$DATA/node/update-request
STATUS_DIR=$DATA/node
REPO_SLUG=$repo_slug
RELEASES=$RELEASES
PREFIX=$PREFIX
EOF
cat >> "$updater_tmp" <<'EOF'
# What the node reports to the console. Written through a new file: the
# folder belongs to the dod user, who could leave a link at a fixed name.
status() {
  local t
  t="$(mktemp "$STATUS_DIR/.update-status.XXXXXX")" || return
  printf '%s
' "$1" > "$t" && chmod 644 "$t" && mv -f "$t" "$STATUS_DIR/update-status"
}
[[ -f "$REQUEST" && ! -L "$REQUEST" ]] || exit 0
read -r tag _ < "$REQUEST" || exit 0
[[ "$tag" =~ ^v([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || { status "failed: $tag isn't a release"; exit 1; }
want=("${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}")
have="$("$PREFIX/current/bin/runtime" --version 2>/dev/null | grep -oE 'v[0-9]+\.[0-9]+\.[0-9]+' | head -1)"
if [[ "$have" =~ ^v([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
  newer=0
  for i in 0 1 2; do
    a="${want[$i]}"; b="${BASH_REMATCH[$((i + 1))]}"
    if (( a > b )); then newer=1; break; elif (( a < b )); then break; fi
  done
  [[ "$newer" == 1 ]] || { status "updated $have"; exit 0; }
fi
[[ -n "$REPO_SLUG" ]] || { status "failed $tag: installed from a repository that isn't on GitHub; update with the installer"; exit 1; }
status "updating $tag"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
if ! curl -fsSL --retry 3 -o "$tmp/install.sh" "https://raw.githubusercontent.com/$REPO_SLUG/$tag/install.sh"; then
  status "failed $tag: can't download its installer"
  exit 1
fi
if DOD_RELEASES="$RELEASES" bash "$tmp/install.sh" --version "$tag" > "$tmp/log" 2>&1; then
  cat "$tmp/log"
  status "updated $tag"
else
  cat "$tmp/log"
  why="$(sed 's/\x1b\[[0-9;]*m//g' "$tmp/log" | grep -m1 '^error:' || tail -n 1 "$tmp/log")"
  status "failed $tag: ${why#error: }"
  exit 1
fi
EOF
chmod 755 "$updater_tmp"
# A new file, not a rewrite: this may run inside the updater it replaces.
mv -f "$updater_tmp" "$UPDATER"
cat > /etc/systemd/system/dod-update.service <<EOF
[Unit]
Description=Updates Dart on Demand to the release asked for in the console

[Service]
Type=oneshot
ExecStart=$UPDATER
TimeoutStartSec=30min
EOF
cat > /etc/systemd/system/dod-update.path <<EOF
[Unit]
Description=Watches for updates asked for on the Dart on Demand console's Fleet page

[Path]
PathChanged=$DATA/node/update-request
Unit=dod-update.service

[Install]
WantedBy=multi-user.target
EOF

# --- this node's token ------------------------------------------------------

if [[ ! -f "$ETC/node.env" && "$NODE_ONLY" == 0 ]]; then
  say "Registering this machine as a node"
  name="$(hostname -s 2>/dev/null || echo node)"
  out="$(dod-server node add "$name" 2>&1)" || out="$(dod-server node add "$name-$(date +%s)" 2>&1)" || die "couldn't add the node: $out"
  token="$(sed -n 's/^token: //p' <<<"$out")"
  [[ -n "$token" ]] || die "no token in: $out"
  umask 027
  echo "RUNTIME_NODE_TOKEN=$token" > "$ETC/node.env"
  umask 022
  chown root:"$SERVICE_USER" "$ETC/node.env"
  chmod 640 "$ETC/node.env"
fi

# --- services ---------------------------------------------------------------

say "Starting the services"
if [[ "$CADDY" == 1 ]]; then
install -d -m 750 -o "$SERVICE_USER" -g "$SERVICE_USER" "$DATA/caddy"
# Its first configuration; the deploy service gives it the real one (and the
# domains set in the console) when it starts, and Caddy keeps that one.
if [[ ! -f "$ETC/Caddyfile" ]]; then
cat > "$ETC/Caddyfile" <<EOF
# Caddy's first configuration: the console at this server's IP. The deploy
# service replaces it when it starts; set domains in the console instead.
{
	admin unix/$CADDY_SOCKET
}
:80 {
	reverse_proxy 127.0.0.1:$API_PORT
}
EOF
chmod 644 "$ETC/Caddyfile"
fi
cat > "$TMP/dod-caddy.service" <<EOF
[Unit]
Description=Caddy for Dart on Demand (ports 80 and 443, certificates)
After=network-online.target
Wants=network-online.target

[Service]
User=$SERVICE_USER
Group=$SERVICE_USER
# Certificates, and the configuration the deploy service gave it last.
Environment=XDG_DATA_HOME=$DATA/caddy XDG_CONFIG_HOME=$DATA/caddy
ExecStart=$CADDY_BIN run --resume --config $ETC/Caddyfile --adapter caddyfile
Restart=on-failure
RestartSec=2
# Its admin socket, for the deploy service (same user) only.
RuntimeDirectory=dod-caddy
RuntimeDirectoryMode=0700
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=yes
ProtectSystem=full
ProtectHome=yes
PrivateTmp=yes
LimitNOFILE=1048576
TimeoutStopSec=10

[Install]
WantedBy=multi-user.target
EOF
# Restarted only when it changed: a restart drops open connections.
caddy_changed=0
cmp -s "$TMP/dod-caddy.service" /etc/systemd/system/dod-caddy.service || caddy_changed=1
install -m 644 "$TMP/dod-caddy.service" /etc/systemd/system/dod-caddy.service
systemctl daemon-reload
systemctl enable -q dod-caddy.service
if [[ "$caddy_changed" == 1 ]] || ! systemctl is-active -q dod-caddy.service; then systemctl restart dod-caddy.service; fi
sleep 1
systemctl is-active -q dod-caddy.service || die "dod-caddy didn't start: journalctl -u dod-caddy -n 50"
# A firewall on this machine: let the web in.
if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q '^Status: active'; then
  ufw allow 80/tcp >/dev/null && ufw allow 443/tcp >/dev/null && echo "  opened ports 80 and 443 in ufw"
fi
if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
  firewall-cmd -q --permanent --add-service=http --add-service=https && firewall-cmd -q --reload && echo "  opened ports 80 and 443 in firewalld"
fi
fi
# And the other machines, when there can be any. The node listens only while
# there are, and only lets in those on the Fleet page.
setting() { sed -n "s/^$1=//p" "$ETC/dod.env" | tr -d "'\"" | tail -1; }
PEER_PORT="$(setting RUNTIME_PEER_PORT)"
PEER_PORT="${PEER_PORT:-8091}"
if [[ "$(setting RUNTIME_BUCKET)" == s3://* && -z "$(setting RUNTIME_PEER_LISTEN)" ]]; then
  if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q '^Status: active'; then
    ufw allow "$PEER_PORT/tcp" >/dev/null && echo "  opened port $PEER_PORT in ufw, for your other machines"
  fi
  if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
    firewall-cmd -q --permanent --add-port="$PEER_PORT/tcp" && firewall-cmd -q --reload && echo "  opened port $PEER_PORT in firewalld, for your other machines"
  fi
fi
if [[ "$NODE_ONLY" == 0 ]]; then
cat > /etc/systemd/system/dod-api.service <<EOF
[Unit]
Description=Dart on Demand deploy service (API and console)
After=network-online.target
Wants=network-online.target

[Service]
User=$SERVICE_USER
Group=$SERVICE_USER
EnvironmentFile=$ETC/dod.env
WorkingDirectory=$DATA
ExecStart=$PREFIX/current/bin/api serve
Restart=on-failure
# Another server took over (docs/install.md): starting again changes nothing.
RestartPreventExitStatus=78
RestartSec=2
NoNewPrivileges=yes
ProtectSystem=full
ProtectHome=yes
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
EOF
fi

# A bubblewrap that is setuid root (some distributions) can't make sandboxes
# with it.
NODE_NO_NEW_PRIVS=yes
if bwrap_works && ! bwrap_works setpriv --no-new-privs; then NODE_NO_NEW_PRIVS=no; fi
cat > /etc/systemd/system/dod-node.service <<EOF
[Unit]
Description=Dart on Demand node (runs the apps)
After=network-online.target dod-api.service
Wants=network-online.target

[Service]
User=$SERVICE_USER
Group=$SERVICE_USER
EnvironmentFile=$ETC/dod.env
EnvironmentFile=-$ETC/node.env
WorkingDirectory=$DATA
ExecStart=$PREFIX/current/bin/runtime
# As root: blocks this machine's own services, cloud metadata and private networks for apps.
ExecStartPost=+$FIREWALL \$MAINPID
Restart=on-failure
RestartSec=2
# Private: the apps' sockets live in /run/dod-node (RUNTIME_DIRECTORY).
RuntimeDirectory=dod-node
RuntimeDirectoryMode=0700
PrivateTmp=yes
NoNewPrivileges=$NODE_NO_NEW_PRIVS
ProtectSystem=full
ProtectHome=yes
# No ProtectKernelTunables, ProtectKernelLogs, ProtectControlGroups or
# RestrictNamespaces: apps' sandboxes need namespaces, a whole /proc and cgroups.
# The node puts each app in its own cgroup, with its memory, CPU and process limits.
Delegate=yes
LimitNOFILE=1048576
# It finishes requests (up to 30 s), stops its apps itself, hands over its
# stores and sends its last report.
KillMode=mixed
TimeoutStopSec=60

[Install]
WantedBy=multi-user.target
EOF

systemctl daemon-reload
if [[ "$NODE_ONLY" == 0 ]]; then
  systemctl enable -q dod-api.service dod-node.service
  systemctl restart dod-api.service
  for _ in $(seq 60); do
    curl -fsS "http://127.0.0.1:$API_PORT/health" >/dev/null 2>&1 && break
    sleep 0.5
  done
  curl -fsS "http://127.0.0.1:$API_PORT/health" >/dev/null 2>&1 || die "dod-api didn't start: journalctl -u dod-api -n 50"
else
  systemctl enable -q dod-node.service
fi
systemctl restart dod-node.service
systemctl enable -q --now dod-update.path
sleep 1
systemctl is-active -q dod-node.service || die "dod-node didn't start: journalctl -u dod-node -n 50"

# This machine's node is the main one: the console can't pause or remove it.
# Also on updates, for servers installed before nodes had a main one.
if [[ "$NODE_ONLY" == 0 ]]; then
  ( set -a; . "$ETC/node.env"; set +a; dod-server node main >/dev/null ) ||
    warn "couldn't mark this machine's node as the main one: sudo bash -c 'set -a; . $ETC/node.env; dod-server node main'"
fi

# --- done -------------------------------------------------------------------

set -a; . "$ETC/dod.env"; set +a
apps_at="${RUNTIME_PUBLIC_URL:-}"
[[ -n "$apps_at" ]] || apps_at="http://{app}.localhost:$NODE_PORT"
if [[ "$NODE_ONLY" == 1 ]]; then
  echo
  say "This machine is a node of $RUNTIME_API (release $(basename "$RELEASE"))"
  echo "  apps        $apps_at (node on port $NODE_PORT)"
  echo "  bucket      $RUNTIME_BUCKET"
  echo "  settings    $ETC/dod.env"
  echo "  logs        journalctl -u dod-node -f"
  echo
  echo "  It shows up on the console's Fleet page within seconds. Send it traffic"
  echo "  from your load balancer (or DNS) along with the other nodes."
  echo "  The machines talk to each other on TCP port $PEER_PORT (encrypted). If your cloud"
  echo "  provider has a firewall, allow it there on every machine; the Fleet page"
  echo "  shows whether they reach each other."
  [[ "$LISTEN" != 127.0.0.1 ]] || echo "  It listens on 127.0.0.1 only: run the installer with --listen 0.0.0.0, or put a proxy in front."
  exit 0
fi
echo
say "Dart on Demand is running (release $(basename "$RELEASE"))"
echo "  console and API  $API_PUBLIC_URL"
echo "  apps             $apps_at (node on port $NODE_PORT)"
echo "  settings         $ETC/dod.env"
echo "  data             $DATA"
echo "  backups          daily, encrypted. Save the key that opens them: sudo dod-server backup key"
echo "  logs             journalctl -u dod-api -u dod-node -f"
echo
if [[ "$TAKE_OVER" == 1 ]]; then
  echo "  This is the main server now. Point the console's domain, and the apps' if they"
  echo "  led to the old one, at this machine. The old server stops its deploy service"
  echo "  by itself if it comes back."
  echo
fi
# The deploy service writes the setup code while it has no accounts.
if [[ -f "$DATA/setup-code" ]]; then
  printf '\033[1m  Create your admin account (this link works once):\033[0m\n'
  echo "    ${API_PUBLIC_URL%/}/welcome?code=$(cat "$DATA/setup-code")"
  echo
fi
echo "  Add people:   in the console, under Users"
if [[ "$CADDY" == 1 ]]; then
  echo "  Domains:      in the console, under Domains: HTTPS with certificates that renew on their own"
fi
echo "  Deploy:       dod login --api ${API_PUBLIC_URL%/}, then dod deploy"
echo "  AI assistant: claude mcp add --scope user dod -- dod mcp (others: docs/ai.md)"
echo "  Update:       run this installer again"
if [[ "$apps_at" == *.sslip.io:* ]]; then
  echo
  echo "  No domain yet, so apps use sslip.io, which turns <app>.<ip>.sslip.io into"
  echo "  this server's address with no DNS setup. It's plain HTTP, for trying it out:"
  echo "  open ports $API_PORT and $NODE_PORT in your firewall, and add a domain and HTTPS"
  echo "  before real use (docs/install.md)."
fi
if [[ "$CADDY" == 1 ]]; then
  echo
  echo "  Caddy serves ports 80 and 443. If your cloud provider has a firewall (a"
  echo "  security group), allow both there. Until you add a domain, it's plain HTTP."
elif [[ "$LISTEN" == 127.0.0.1 ]]; then
  echo
  echo "  Both services listen on 127.0.0.1 only. Put HTTPS in front (Caddy, nginx or"
  echo "  a Cloudflare Tunnel): your console address to 127.0.0.1:$API_PORT, and the"
  echo "  apps' addresses to 127.0.0.1:$NODE_PORT."
fi
