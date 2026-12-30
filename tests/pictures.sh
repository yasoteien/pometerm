#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
# Makes the pictures for gui.py wallpapers (ImageMagick): four quarters, red,
# green, blue and white, in all kinds of files; and files that are none.
#   pictures.sh <directory>
set -eu
mkdir -p "$1"; cd "$1"
q() { # width height
	convert -size "$(($1 / 2))x$(($2 / 2))" \( xc:'rgb(220,30,30)' xc:'rgb(30,200,30)' +append \) \( xc:'rgb(30,30,220)' xc:'rgb(240,240,240)' +append \) -append "$3"
}
q 1024 600 png:q.png
q 1920 1080 png:hd.png
q 600 2000 png:tall.png
q 3000 400 png:wide.png
j="-quality 90 -sampling-factor 2x2 -interlace none"
convert q.png $j good.jpg
convert hd.png $j hd.jpg
convert tall.png $j tall.jpg
convert wide.png $j wide.jpg
convert q.png $j 'good 空白 と日本語.jpg'
convert q.png -quality 90 -interlace JPEG good_progressive.jpg
convert q.png -quality 90 -sampling-factor 1x1 good_444.jpg
convert q.png -quality 90 -sampling-factor 2x1 good_422.jpg
convert q.png -colorspace CMYK -quality 90 cmyk.jpg
convert q.png -colorspace Gray $j gray.jpg
convert q.png -colorspace Gray gray.png
convert q.png -interlace PNG good_interlaced.png
convert q.png \( -size 1024x600 xc:white -fill black -draw "rectangle 512,300 1024,600" \) -alpha off -compose CopyOpacity -composite clear.png
cp q.png good_really_png.jpg
cp good.jpg good_really_jpeg.png
convert -size 1x1 xc:'rgb(30,200,30)' one.png
# Lies on its side: the camera notes 6.
convert q.png -rotate 270 +repage -quality 90 -sampling-factor 2x2 side.jpg
python3 - <<'P'
import struct
d = open("side.jpg", "rb").read()
t = b"II*\0\x08\0\0\0" + struct.pack("<HHHIHHI", 1, 0x0112, 3, 1, 6, 0, 0)
open("good_turned.jpg", "wb").write(d[:2] + b"\xff\xe1" + struct.pack(">H", len(t) + 8) + b"Exif\0\0" + t + d[2:])
d = open("good.jpg", "rb").read()
open("bad_cut.jpg", "wb").write(d[:len(d) // 2])
d = open("q.png", "rb").read()
open("bad_cut.png", "wb").write(d[:len(d) // 2])
P
rm side.jpg
echo text > bad_text.jpg
: > bad_empty.png
mkdir -p bad_directory
# 48 million pixels.
q 8000 6000 png:big.png
convert big.png $j big.jpg
convert big.png -quality 85 -interlace JPEG big_progressive.jpg
ls -la
