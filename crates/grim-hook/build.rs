// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Link hygiene for the launcher (C-023). The root `build.rs` never reaches the
//! nested build's link line, so the flag is emitted here.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // 0x800 = LOAD_LIBRARY_SEARCH_SYSTEM32: dependent DLLs resolve from System32 only,
    // never from the directory beside `grim-hook.exe`. link.exe and lld-link both take it.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    // Hook profile on x86_64 Linux: PIE keeps about 22 KB of `.rela.dyn` entries that a
    // non-PIE image resolves at link time, so gnu links non-PIE to stay under its size budget.
    // musl keeps its static-pie startup object (rcrt1.o, which segfaults in a non-PIE image)
    // and packs the same relocations as RELR instead.
    if std::env::var("OPT_LEVEL").as_deref() == Ok("z")
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64")
    {
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("gnu") => println!("cargo:rustc-link-arg-bins=-no-pie"),
            Ok("musl") => println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs"),
            _ => {}
        }
    }
    // `hook` profile (opt-level z) on x86_64 Linux gnu only: its default linker is rust-lld,
    // which takes these; the musl target links through GNU ld, which fails on `--icf`.
    // `panic = "abort"` never unwinds, so the eh_frame lookup table is dead weight; ICF folds
    // identical generic instantiations. Together they keep the launcher under its size budget.
    if std::env::var("OPT_LEVEL").as_deref() == Ok("z")
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
    {
        for arg in ["--no-eh-frame-hdr", "--icf=all", "--build-id=none"] {
            println!("cargo:rustc-link-arg-bins=-Wl,{arg}");
        }
    }
}
