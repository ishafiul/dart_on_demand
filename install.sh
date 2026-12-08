#!/usr/bin/env bash
# Install Dart on Demand on a Linux server: the deploy service (API and
# console) and a node that runs the apps, both under systemd.
#
#   curl -fsSL https://raw.githubusercontent.com/ishafiul/dart_on_demand/main/install.sh | sudo bash
#
# With options (after `bash -s --`):
#
#   curl -fsSL .../install.sh | sudo bash -s -- \
#     --admin-email you@example.com \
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
# Options (or the environment variable in brackets):
#   --admin-email EMAIL   the first admin, on a first install [DOD_ADMIN_EMAIL]
#                         (asked for if there's a terminal; else add one later)
#   --public-url URL      where people reach the console and API [DOD_PUBLIC_URL]
#                         default: http://<listen address>:8100
#   --apps-url PATTERN    where apps are reached, with {app} [DOD_APPS_URL]
#                         e.g. https://{app}.example.com
#   --listen ADDR         the address both services listen on [DOD_LISTEN]
#                         default 127.0.0.1 (put a proxy or tunnel in front);
#                         0.0.0.0 serves on every interface, without HTTPS
#   --public-ip IP        this server's public IPv4 address [DOD_PUBLIC_IP]
#                         (found on its own; used with --listen 0.0.0.0)
#
# No domain yet? Install with --listen 0.0.0.0 and no URLs: the console is at
# http://<server ip>:8100 and apps at http://<app>.<server ip>.sslip.io:8080
# (sslip.io turns those names into your IP, no DNS setup). Plain HTTP, for
# trying it out; add a domain later in /etc/dod/dod.env.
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
#   dod-api, dod-node       the systemd services
#   dod-server              the deploy service's admin commands (user add, ...)
#   dod                     the CLI
set -euo pipefail

REPO="${DOD_REPO:-https://github.com/ishafiul/dart_on_demand.git}"
BRANCH="${DOD_BRANCH:-main}"
WANTED="${DOD_VERSION:-latest}"
FROM_SOURCE="${DOD_FROM_SOURCE:-0}"
# Where releases are downloaded from (another fork's, or a mirror).
RELEASES="${DOD_RELEASES:-https://github.com/ishafiul/dart_on_demand/releases}"
ADMIN_EMAIL="${DOD_ADMIN_EMAIL:-}"
PUBLIC_URL="${DOD_PUBLIC_URL:-}"
APPS_URL="${DOD_APPS_URL:-}"
LISTEN="${DOD_LISTEN:-127.0.0.1}"
PUBLIC_IP="${DOD_PUBLIC_IP:-}"
NO_SANDBOX="${DOD_NO_SANDBOX:-0}"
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

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[33mwarning:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

while [[ $# -gt 0 ]]; do
  case "$1" in
    --admin-email) ADMIN_EMAIL="${2:?}"; shift 2 ;;
    --public-url) PUBLIC_URL="${2:?}"; shift 2 ;;
    --apps-url) APPS_URL="${2:?}"; shift 2 ;;
    --listen) LISTEN="${2:?}"; shift 2 ;;
    --public-ip) PUBLIC_IP="${2:?}"; shift 2 ;;
    --version) WANTED="${2:?}"; shift 2 ;;
    --from-source) FROM_SOURCE=1; shift ;;
    --branch) BRANCH="${2:?}"; FROM_SOURCE=1; shift 2 ;;
    --repo) REPO="${2:?}"; shift 2 ;;
    --src) SRC_DIR="${2:?}"; FROM_SOURCE=1; shift 2 ;;
    --no-sandbox) NO_SANDBOX=1; shift ;;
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
[[ -z "$APPS_URL" || "$APPS_URL" == *"{app}"* ]] || die "--apps-url needs {app} in it, like https://{app}.example.com"
is_ipv4() { [[ "$1" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]]; }
[[ -z "$PUBLIC_IP" ]] || is_ipv4 "$PUBLIC_IP" || die "--public-ip wants an IPv4 address, like 203.0.113.5"

# --- uninstall --------------------------------------------------------------

if [[ "$UNINSTALL" == 1 ]]; then
  say "Removing Dart on Demand"
  systemctl disable --now dod-node.service dod-api.service 2>/dev/null || true
  rm -f /etc/systemd/system/dod-api.service /etc/systemd/system/dod-node.service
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

# --- user, directories, settings --------------------------------------------

id "$SERVICE_USER" >/dev/null 2>&1 || useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin "$SERVICE_USER"
install -d -m 750 -o "$SERVICE_USER" -g "$SERVICE_USER" "$DATA" "$DATA/bucket" "$DATA/node" "$DATA/cache" "$DATA/tmp"
install -d -m 750 -o root -g "$SERVICE_USER" "$ETC"

FIRST_INSTALL=0
[[ -f "$DATA/api.db" ]] || FIRST_INSTALL=1

