#!/bin/bash
# Runs as root inside a Debian container.
set -eu
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
  at-spi2-core dbus dbus-daemon dbus-user-session xvfb xauth x11-xserver-utils xdotool xinput openbox \
  sway mutter wtype jq sudo procps python3 python3-gi gir1.2-gtk-3.0 gir1.2-gtk-4.0 \
  python3-pyqt6 qt6-wayland default-jdk libatk-wrapper-java libatk-wrapper-java-jni \
  libreoffice-writer libreoffice-calc libreoffice-gtk3 gsettings-desktop-schemas libglib2.0-bin fonts-dejavu-core \
  >/dev/null
echo "## versions"
dpkg-query -W -f '${Package} ${Version}\n' at-spi2-core libgtk-3-0* libgtk-4-1 python3-pyqt6 libreoffice-core mutter sway dbus
useradd -m tester
useradd -m other
echo 'tester ALL=(ALL) NOPASSWD:SETENV: ALL' > /etc/sudoers.d/tester
mkdir -p /tmp/a
cp /work/trial/apps/* /tmp/a/
cp /work/trial/probe/target/x86_64-unknown-linux-musl/release/probe /tmp/a/probe
javac -d /tmp/a /tmp/a/Swing.java
chmod -R a+rX /tmp/a
for server in x11 sway mutter; do
  echo "################ SERVER $server"
  runtime=/tmp/run-$server
  mkdir -p "$runtime"; chown tester "$runtime"; chmod 700 "$runtime"
  timeout 600 sudo -u tester -H env XDG_RUNTIME_DIR="$runtime" LANG=C.UTF-8 \
    dbus-run-session -- bash /work/trial/scenario.sh $server 2>&1 || echo "SERVER $server ended with $?"
  pkill -u tester || true
  pkill -u other || true
  sleep 3
done
