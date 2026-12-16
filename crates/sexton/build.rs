fn main() {
    println!("cargo:rustc-link-arg-bins=-Tcrates/sexton/linker.ld");
    println!("cargo:rustc-link-arg-bins=-e_sexton_entry");
}
