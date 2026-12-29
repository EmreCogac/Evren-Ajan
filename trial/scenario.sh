#!/bin/bash
# One display server, run as an ordinary user inside a private session bus.
server=$1
A=/tmp/a
P=$A/probe
L=/tmp/log-$server
mkdir -p $L
export PROBE_TIMEOUT=5
step() { echo; echo "##### [$server] $*"; }
p() { echo "\$ probe $*"; timeout 90 $P "$@" 2>&1; rc=$?; [ $rc = 0 ] || echo "(exit $rc)"; }

case $server in
x11)
  export DISPLAY=:99
  Xvfb :99 -screen 0 1280x800x24 >$L/x.log 2>&1 &
  sleep 2; openbox >$L/wm.log 2>&1 & ;;
sway)
  printf 'output HEADLESS-1 resolution 1280x800\n' > $L/sway.conf
  WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman sway -c $L/sway.conf >$L/wm.log 2>&1 &
  sleep 4
  export WAYLAND_DISPLAY=$(basename $(ls $XDG_RUNTIME_DIR/wayland-? | head -1))
  export SWAYSOCK=$(ls $XDG_RUNTIME_DIR/sway-ipc.*.sock | head -1)
  export GDK_BACKEND=wayland QT_QPA_PLATFORM=wayland SAL_USE_VCLPLUGIN=gtk3 ;;
mutter)
  mutter --headless --wayland --no-x11 --wayland-display wayland-7 --virtual-monitor 1280x800 >$L/wm.log 2>&1 &
  sleep 5
  export WAYLAND_DISPLAY=wayland-7 GDK_BACKEND=wayland QT_QPA_PLATFORM=wayland SAL_USE_VCLPLUGIN=gtk3 ;;
esac
sleep 1

focused() {
  case $server in
  x11) echo "focused window: $(xdotool getactivewindow getwindowname 2>&1)";;
  sway) echo "focused window: $(swaymsg -t get_tree | jq -r '.. | objects | select(.focused == true) | .name')";;
  mutter) echo "active frames: $($P dump 2>/dev/null | grep -E '^ *(frame|window|dialog) .* active' | cut -c1-60 | tr '\n' ';')";;
  esac
}
declare -A PID
start() { # name, command...
  local n=$1; shift
  "$@" >$L/$n.log 2>&1 &
  PID[$n]=$!
  sleep ${WAIT:-5}
  kill -0 ${PID[$n]} 2>/dev/null || { echo "$n did not start:"; tail -5 $L/$n.log; }
}
applog() { echo "  app log: $(grep -E '^(GTK3|GTK4|QT|JAVA)' $L/$1.log | tail -3 | tr '\n' '|')"; }
stopall() { kill ${PID[@]} 2>/dev/null; sleep 2; kill -9 ${PID[@]} 2>/dev/null; PID=(); }
all_apps() {
  start gtk3 python3 $A/gtk3app.py
  start gtk4 python3 $A/gtk4app.py
  start qt python3 $A/qtapp.py
}

step "window manager log"; tail -3 $L/wm.log
step "accessibility switched off (session default)"
gsettings get org.gnome.desktop.interface toolkit-accessibility
all_apps
p enable false
p apps
step "switched on while the programs already run"
p enable true
sleep 3
p apps
stopall

step "switched on before the programs start; full trees"
all_apps
p apps
p dump gtk3app
p dump gtk4app
p dump qtapp

for app in gtk3 gtk4 qt; do
  step "actions on $app"
  other=qtapp; [ $app = qt ] && other=gtk3app
  p focus $other '*' Ad
  focused
  p press ${app}app '*' Kaydet; sleep 1; applog $app; focused
  p settext ${app}app 'text|entry|text box' Ad 'Çağrı Işık'; applog $app; focused
  p inserttext ${app}app 'text|entry|text box' Ad 'X'
  p settext ${app}app 'password text' Parola 'yeni-parola'; applog $app
  p focus ${app}app '*' Ad; sleep 1; focused
done

step "button removed from the window, old reference pressed"
p stale gtk3app Gecici Kaldir; applog gtk3

step "button that opens a modal box (gtk3)"
time p press gtk3app '*' Kutu
p dump gtk3app | grep -E 'dialog|alert|OK|Tamam|took|nodes|timed'
p press gtk3app '*' OK; sleep 1; applog gtk3
step "button that opens a modal box (qt)"
time p press qtapp '*' Kutu
p apps
p press qtapp '*' OK; sleep 1; applog qt