# This server's public IPv4 address. On a cloud server the machine's own
# address is usually a private one (10.x), so ask Cloudflare's trace page
# what address our requests come from, and fall back to the local one.
public_ip() {
  local ip
  ip="$(curl -4 -fsS --max-time 5 https://1.1.1.1/cdn-cgi/trace 2>/dev/null | sed -n 's/^ip=//p')"
  is_ipv4 "$ip" || ip="$(hostname -I 2>/dev/null | tr ' ' '\n' | grep -E '^([0-9]{1,3}\.){3}[0-9]{1,3}$' | head -1)"
  is_ipv4 "$ip" && echo "$ip"
}

if [[ ! -f "$ETC/dod.env" ]]; then
  host="$LISTEN"
  if [[ "$LISTEN" == 0.0.0.0 ]]; then
    [[ -n "$PUBLIC_IP" ]] || PUBLIC_IP="$(public_ip || true)"
    host="${PUBLIC_IP:-127.0.0.1}"
    # No domain: sslip.io resolves <app>.<ip>.sslip.io to <ip>, and the node
    # takes the app's name from the first part of the address.
    if [[ -z "$APPS_URL" && -n "$PUBLIC_IP" ]]; then APPS_URL="http://{app}.$PUBLIC_IP.sslip.io:$NODE_PORT"; fi
  fi
  PUBLIC_URL="${PUBLIC_URL:-http://$host:$API_PORT}"
  say "Writing $ETC/dod.env"
  {
    echo "# Dart on Demand settings, read by dod-api, dod-node and dod-server."
    echo "# Edit, then: systemctl restart dod-api dod-node"
    echo "# Every setting is in the README: https://github.com/ishafiul/dart_on_demand"
    echo
    echo "# Where apps are stored. A directory works for one machine; for more"
    echo "# nodes use an S3 bucket (s3://name with S3_ENDPOINT, AWS_REGION,"
    echo "# AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY)."
    echo "RUNTIME_BUCKET=$DATA/bucket"
    echo
    echo "# The deploy service and console."
    echo "API_ADDR=$LISTEN:$API_PORT"
    echo "API_PUBLIC_URL=$PUBLIC_URL"
    [[ -n "$APPS_URL" ]] && echo "API_APP_URL=$APPS_URL"
    echo "API_CONSOLE_DIR=$PREFIX/current/console"
    echo "API_SECRET_KEY_FILE=$DATA/secret.key"
    echo "API_TMP=$DATA/tmp"
    echo "DATABASE_URL=sqlite://$DATA/api.db?mode=rwc"
    echo
    echo "# The node that runs apps."
    if [[ "$LISTEN" == 127.0.0.1 ]]; then echo "RUNTIME_PORT=$NODE_PORT"; else echo "RUNTIME_LISTEN=$LISTEN:$NODE_PORT"; fi
    [[ -n "$APPS_URL" ]] && echo "RUNTIME_PUBLIC_URL=$APPS_URL"
    echo "RUNTIME_API=http://127.0.0.1:$API_PORT"
    echo "RUNTIME_DATA=$DATA/node"
    echo "RUNTIME_CACHE=$DATA/cache"
    echo "RUNTIME_AOT_BIN=$PREFIX/current/dart-sdk/bin/dartaotruntime"
    echo "RUST_HTTP_LIB=$PREFIX/current/lib/librust_http.so"
    echo "DART_SDK=$PREFIX/current/dart-sdk"
  } > "$ETC/dod.env"
  chown root:"$SERVICE_USER" "$ETC/dod.env"
  chmod 640 "$ETC/dod.env"
else
  say "Keeping your settings in $ETC/dod.env"
  [[ -z "$PUBLIC_URL$APPS_URL" ]] || warn "--public-url and --apps-url only apply to a first install; edit $ETC/dod.env to change them"
fi

# Settings added by later versions of this script: written once, then yours.
env_default() { # NAME VALUE COMMENT
  grep -q "^$1=" "$ETC/dod.env" || printf '\n# %s\n%s=%s\n' "$3" "$1" "$2" >> "$ETC/dod.env"
}
env_default RUNTIME_PG_LISTEN "127.0.0.1:$PG_PORT" "The node's Postgres pool, for clients that can't use its Unix socket."
env_default RUNTIME_APPS_FIREWALL /run/dod-node/firewall \
  "Apps start only once the firewall blocks this machine's own services and cloud metadata for them ($FIREWALL)."

# --- commands ---------------------------------------------------------------

cat > /usr/local/bin/dod-server <<EOF
#!/usr/bin/env bash
# The deploy service's admin commands, with the installed settings, as the
# $SERVICE_USER user: dod-server user add you@example.com --admin, dod-server --help.
set -euo pipefail
[[ "\$(id -u)" == 0 ]] || exec sudo "\$0" "\$@"
set -a; . $ETC/dod.env; set +a
cd $DATA
exec runuser -u $SERVICE_USER -- $PREFIX/current/bin/api "\$@"
EOF
chmod 755 /usr/local/bin/dod-server
ln -sfn "$PREFIX/current/bin/dod" /usr/local/bin/dod

