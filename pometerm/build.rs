// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Builds the C parts: KMS (vop.c), FreeType (glyph.c), JPEG and PNG
//! (image.c), and two parts of the chip: the JPEG decoder
//! (jpegvpu.c) and the 2D copier (rga.c).
//! POMETERM_SYSROOT: a directory whose usr/include and usr/lib/<triplet>
//! are looked into before those of the system, for building for another CPU.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=POMETERM_SYSROOT");
    println!("cargo:rerun-if-changed=c");
    let mut c = cc::Build::new();
    if let Some(root) = std::env::var_os("POMETERM_SYSROOT") {
        let usr = PathBuf::from(root).join("usr");
        c.include(usr.join("include")).include(usr.join("include/freetype2")).include(usr.join("include/libdrm"));
        if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("arm") {
            c.include(usr.join("include/arm-linux-gnueabihf"));
            println!("cargo:rustc-link-search=native={}", usr.join("lib/arm-linux-gnueabihf").display());
        }
    }
    c.include("/usr/include/freetype2").include("/usr/include/libdrm");
    c.files(["c/vop.c", "c/glyph.c", "c/image.c", "c/jpegvpu.c", "c/rga.c"]).warnings(true).flag("-Wextra").opt_level(2).debug(false).compile("pometerm_c");
    for lib in ["drm", "freetype", "jpeg", "png16"] {
        println!("cargo:rustc-link-lib={lib}");
    }
}
