# The tests themselves, run inside the VM by test.sh.
#   guest.zsh <password> [passkey|faults|cut]   (passkey and faults, unless told)
zmodload zsh/datetime
cd ~/glass-unlock-test
password=$1 part=${2:-all} uid=$(id -u) me=$(id -un)
right=system.login.screensaver ours=dev.glassdesk.unlock state="/Library/Application Support/Glass Unlock"
helper=/Library/PrivilegedHelperTools/dev.glassdesk.unlock daemon=/Library/LaunchDaemons/dev.glassdesk.unlock.plist
inbox="$state/inbox/$uid/ticket.json" site=https://glassdesk.dev
failed=0 began=$(date '+%F %T')

gui() { sudo launchctl asuser $uid sudo -u $me "$@"; }
within() { local end=$((EPOCHREALTIME + $1)); shift; while ((EPOCHREALTIME < end)); do "$@" && return 0; sleep .03; done; return 1; }
ms() { printf '%.0f ms' $(((EPOCHREALTIME - $1) * 1000)); }

islocked() { ioreg -n Root -d1 | grep -q '"IOConsoleLocked" = Yes'; }
opened() { ! islocked; }
# Secure input is on while the password field has the keyboard.
ready() { ioreg -n Root -d1 | grep -q kCGSSessionSecureInputPID; }
keybag() { gui ./screen keybag; }
closed_keys() { [[ $(keybag) == 1 ]]; }
key() { [[ $(gui ./sepkey use sep) == usable ]] && echo usable || echo refused; }

list() { security authorizationdb read $right 2>/dev/null | plutil -remove modified -o - -; }
write() { print -r -- "$2" | plutil -convert xml1 -o - - | sudo security authorizationdb write $1 2>/dev/null; }
yes_now() { security authorizationdb read $ours 2>/dev/null | grep -q '<string>allow</string>'; }
no_now() { security authorizationdb read $ours 2>/dev/null | grep -q '<string>deny</string>'; }
taken() { [[ ! -e $inbox ]]; }

lock() {
  sleep .7; gui ./screen lock
  within 5 islocked && within 5 ready || { echo "the screen didn't lock"; exit 1; }
  sleep .5
}
type() { caffeinate -u -t 1 & gui ./screen type "$1"; }
sign() { ./glass-unlock ask | ./soft_passkey get ${1:-key} ${2:-$site} ${3:-uv} > ticket; }
answer() { gui ./glass-unlock answer < ticket >/dev/null 2>&1; }
leave() { cat ${1:-ticket} > $inbox.new; mv $inbox.new $inbox; }

ok() { print -P "%F{green}ok%f    $1"; }
no() { print -P "%F{red}FAIL%f  $1"; failed=1; }
check() { local what=$1; shift; "$@" && ok "$what" || no "$what"; }
asked() { /usr/bin/log show --start "$1" --info --predicate 'process == "authd" AND eventMessage CONTAINS "system.login.screensaver"' | grep -c 'evaluates 1 rights'; }
by_password() {
  local t=$EPOCHREALTIME at=$(date '+%F %T')
  type $password
  if within ${2:-6} opened; then ok "$1 ($(ms $t))"; else no "$1 (macOS was asked $(asked $at) times)"; fi
}
# macOS takes about two seconds to turn a password down, and ignores the keyboard meanwhile.
turned_down() { local at=$(date '+%F %T'); type "$2"; sleep 2.6; islocked && (($(asked $at) > 0)) && ok "$1" || no "$1"; }
# The helper looks at the ticket, and our rule never says yes.
refused() { leave ${2:-ticket}; within 3 taken && ! within .4 yes_now && islocked && ok "$1" || no "$1"; }

islocked && { type $password; within 5 opened || { sleep 3; type $password; within 5 opened; } || { echo "start with the VM unlocked"; exit 1; }; }
sudo ./glass-unlock uninstall >/dev/null
stock=$(list); [[ $stock == *use-login-window-ui* && $stock != *glass* ]] || { echo "not macOS's own list: $stock"; exit 1; }
pin() { ./soft_passkey pin $1 ${2:-$uid} $site; }
# As Glass runs it: through macOS's own password dialog, here with the password filled in.
setup() { osascript -e "do shell script \"$PWD/glass-unlock setup $(pin key)\" user name \"$me\" password \"$password\" with administrator privileges" >/dev/null; }

