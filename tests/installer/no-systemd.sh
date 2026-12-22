#!/bin/sh
# Glass on a Linux without systemd: setup, crash, restart, a new login, logout and uninstall,
# in real X sessions (Xvfb). Run as root in a container with Xvfb, xauth, dbus, xclip, pipewire
# and expect:  tests/installer/no-systemd.sh <glass binary> <web folder>
set -eu
if [ "$(id -u)" = 0 ]; then
  useradd -m tester
  install -D "$1" /home/tester/.glass/bin/glass
  mkdir -p /home/tester/.glass/share/glass
  cp -r "$2" /home/tester/.glass/share/glass/web
  chown -R tester /home/tester/.glass
  mkdir -p -m 1777 /tmp/.X11-unix
  # Installed, but not what the computer runs (MX Linux).
  printf '#!/bin/sh\necho "Failed to connect to user scope bus via local transport: No such file or directory" >&2\nexit 1\n' > /usr/local/bin/systemctl
  chmod +x /usr/local/bin/systemctl
  exec su tester -s /bin/sh -c "cd; SHELL=/bin/bash sh '$(realpath "$0")'"
fi

glass=$HOME/.glass/bin/glass
entry=$HOME/.config/autostart/glass.desktop
export TERM=xterm-256color
fail() { echo "FAIL: $*"; ps -eo pid,ppid,args; cat ~/.local/state/glass/supervisor.log; exit 1; }
hosts() { pgrep -xf "$glass" || true; }
supervisors() { pgrep -xf "$glass supervise" || true; }
one() { [ "$(hosts | wc -l)" = 1 ] && [ "$(supervisors | wc -l)" = 1 ]; }
none() { [ -z "$(hosts)$(supervisors)" ]; }
within() { n=$(($1 * 5)); shift; while ! "$@"; do n=$((n - 1)); [ $n -gt 0 ] || return 1; sleep 0.2; done; }
new_host() { one && [ "$(hosts)" != "$old" ]; }
capturing() { "$glass" status | grep -qE 'capturing: *(yes|no \(nobody)'; }
session() { # display number
  Xvfb ":$1" -screen 0 1280x720x24 >/dev/null 2>&1 & x=$!
  export DISPLAY=":$1"
  within 5 test -S "/tmp/.X11-unix/X$1"
  eval "$(dbus-launch --sh-syntax)"
}

session 1; x1=$x
cat > ~/setup.exp <<EOF
set timeout 60
set stty_init "rows 60 cols 80"
spawn $glass setup
expect "What would you like to do?" { send "\r" }
expect eof
EOF
expect ~/setup.exp > ~/setup.log 2>&1 || true
grep -q 'All set' ~/setup.log || { cat ~/setup.log; fail "setup didn't finish"; }
! grep -q 'user scope bus' ~/setup.log || fail "systemctl printed over setup"
grep -aE 'https://glassdesk.dev/app/[^ ]*#r=[^ ]*&l=[A-Za-z0-9_-]{20,}' ~/setup.log >/dev/null || { cat ~/setup.log; fail "the link isn't in one piece"; }
one || fail "one host and one supervisor after setup"
within 10 capturing || { "$glass" status; fail "not capturing"; }
echo "ok: setup"

old=$(hosts); kill -9 "$old"
within 10 new_host || fail "not started again after a crash"
echo "ok: crash"

within 10 capturing || true
old=$(hosts); "$glass" restart || fail "glass restart"
new_host || fail "glass restart kept the old host"
echo "ok: restart"

old=$(hosts); "$glass" setup --yes >/dev/null 2>&1 || true
within 15 new_host || fail "setup again"
echo "ok: setup again leaves one"

# A new login, while the last session's is still there. The desktop runs the entry.
old=$(hosts); session 2; x2=$x
sh -c "$(sed -n 's/^Exec=//p' "$entry")" & 
within 15 new_host || fail "a new login doesn't take over"
tr '\0' '\n' < "/proc/$(hosts)/environ" | grep -qx 'DISPLAY=:2' || fail "still on the old session"
within 10 capturing || fail "not capturing the new session"
echo "ok: a new login takes over"

kill "$x2"
within 15 none || fail "still running after logout"
echo "ok: logout"

export DISPLAY=:1
"$glass" restart || fail "restart when stopped"
one || fail "restart when stopped"
"$glass" uninstall
none || fail "still running after uninstall"
[ ! -e "$entry" ] || fail "the autostart entry is still there"
kill "$x1"
echo "PASS: no systemd"
