use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=SEXTON_BIN");
    println!("cargo:rustc-link-arg-bins=-Tcrates/marrow/linker.ld");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let given = match std::env::var("SEXTON_BIN") {
        Ok(given) => Path::new(&given).to_path_buf(),
        Err(_) => Path::new(&manifest).join("../../build/sexton.elf"),
    };
    let path = if given.is_absolute() {
        given
    } else {
        Path::new(&manifest).join("../..").join(given)
    };
    println!("cargo:rerun-if-changed={}", path.display());
    if !path.exists() {
        panic!(
            "sexton.elf is missing at {}: build sexton first (tools/requiem/forge.sh)",
            path.display()
        );
    }
    let path = path.canonicalize().unwrap();
    println!("cargo:rustc-env=SEXTON_BIN_PATH={}", path.display());
}