if [[ $part == (all|passkey) ]]; then
  # Another app's rule in the list, as Codex has.
  write com.example.other '{"class":"deny"}'
  write $right '{"class":"rule","k-of-n":1,"rule":["com.example.other","use-login-window-ui"]}'
  shared=$(list); [[ $shared == *com.example.other* ]] || no "adding another app's rule"
  setup || no "setting it up"; pin stranger >/dev/null
  sudo ./glass-unlock setup $(pin other 777) >/dev/null || no "another user's passkey"

  echo "-- the password works as before"
  lock; turned_down "no ticket: Return doesn't open it" ""
  turned_down "a wrong password doesn't open it" wrong
  by_password "the password does"
  gui ./sepkey make sep >/dev/null

  echo "-- a passkey"
  for i in 1 2 3; do
    lock; sign; cp ticket last; t=$EPOCHREALTIME; answer; took=$(ms $t)
    check "a signed ticket opens it ($took)" opened
  done
  check "our rule says no again" within .5 no_now
  leave; within 3 taken; ! within .3 yes_now && ok "a ticket left while unlocked opens nothing" || no "a ticket while unlocked"

  lock; refused "the last lock's ticket" last
  sign stranger; refused "a passkey nobody pinned"
  sign other; refused "a passkey of another user of this Mac"
  sign key https://evil.example; refused "a signature for another website"
  sign key $site no-uv; refused "a passkey that didn't check who you are"
  echo '{' > junk; refused "a broken ticket" junk
  mkfifo $inbox; within 3 taken && ! within .4 yes_now && ok "a pipe for a ticket" || no "a pipe for a ticket"
  sign; leave; within 3 yes_now || no "a good ticket opens our rule"
  within 7 no_now && islocked && ok "a good ticket, but nobody presses Return: closed after five seconds" || no "closing again"
  refused "a used ticket"
  turned_down "after all that, Return doesn't open it" ""
  by_password "the password does"
  want=$(print -l 'for another time the screen was locked' "that passkey isn't pinned for this user"{,} 'signed on another website' "the passkey didn't check who you are" 'bad ticket' 'not a plain file' 'already used')
  got=$(/usr/bin/log show --start "$began" --style compact --predicate 'eventMessage BEGINSWITH "glass-unlock: refused"' | sed -n 's/.*refused a ticket: //p')
  [[ $want == $got ]] && ok "each was refused for its own reason" || no "refused for: $got"

  lock; pmset displaysleepnow; sleep 1; sign; answer; check "opens with the display asleep" opened
  lock; within 20 closed_keys || no "macOS closed the user's keys"
  sign; answer; check "opens once macOS has closed the user's keys" opened
  echo "note  after a passkey: keybag $(keybag) (0 open, 1 closed); a key kept for an unlocked Mac: $(key)"
  lock; by_password "then the password opens it"
  echo "note  after the password: keybag $(keybag); the same key: $(key)"

  sudo ./glass-unlock off 777 >/dev/null; lock; sign; answer; check "turned off for another user: still on for this one" opened
  sudo ./glass-unlock off $uid >/dev/null
  [[ $(list) == $shared && ! -e $helper && ! -e $daemon && ! -e $state ]] && ! security authorizationdb read $ours >/dev/null 2>&1 && ok "turned off for the last one: the other app's rule stays, and nothing of ours" || no "turning it off: $(list)"
  write $right '{"class":"rule","rule":["use-login-window-ui"]}'; sudo security authorizationdb remove com.example.other 2>/dev/null
fi

if [[ $part == (all|faults) ]]; then
  echo "-- when it goes wrong"
  setup
  lock
  for i in 1 2 3; do
    sign; leave; within 3 yes_now || no "a good ticket opens our rule"
    sudo pkill -9 -f 'dev.glassdesk.unlock helper'; t=$EPOCHREALTIME
    within 5 no_now && ok "helper killed while open: closed again in $(ms $t)" || no "still open after the helper was killed"
  done
  turned_down "then Return doesn't open it" ""
  by_password "the password does"

  lock; sign; sudo mv $helper /tmp/helper; leave; sleep 1; yes_now && no "open without a helper"
  turned_down "no helper: a wrong password doesn't open it" wrong; by_password "the password does"; sudo mv /tmp/helper $helper
  sudo launchctl bootout system/dev.glassdesk.unlock; sudo security authorizationdb remove $ours 2>/dev/null
  lock; turned_down "our rule deleted by hand: a wrong password doesn't open it" wrong; by_password "the password does"
  sudo rm -rf $helper $daemon $state
  lock; turned_down "all our files gone too: Return doesn't open it" ""; by_password "the password does"

  # With our rule deleted macOS drops it from the list, but keeps the count beside it.
  sudo ./glass-unlock uninstall >/dev/null && ok "uninstall works with half of it missing" || no "uninstall with half of it missing"
  write $right '{"class":"rule","rule":["use-login-window-ui"]}'; stock=$(list)
  setup; [[ $(list) != $stock ]] || no "installing changed nothing"
  sudo ./glass-unlock uninstall >/dev/null
  [[ $(list) == $stock ]] && ok "uninstall leaves macOS's list as it was" || no "uninstall: $(list)"
fi

# Leaves our rule open for the power to be cut: stop the VM hard within five seconds, start it
# and see that the rule says no.
if [[ $part == cut ]]; then
  setup; lock; sign; leave; within 3 yes_now && echo "open: cut the power now"
fi
exit $failed
