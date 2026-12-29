#!/bin/bash
# Runs on the Ubuntu runner itself: how do Flatpak and Snap programs look on the bus?
A=$PWD/trial/probe/target/x86_64-unknown-linux-musl/release
P=$A/probe
export PROBE_TIMEOUT=5 DISPLAY=:99
Xvfb :99 >/tmp/x.log 2>&1 &
sleep 2
$P enable true
echo "##### flatpak"
timeout 300 flatpak run --socket=x11 org.gnome.Calculator >/tmp/fp.log 2>&1 &
sleep 25
tail -5 /tmp/fp.log
$P apps
$P dump | grep -E '^==|push button|button' | head -15
echo "flatpak info seen through the proxy process:"
for pr in $(pgrep -x xdg-dbus-proxy); do grep -E '^name=|^\[' /proc/$pr/root/.flatpak-info 2>&1 | head -4; done
echo "processes:"; ps -eo pid,user,comm,args | grep -E 'xdg-dbus-proxy|gnome-calculator|bwrap' | grep -v grep | cut -c1-220
flatpak kill org.gnome.Calculator
sleep 3
echo "##### snap"
timeout 200 snap run gnome-calculator >/tmp/sn.log 2>&1 &
sleep 30
tail -5 /tmp/sn.log
$P apps
ps -eo pid,user,comm,args | grep -E 'gnome-calculator' | grep -v grep | cut -c1-220
true
