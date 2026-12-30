#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
# Runs a command as root in a small virtual machine with a console, a display
# (vkms) and uinput: nothing of the screen or the keyboard of this machine is
# touched. Its root is that of this machine, read only, under a layer in
# memory.
#   run.sh <seconds> <directory for results> <command ...>
# VM: a directory with bzImage (kernel.cfg), optional: qemu/ (qemu and its
# files, unpacked), fonts/ (over /usr/share/fonts), CPUS.
set -eu
seconds=$1 out=$2; shift 2
here=$(cd "$(dirname "$0")" && pwd)
VM=${VM:-$here}
mkdir -p "$out"; out=$(cd "$out" && pwd)
printf '%s\n' "$*" > "$out/command"
rm -f "$out/status"
q=qemu-system-x86_64
if [ -d "$VM/qemu" ]; then
	q=$VM/qemu/usr/bin/$q
	LD_LIBRARY_PATH=$VM/qemu/usr/lib/x86_64-linux-gnu
	export LD_LIBRARY_PATH
	set -- -L "$VM/qemu/usr/share/qemu" -L "$VM/qemu/usr/share/seabios"
else
	set --
fi
timeout -k 5 "$seconds" "$q" "$@" -M q35 -accel kvm -cpu host -smp "${CPUS:-4}" -m 1500 -display none -vga none -nodefaults -no-reboot \
	-serial "file:$out/serial" -kernel "$VM/bzImage" \
	-fsdev local,id=root,path=/,security_model=none,readonly=on,multidevs=remap -device virtio-9p-pci,fsdev=root,mount_tag=root \
	-fsdev "local,id=out,path=$out,security_model=none" -device virtio-9p-pci,fsdev=out,mount_tag=out \
	-append "root=root rootfstype=9p rootflags=trans=virtio,version=9p2000.L,msize=262144 ro console=ttyS0 loglevel=4 panic=-1 vkms.enable_overlay=1 video=Virtual-1:1024x600 consoleblank=0 init=$here/init -- $VM $here"
[ "$(cat "$out/status" 2>/dev/null)" = 0 ]
