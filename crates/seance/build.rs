use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor = manifest.join("vendor");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap_or_default();

    let mut cc = Command::new("cc");
    cc.arg("-O2")
        .arg("-c")
        .arg(vendor.join("sha1block.c"))
        .arg("-o")
        .arg(out.join("sha1block.o"));

    if target.ends_with("-none") {
        // Freestanding kernel/userland: no red zone, no SSE, no stack
        // protector, no PIC — the object links into fixed-address binaries.
        cc.args([
            "-ffreestanding",
            "-fno-stack-protector",
            "-fno-pic",
            "-mno-red-zone",
            "-mno-sse",
            "-mno-mmx",
            // The organ runs bare-metal: no CET endbr64 (a #UD on a
            // pre-Broadwell CPU), no unwind tables, base x86-64 only.
            "-fcf-protection=none",
            "-fno-asynchronous-unwind-tables",
            "-march=x86-64",
        ]);
    }

    let status = cc.status().expect("cc: the Plan 9 organ would not compile");
    if !status.success() {
        panic!("cc failed compiling vendor/sha1block.c");
    }

    let ar_status = Command::new("ar")
        .args(["rcs"])
        .arg(out.join("libsha1block.a"))
        .arg(out.join("sha1block.o"))
        .status()
        .expect("ar: could not seal the organ");
    if !ar_status.success() {
        panic!("ar failed archiving sha1block.o");
    }

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=sha1block");
    println!("cargo:rerun-if-changed=vendor/sha1block.c");
    println!("cargo:rerun-if-changed=vendor/sha1shim.h");
}