# --- sandbox: apps run under bubblewrap, which needs user namespaces --------

bwrap_works() { runuser -u "$SERVICE_USER" -- bwrap --ro-bind / / --unshare-user --unshare-pid --proc /proc true >/dev/null 2>&1; }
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
# metadata addresses (169.254.169.254: the server's cloud credentials).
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
  }
}
EOF
dir="$(dirname "${RUNTIME_APPS_FIREWALL:-/run/dod-node/firewall}")"
echo "$pid" > "$dir/.firewall.tmp" && mv "$dir/.firewall.tmp" "${RUNTIME_APPS_FIREWALL:-/run/dod-node/firewall}"
SCRIPT
chmod 755 "$FIREWALL"

# --- this node's token ------------------------------------------------------

if [[ ! -f "$ETC/node.env" ]]; then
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
RestartSec=2
NoNewPrivileges=yes
ProtectSystem=full
ProtectHome=yes
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
EOF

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
# As root: blocks this machine's own services and cloud metadata for apps.
ExecStartPost=+$FIREWALL \$MAINPID
Restart=on-failure
RestartSec=2
# Private: the apps' sockets live in /run/dod-node (RUNTIME_DIRECTORY).
RuntimeDirectory=dod-node
RuntimeDirectoryMode=0700
PrivateTmp=yes
# The node puts each app in its own cgroup, with its memory, CPU and process limits.
Delegate=yes
LimitNOFILE=1048576
TimeoutStopSec=30

[Install]
WantedBy=multi-user.target
EOF

systemctl daemon-reload
systemctl enable -q dod-api.service dod-node.service
systemctl restart dod-api.service
for _ in $(seq 60); do
  curl -fsS "http://127.0.0.1:$API_PORT/health" >/dev/null 2>&1 && break
  sleep 0.5
done
curl -fsS "http://127.0.0.1:$API_PORT/health" >/dev/null 2>&1 || die "dod-api didn't start: journalctl -u dod-api -n 50"
systemctl restart dod-node.service
sleep 1
systemctl is-active -q dod-node.service || die "dod-node didn't start: journalctl -u dod-node -n 50"

# --- first admin ------------------------------------------------------------

ADMIN_OUT=""
if [[ "$FIRST_INSTALL" == 1 ]]; then
  # Piped from curl, stdin is this script: ask on the terminal, if there is one.
  if [[ -z "$ADMIN_EMAIL" ]] && (: </dev/tty) 2>/dev/null; then
    printf 'Email for the first admin account (empty to skip): ' > /dev/tty
    read -r ADMIN_EMAIL </dev/tty || true
  fi
  if [[ -n "$ADMIN_EMAIL" ]]; then
    say "Adding the first admin, $ADMIN_EMAIL"
    ADMIN_OUT="$(dod-server user add "$ADMIN_EMAIL" --admin 2>&1)" || { warn "$ADMIN_OUT"; ADMIN_OUT=""; }
  fi
fi

# --- done -------------------------------------------------------------------

set -a; . "$ETC/dod.env"; set +a
apps_at="${RUNTIME_PUBLIC_URL:-}"
[[ -n "$apps_at" ]] || apps_at="http://{app}.localhost:$NODE_PORT"
echo
say "Dart on Demand is running (release $(basename "$RELEASE"))"
echo "  console and API  $API_PUBLIC_URL"
echo "  apps             $apps_at (node on port $NODE_PORT)"
echo "  settings         $ETC/dod.env"
echo "  data             $DATA (back up secret.key and api.db)"
echo "  logs             journalctl -u dod-api -u dod-node -f"
echo
if [[ -n "$ADMIN_OUT" ]]; then
  echo "$ADMIN_OUT" | sed 's/^/  /'
  echo
elif [[ "$FIRST_INSTALL" == 1 ]]; then
  echo "  Add the first admin:  sudo dod-server user add you@example.com --admin"
  echo
fi
echo "  More users:   sudo dod-server user add bob@example.com   (or dod user add, as an admin)"
echo "  Update:       run this installer again"
if [[ "$apps_at" == *.sslip.io:* ]]; then
  echo
  echo "  No domain yet, so apps use sslip.io, which turns <app>.<ip>.sslip.io into"
  echo "  this server's address with no DNS setup. It's plain HTTP, for trying it out:"
  echo "  open ports $API_PORT and $NODE_PORT in your firewall, and add a domain and HTTPS"
  echo "  before real use (docs/install.md)."
fi
if [[ "$LISTEN" == 127.0.0.1 ]]; then
  echo
  echo "  Both services listen on 127.0.0.1 only. Put HTTPS in front (Caddy, nginx or"
  echo "  a Cloudflare Tunnel): your console address to 127.0.0.1:$API_PORT, and the"
  echo "  apps' addresses to 127.0.0.1:$NODE_PORT."
fi
