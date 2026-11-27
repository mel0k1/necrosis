use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=SEXTON_BIN");
    println!("cargo:rustc-link-arg-bins=-Tcrates/marrow/linker.ld");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let root = Path::new(&manifest).join("../..");
    for (env, default, out) in [
        (
            "SEXTON_BIN",
            "build/sexton.elf",
            "SEXTON_BIN_PATH",
        ),
        (
            "PHANTOM_BIN",
            "build/phantom.elf",
            "PHANTOM_BIN_PATH",
        ),
        (
            "OSSUARY_BIN",
            "build/ossuary.elf",
            "OSSUARY_BIN_PATH",
        ),
    ] {
        let given = match std::env::var(env) {
            Ok(given) => Path::new(&given).to_path_buf(),
            Err(_) => root.join(default),
        };
        let path = if given.is_absolute() {
            given
        } else {
            Path::new(&manifest).join("../..").join(given)
        };
        println!("cargo:rerun-if-changed={}", path.display());
        if !path.exists() {
            panic!(
                "{} is missing at {}: build sexton and phantom first (tools/requiem/forge.sh)",
                default,
                path.display()
            );
        }
        let path = path.canonicalize().unwrap();
        println!("cargo:rustc-env={}={}", out, path.display());
    }
}
