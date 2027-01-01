#!/bin/sh
set -eu

work=$(mktemp -d)
trap 'result=$?; kill ${app_pid:-} ${wm_pid:-} 2>/dev/null || true; if [ "$result" -ne 0 ]; then cat "$work/openbox.log" "$work/correcte.log" "$work"/state/correcte/logs/* 2>/dev/null || true; fi' EXIT
export XDG_CONFIG_HOME="$work/config" XDG_STATE_HOME="$work/state"
mkdir -p "$XDG_CONFIG_HOME/correcte" "$work/bin"
printf 'language = "en"\nmodel_path = "/test-model.gguf"\n' > "$XDG_CONFIG_HOME/correcte/config.toml"
printf '#!/bin/sh\ntouch "%s/wrong-engine"\nexit 86\n' "$work" > "$work/bin/llama-server"
chmod 755 "$work/bin/llama-server"
export PATH="$work/bin:$PATH"

expect_clipboard() {
    for attempt in $(seq 1 25); do
        xdotool key --clearmodifiers ctrl+shift+c
        result=$(xclip -selection clipboard -o)
        [ "$result" = "$1" ] && return 0
        sleep 0.2
    done
    printf 'Expected clipboard "%s", got "%s".\n' "$1" "$result" >&2
    return 1
}

expect_editor_focus() {
    for attempt in $(seq 1 50); do
        [ "$(xdotool getactivewindow 2>/dev/null || true)" = "$window" ] && return 0
        sleep 0.1
    done
    printf 'Correcte did not focus window %s.\n' "$window" >&2
    return 1
}

correct_clipboard() {
    for attempt in $(seq 1 100); do
        [ "$(grep -h correction_started "$XDG_STATE_HOME"/correcte/logs/* 2>/dev/null | wc -l)" -ge "$1" ] && break
        xdotool key --clearmodifiers ctrl+Return
        sleep 0.2
    done
    for attempt in $(seq 1 400); do
        [ "$(grep -h correction_completed "$XDG_STATE_HOME"/correcte/logs/* 2>/dev/null | wc -l)" -ge "$1" ] && break
        sleep 0.3
    done
    expect_clipboard 'She has a dog.'
}

openbox > "$work/openbox.log" 2>&1 &
wm_pid=$!
for attempt in $(seq 1 50); do
    xprop -root _NET_SUPPORTING_WM_CHECK | grep -q '0x' && break
    sleep 0.1
done
printf 'She have a dog.' | xclip -silent -selection clipboard
test "$(xclip -selection clipboard -o)" = 'She have a dog.'
correcte > "$work/correcte.log" 2>&1 &
app_pid=$!
window=$(timeout 10 xdotool search --sync --onlyvisible --name '^Correcte$' | head -1)
test -n "$window"
expect_editor_focus

for attempt in $(seq 1 100); do
    engine_pid=$(pgrep -P "$app_pid" -x llama-server || true)
    if [ -n "$engine_pid" ] && ss -xlp | grep -F "pid=$engine_pid," | grep -q 'llama.sock'; then
        break
    fi
    sleep 0.2
done
test -n "$engine_pid"
test "$(readlink "/proc/$engine_pid/exe")" = /usr/lib/correcte/llama-server
test ! -e "$work/wrong-engine"
ss -xlp | grep -F "pid=$engine_pid," | grep 'llama.sock'
if ss -lntp | grep -F "pid=$engine_pid,"; then exit 1; fi
test -z "$(ip -o addr show scope global)"
dpkg-query -S /usr/lib/correcte/llama-server

correct_clipboard 1
printf 'Offline correction: %s\n' 'She has a dog.'

# From the draft, Tab reaches the changed passage. Enter opens the bubble and focuses Undo.
xdotool key --clearmodifiers --delay 100 Tab Return Return
expect_clipboard 'She have a dog.'
printf 'Local correction rollback passed.\n'

correct_clipboard 2
xdotool key --clearmodifiers --delay 100 Tab Tab Return
expect_clipboard 'She have a dog.'
printf 'Global correction rollback passed.\n'
xdotool windowminimize --sync "$window"
printf 'Clipboard after reopening' | xclip -silent -selection clipboard
correcte
expect_editor_focus
xdotool key --clearmodifiers ctrl+End
xdotool type '!'
expect_clipboard 'Clipboard after reopening!'
xdotool key --clearmodifiers ctrl+z
expect_clipboard 'Clipboard after reopening'
xdotool key --clearmodifiers ctrl+End Return Shift+Return
xdotool type 'Second paragraph'
expect_clipboard "$(printf 'Clipboard after reopening\n\nSecond paragraph')"
test "$(pgrep -P "$app_pid" -x llama-server)" = "$engine_pid"

xdotool key --clearmodifiers alt+F4
wait "$app_pid"
if kill -0 "$engine_pid" 2>/dev/null; then exit 1; fi
printf 'Engine stopped after closing Correcte.\n'
