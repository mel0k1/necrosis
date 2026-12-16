fn main() {
    println!("cargo:rustc-link-arg-bins=-Tcrates/phantom/linker.ld");
    println!("cargo:rustc-link-arg-bins=-e_phantom_entry");
}
