fn main() {
    println!("cargo:rustc-link-arg-bins=-Tcrates/graft/linker.ld");
    println!("cargo:rustc-link-arg-bins=-e_graft_entry");
}
