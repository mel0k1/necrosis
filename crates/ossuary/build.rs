fn main() {
    println!("cargo:rustc-link-arg-bins=-Tcrates/ossuary/linker.ld");
    println!("cargo:rustc-link-arg-bins=-e_ossuary_entry");
}