step "stale coordinates and raw input"
if [ $server = x11 ]; then
  timeout 6 xinput test-xi2 --root >$L/xi.log 2>&1 &
  sleep 1
  xdotool mousemove 5 5 mousemove 300 300 key Escape
  sleep 6
  echo "another X client saw, without focus: $(grep -oE 'EVENT type [0-9]+ \([A-Za-z]+\)' $L/xi.log | sort | uniq -c | tr '\n' ';')"
else
  p focus gtk3app '*' Ad
  echo "wtype:"; timeout 10 wtype 'klavyeden' 2>&1; sleep 1; applog gtk3
fi

step "hung program (SIGSTOP on the gtk3 app)"
kill -STOP ${PID[gtk3]}
time p apps
time PROBE_TIMEOUT=0 timeout 30 $P apps; echo "without a timeout: exit $?"
kill -CONT ${PID[gtk3]}

step "hostile program: borrows another program's window and name"
victim=$($P apps | grep -A1 'gtk3app' | awk '/window/{print $2, $3; exit}')
echo "victim window: $victim"
cp $(readlink -f $(command -v python3)) $L/soffice.bin
start fake $L/soffice.bin $A/fakeapp.py borrow $P $victim
cat $L/fake.log | tail -3
p apps
p dump 'LibreOffice Writer' | head -12
p press 'soffice.bin' '*' Kaydet; applog gtk3
kill ${PID[fake]}; sleep 1
step "hostile program: child reference with an empty bus name"
start fake2 python3 $A/fakeapp.py emptyname $P
p apps 2>&1 | tail -8
kill ${PID[fake2]}; sleep 1
stopall

if [ $server = x11 ]; then
  step "other users"
  address=$($P address)
  echo "a11y address: $address"
  ls -l ${address#unix:path=} 2>&1 | cut -c1-120; ls -ld $XDG_RUNTIME_DIR
  xhost +local: >/dev/null
  for who in other root; do
    sudo -u $who env DISPLAY=:99 AT_SPI_BUS_ADDRESS=$address python3 $A/gtk3app.py >$L/u-$who.log 2>&1 &
    sleep 5
    echo "--- gtk3 app running as $who:"; grep -iE 'warn|error|denied|connect' $L/u-$who.log | head -3 | cut -c1-200
    p apps
    echo "--- probe run as $who against this session's bus:"
    sudo -u $who env PROBE_ADDRESS=$address timeout 20 $P apps 2>&1 | head -5
    sudo pkill -f "^python3 $A/gtk3app.py"; sleep 2
  done

  step "Java Swing, without and with the ATK bridge"
  start java java -cp $A Swing
  p dump java | head -30
  stopall
  WAIT=8 start java java -cp $A:/usr/share/java/java-atk-wrapper.jar \
    -Djavax.accessibility.assistive_technologies=org.GNOME.Accessibility.AtkWrapper Swing
  tail -3 $L/java.log
  p apps
  p dump java | head -30
  p press java '*' Kaydet; sleep 1; applog java
  p settext java 'text|entry|text box' Ad 'Deneme'
  stopall
fi

step "LibreOffice Writer"
cat > $L/belge.fodt <<'DOC'
<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2" office:mimetype="application/vnd.oasis.opendocument.text">
<office:body><office:text><text:p>Birinci paragraf: deneme metni</text:p><text:p>Ikinci paragraf</text:p></office:text></office:body></office:document>
DOC
WAIT=15 start lo soffice --norestore --nologo -env:UserInstallation=file://$L/lo $L/belge.fodt
p apps
p dump soffice | head -90
p dump soffice | grep -E 'paragraph|nodes|timed|Save|Kaydet' | head
p settext soffice paragraph '*' x
WAIT=1
stopall
pkill -f soffice.bin; sleep 3

step "LibreOffice Calc (a sheet has about a billion cells)"
printf 'ad,tutar\nAli,5\n' > $L/tablo.csv
printf 'ad;tutar\n' > /dev/null
WAIT=20 start calc soffice --norestore --nologo -env:UserInstallation=file://$L/lo2 --calc
p dump soffice | grep -E 'table|children|nodes|timed|error' | head -20
ps -o rss=,comm= -C soffice.bin
pkill -f soffice.bin
true
