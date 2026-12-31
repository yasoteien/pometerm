#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
# Makes pometerm_VERSION_armhf.deb: tools/make_deb.sh [-o DIR]. See docs/BUILD.md for what it needs.
set -euo pipefail
OUT=
while getopts o:h opt; do case $opt in o) OUT=$OPTARG ;; *) sed -n '4p' "$0"; exit 2 ;; esac; done
TOP=$(cd "$(dirname "$0")/.." && pwd); OUT=${OUT:-$TOP/target/deb}; T=arm-linux-gnueabihf; R=$OUT/root; DOC=$R/usr/share/doc/pometerm
die() { echo "make_deb: $*" >&2; exit 1; }
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$TOP/pometerm/Cargo.toml" | head -1)
DEB=$(sed -n '1s/^pometerm (\([^)]*\)).*/\1/p' "$TOP/packaging/changelog")
[ "${DEB%-*}" = "$VERSION" ] || die "the changelog says $DEB, Cargo.toml $VERSION"
grep -q "\"pometerm $VERSION\"" "$TOP/man/pometerm.1" "$TOP/man/ja/pometerm.1" || die "the manual is not of $VERSION"
rm -rf "$OUT"; mkdir -p "$OUT"; umask 022
unset CARGO_TARGET_DIR	# what is packed is taken from target/
"$TOP/build.sh" armv7-unknown-linux-gnueabihf
B=$TOP/target/armv7-unknown-linux-gnueabihf/release/pometerm
install -D -m 755 "$B" "$R/usr/bin/pometerm"
DEPENDS=$(for so in $(LC_ALL=C $T-readelf -d "$B" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p'); do
	case $so in
	libc.so.6|libm.so.6|ld-linux-armhf.so.3) echo libc6 ;; libgcc_s.so.1) echo libgcc-s1 ;; libdrm.so.2) echo libdrm2 ;;
	libfreetype.so.6) echo libfreetype6 ;; libjpeg.so.62) echo libjpeg62-turbo ;; libpng16.so.16) echo libpng16-16t64 ;; *) echo "UNKNOWN-$so" ;;
	esac
done | sort -u | paste -sd, - | sed 's/,/, /g')
case $DEPENDS in *UNKNOWN*) die "$DEPENDS" ;; esac
install -d "$R/usr/share/man/man1" "$R/usr/share/man/ja/man1" "$DOC"
gzip -9n -c "$TOP/man/pometerm.1" > "$R/usr/share/man/man1/pometerm.1.gz"
gzip -9n -c "$TOP/man/ja/pometerm.1" > "$R/usr/share/man/ja/man1/pometerm.1.gz"
P=$TOP/public; [ -d "$P" ] || P=$TOP
install -m 644 "$P/README.md" "$P/README.en.md" "$P/NOTICE.md" "$DOC/"
gzip -9n -c "$TOP/packaging/changelog" > "$DOC/changelog.Debian.gz"
install -m 644 "$TOP/packaging/copyright" "$DOC/copyright"
mkdir "$R/DEBIAN"
sed -e "s|@VERSION@|$DEB|" -e "s|@DEPENDS@|$DEPENDS|" -e "s|@INSTALLED_SIZE@|$(du -sk --exclude=DEBIAN "$R" | cut -f1)|" "$TOP/packaging/control.in" > "$R/DEBIAN/control"
(cd "$R" && find usr -type f | LC_ALL=C sort | xargs md5sum) > "$R/DEBIAN/md5sums"
N=pometerm_${DEB}_armhf.deb
dpkg-deb --root-owner-group -Zxz --build "$R" "$OUT/$N" >/dev/null
dpkg-deb -c "$OUT/$N" | awk '{print $1, $3, $6}'; dpkg-deb -f "$OUT/$N" Version Depends Recommends; (cd "$OUT" && sha256sum "$N" | tee SHA256SUMS)
