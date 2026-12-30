#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
# Release build without the paths of the machine that made it.
# build.sh [target], for example armv7-unknown-linux-gnueabihf
set -eu
cd "$(dirname "$0")"
here=$(pwd)
RUSTFLAGS="--remap-path-prefix=$here=pometerm --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$(rustc --print sysroot)=rust"
export RUSTFLAGS
exec cargo build --release --locked -p pometerm ${1:+--target "$1"}
