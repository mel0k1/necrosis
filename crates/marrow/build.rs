use std::fmt::Write as _;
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
        (
            "GRAFT_BIN",
            "build/graft.elf",
            "GRAFT_BIN_PATH",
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
    pedigree(&root);
}

// The morgue's book becomes kernel source. donors.toml is parsed here
// with a parser shaped for exactly this file: sections, string fields,
// comma lists. Vulture audits the same book in CI, so the graves the
// kernel shows are the graves the audit approved.
fn pedigree(root: &Path) {
    let book = root.join("donors.toml");
    println!("cargo:rerun-if-changed={}", book.display());
    let text = std::fs::read_to_string(&book)
        .unwrap_or_else(|_| panic!("donors.toml is missing at {}: no book, no kernel", book.display()));

    // donor key -> (name, license, organ, recipients), in book order.
    let mut order: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut licenses: Vec<String> = Vec::new();
    let mut organs: Vec<String> = Vec::new();
    let mut recipients: Vec<Vec<String>> = Vec::new();
    let mut pedigree: Vec<(String, Vec<String>)> = Vec::new();

    let mut section = String::new();
    let mut in_pedigree = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            in_pedigree = section == "pedigree";
            continue;
        }
        let Some((key, value)) = split_field(line) else {
            continue;
        };
        if in_pedigree {
            let donors = value.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            pedigree.push((key, donors));
            continue;
        }
        match key.as_str() {
            "name" => names.push(value),
            "license" => licenses.push(value),
            "organ" => organs.push(value),
            "recipient" => {
                order.push(section.clone());
                recipients.push(value.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
            }
            _ => {}
        }
    }

    let mut out = String::new();
    out.push_str("// generated from donors.toml by build.rs — the morgue's book, as the kernel reads it\n");
    out.push_str("pub static PEDIGREE_ORGANS: &[(&str, &[&str])] = &[\n");
    for (organ, donors) in &pedigree {
        let _ = write!(out, "    (\"{}\", &[", escape(organ));
        for (i, key) in donors.iter().enumerate() {
            let idx = order.iter().position(|k| k == key).unwrap_or_else(|| panic!("pedigree: {organ} names unknown donor {key}"));
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "\"{}\"", escape(&names[idx]));
        }
        out.push_str("]),\n");
    }
    out.push_str("];\n");
    out.push_str("pub static PEDIGREE_GRAVES: &[(&str, &str, &str, &[&str])] = &[\n");
    for idx in 0..order.len() {
        let _ = write!(
            out,
            "    (\"{}\", \"{}\", \"{}\", &[",
            escape(&names[idx]),
            escape(&licenses[idx]),
            escape(&organs[idx])
        );
        for (i, r) in recipients[idx].iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "\"{}\"", escape(r));
        }
        out.push_str("]),\n");
    }
    out.push_str("];\n");

    let out_dir = std::env::var("OUT_DIR").unwrap();
    let path = Path::new(&out_dir).join("pedigree.rs");
    std::fs::write(&path, out).unwrap();
}

fn split_field(line: &str) -> Option<(String, String)> {
    let (key, value) = line.split_once('=')?;
    let key = key.trim().to_string();
    let value = value.trim();
    let value = value.strip_prefix('"')?;
    let value = value.strip_suffix('"')?;
    Some((key, value.to_string()))
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out
}
