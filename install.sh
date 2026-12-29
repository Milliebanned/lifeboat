#!/bin/sh
# Installs Lifeboat on a virtax server: downloads the newest release, checks it, and puts it in /usr/local/bin.
#   curl -fsSL https://github.com/Milliebanned/lifeboat/releases/latest/download/install.sh | sh
# LIFEBOAT_VERSION=v0.1.0 takes that release; LIFEBOAT_TO=/some/folder puts it elsewhere.
set -eu
main() {
  fail() { echo "lifeboat was not installed: $1" >&2; exit 1; }
  [ "$(uname -s)" = Linux ] || fail "it runs on the virtax server itself, which is Linux"
  [ "$(uname -m)" = x86_64 ] || fail "there is only a build for x86-64, and this is $(uname -m)"
  for tool in curl tar sha256sum install; do command -v "$tool" >/dev/null || fail "it needs $tool"; done
  to=${LIFEBOAT_TO:-/usr/local/bin}
  from=https://github.com/Milliebanned/lifeboat/releases
  if [ -n "${LIFEBOAT_VERSION:-}" ]; then from=$from/download/$LIFEBOAT_VERSION; else from=$from/latest/download; fi
  as=
  [ "$(id -u)" = 0 ] || [ -w "$to" ] || { command -v sudo >/dev/null || fail "run it as root"; as=sudo; }
  work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
  file=lifeboat-linux-x86_64.tar.gz
  curl -fsSL --retry 3 "$from/$file" -o "$work/$file" || fail "cannot download $from/$file"
  curl -fsSL --retry 3 "$from/SHA256SUMS" -o "$work/SHA256SUMS" || fail "cannot download $from/SHA256SUMS"
  (cd "$work" && grep " $file\$" SHA256SUMS | sha256sum -c - >/dev/null) || fail "the download is damaged"
  tar -C "$work" -xzf "$work/$file" lifeboat
  "$work/lifeboat" --version >/dev/null || fail "it does not run on this system"
  $as install -m 755 "$work/lifeboat" "$to/lifeboat"
  echo "installed $("$to/lifeboat" --version) in $to"
  PATH="$PATH:/usr/local/bin:$HOME/.local/bin:/root/.local/bin"
  command -v vx >/dev/null || echo "note: lifeboat needs virtax's own command here too. This installs it:
  curl -fsSL https://storage.googleapis.com/virtax-releases/install-vx.sh | VIRTAX_INSTALL_DIR=$to sh"
  echo "next: https://github.com/Milliebanned/lifeboat#how-to-run-it"
}
# Only now, so that half a download does nothing.
main
