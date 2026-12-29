#!/usr/bin/env bash
# Installs, upgrades and removes the .deb in a throw-away Debian container.
# Never run this on a real computer.
# Usage: test-deb.sh <package.deb> <newer.deb> <version> <newer-version>
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == true ]] || { echo 'CI only.' >&2; exit 1; }

deb=$(realpath "$1")
newer=$(realpath "$2")
version=$3
newer_version=$4
package=evren-ajan-gayriresmi
policy=/etc/evren-ajan/policy.toml
export DEBIAN_FRONTEND=noninteractive

ok() { echo "ok: $*"; }
die() { echo "FAILED: $*" >&2; exit 1; }
installed() { dpkg-query -W -f='${Version}' "$package" 2>/dev/null; }

cat /etc/debian_version
apt-get update -q
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"

# With recommended packages, the way a desktop user would install it.
apt-get install --yes -q "$deb"
[[ $(installed) == "$version" ]] || die 'installed version'
ok "installed $package $version"
dpkg-query -W gnome-keyring || die 'the recommended Secret Service was not installed'
ok 'gnome-keyring came with it'

files=$(dpkg -L "$package")
for file in /usr/bin/evren-ajan-app /usr/bin/evren-ajan \
  "/usr/share/applications/Evren Ajan (gayriresmi).desktop" \
  /usr/share/doc/$package/copyright /usr/share/doc/$package/NOTICE.txt \
  /usr/share/doc/$package/THIRD-PARTY-LICENSES.txt; do
  [[ -f $file ]] || die "missing $file"
  ok "$file"
done
# Tauri picks the icon folder from the image size.
grep '^/usr/share/icons/hicolor/.*/apps/evren-ajan-app\.png$' <<<"$files" || die 'no icon'
ok 'icon'
! grep -q '^/etc' <<<"$files" || die 'the package owns a path under /etc'
ok 'nothing under /etc belongs to the package'

apt-get install --yes -q --no-install-recommends desktop-file-utils xvfb xauth xdotool dbus
desktop_file="/usr/share/applications/Evren Ajan (gayriresmi).desktop"
cat "$desktop_file"
desktop-file-validate "$desktop_file"
ok 'desktop file is valid'

for program in /usr/bin/evren-ajan-app /usr/bin/evren-ajan; do
  ! ldd "$program" | grep 'not found' || die "$program has missing libraries"
done
ok 'all libraries are there'
output=$(evren-ajan --version)
[[ $output == "evren-ajan $version" ]] || die "CLI --version printed $output"
ok "CLI --version prints '$output'"

smoke=$(mktemp)
cat >"$smoke" <<'SMOKE'
set -eu
evren-ajan-app &
app=$!
xdotool search --sync --onlyvisible --name 'Evren Ajan' > /dev/null
sleep 10
kill -0 "$app"
kill "$app"
SMOKE
timeout 120 xvfb-run -a dbus-run-session -- bash "$smoke"
ok 'the app opens a window and keeps running'

[[ ! -e /etc/evren-ajan ]] || die 'the package created the policy folder'
mkdir /etc/evren-ajan
echo 'locked = true' >"$policy"
sum=$(sha256sum "$policy")
policy_kept() {
  [[ -f $policy && $(sha256sum "$policy") == "$sum" ]] || die "policy.toml changed after $1"
  ok "policy.toml unchanged after $1"
}

apt-get install --yes -q --reinstall "$deb"
policy_kept reinstall
apt-get install --yes -q "$newer"
[[ $(installed) == "$newer_version" ]] || die 'upgraded version'
policy_kept upgrade
apt-get remove --yes -q "$package"
[[ ! -e /usr/bin/evren-ajan-app && ! -e /usr/bin/evren-ajan && ! -e $desktop_file ]] || die 'program files left behind'
ok 'the program is gone'
policy_kept remove
# apt no longer knows the package name after remove; dpkg accepts it either way.
dpkg --purge "$package"
[[ ! -e /usr/share/doc/$package ]] || die 'documentation left behind'
policy_kept purge
