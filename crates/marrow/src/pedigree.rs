// Pedigree: the morgue's book, compiled into the kernel.
//
// The tables below are generated from donors.toml at build time — the
// same book vulture audits in CI, so the graves the kernel shows are the
// graves the audit approved. The theory of showing your papers is as old
// as the morgue itself; the practice is ours.

use crate::console;

include!(concat!(env!("OUT_DIR"), "/pedigree.rs"));

// manifest(): every organ, and the grave it was dug out from. Printed at
// boot — by 1.0 a corpse that can't name its donors isn't a corpse worth
// raising. An organ with no donor was cut from our own soil, and the
// manifest says so outright.
pub fn manifest() {
    for (organ, donors) in PEDIGREE_ORGANS {
        console::write(b"pedigree: ");
        console::write(organ.as_bytes());
        console::write(b" <- ");
        if donors.is_empty() {
            console::write(b"our own soil, no donor to thank");
        } else {
            for (i, name) in donors.iter().enumerate() {
                if i > 0 {
                    console::write(b", ");
                }
                console::write(name.as_bytes());
            }
        }
        console::write(b"\n");
    }
}

// graves(): the donors themselves, one line each — who they were, what
// license they left, what was taken and where it landed. The autopsy
// reads them out after the organs and the deaths.
pub fn graves() {
    for (name, license, organ, recipients) in PEDIGREE_GRAVES {
        console::write(b"grave: ");
        console::write(name.as_bytes());
        console::write(b" [");
        console::write(license.as_bytes());
        console::write(b"] ");
        console::write(organ.as_bytes());
        console::write(b" -> ");
        for (i, recipient) in recipients.iter().enumerate() {
            if i > 0 {
                console::write(b", ");
            }
            console::write(recipient.as_bytes());
        }
        console::write(b"\n");
    }
}
