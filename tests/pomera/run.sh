#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
# Everything on the Pomera itself, with one command, in under 15 minutes:
#   sudo pomera/run.sh <pometerm> <user> [case ...]
# Nobody needs to press a key; the screen changes all the time. The result is
# in pometerm-test.txt in the current directory, pictures of the screen are in
# pometerm-test/. Afterwards everything is as before.
# <pometerm>-tests beside the program (cargo test --no-run) is run, too.
set -u
[ "$(id -u)" = 0 ] || { echo "sudo $0 ..." >&2; exit 1; }
[ $# -ge 2 ] || { sed -n '4,10p' "$0"; exit 1; }
bin=$(realpath "$1") user=$2; shift 2
here=$(dirname "$(realpath "$0")") work=$(pwd) result=$(pwd)/pometerm-test.txt
for d in /dev/uinput /dev/dri/card0; do [ -w "$d" ] || { echo "$d ?" >&2; exit 1; }; done
if pgrep -x pometerm >/dev/null; then echo "pometerm is running; end it first" >&2; exit 1; fi
mkdir -p "$work/pometerm-test/home"
export POMETERM_BIN="$bin" POMETERM_TEST_USER="$user" POMETERM_TEST_DIR="$work/pometerm-test/home" POMETERM_TEST_LAYOUT="${LAYOUT:-jp}"
export IME_WAIT=6 ROUNDS=30 POMETERM_TEST_OUT="$work/pometerm-test"
# With keyd the keys come from its device.
if grep -q "keyd virtual keyboard" /proc/bus/input/devices; then export POMETERM_TEST_VIA="keyd virtual keyboard+pometerm test more"; fi
was=$(cat /sys/class/tty/tty0/active)
light=$(echo /sys/class/backlight/*/brightness) lit=$(cat /sys/class/backlight/*/brightness)
cleanup() {
	pkill -9 -f "$bin" 2>/dev/null
	echo "$lit" > "$light" # a killed program may have left it dark
	rm -rf "$work/pometerm-test/home"
	python3 -B -c "import sys; sys.path.insert(0, '$here/..'); from console import activate; activate(int('${was#tty}'))"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
{
	date; uname -r; dpkg --print-architecture; cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null
	if [ -x "$bin-tests" ]; then
		echo "== frames from another process are whole"
		timeout 60 setpriv --reuid "$user" --regid "$user" --init-groups "$bin-tests" frames_are_whole 2>&1 | grep -E "whole|test result"
	fi
	cd "$here/.." || exit 1
	run() { limit=$1; shift; timeout -k 10 "$limit" python3 -B gui.py "$@"; }
	if [ $# -gt 0 ]; then
		run 880 "$@"
	else
		run 60 show
		export POMETERM_TEST_OUT=	# the pictures take long
		run 220 come_and_go ends early keys menu held dropped other_console lend
		GAP=0.01 run 150 emacs japanese conversion
		# 10000 keys for each load, one every 4 ms; GAP=0.01, 0.033 or 0.07
		# with the name of a case for the other speeds.
		GAP=${GAP:-0.004} run 420 many_quiet many_rolled many_output many_cpu many_disk many_switching many_all
		SCROLL=0:flood,0:lines run 100 idle delay scroll
		APP_ROUNDS=3 run 150 apps
	fi
	echo "== end"; date
} > "$result" 2>&1
grep -cE "^    ok" "$result"; grep -E "FAILED" "$result"
