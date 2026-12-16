import sys
import tomllib

REQUIRED = ("name", "born", "died", "license", "organ", "recipient")
ALLOWED = {
    "MIT",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSD-4-Clause-UC",
    "GPL-2.0",
    "GPL-3.0",
    "LGPL-2.1",
    "ISC",
    "Apache-2.0",
    "Ancient-Unix",
    "Public-Domain",
}

# The organs the kernel actually carries. Every one of them must have a
# line in [pedigree] — an organ with no recorded grave rots the whole
# morgue. Necromancer still lies in the morgue unraised, so it needs no
# donor yet; Graft rose in requiem 1.4, carrying the rio window system.
ORGANS = {
    "marrow",
    "charnel",
    "seance",
    "ouija",
    "sexton",
    "phantom",
    "ossuary",
    "sepulcher",
    "requiem",
    "lich",
    "clock",
    "procession",
    "autopsy",
    "phoenix",
    "graft",
    "vulture",
}

# Dug from our own soil: no donor, and the manifest says so.
OWN_SOIL = {"sexton", "vulture"}


def main():
    with open("donors.toml", "rb") as f:
        morgue = tomllib.load(f)
    pedigree = morgue.get("pedigree", {})
    rotten = []
    donors = {}
    for key, donor in morgue.items():
        if key == "pedigree":
            continue
        for field in REQUIRED:
            if field not in donor:
                rotten.append(f"{key}: no {field}")
        lic = donor.get("license", "")
        if lic and lic not in ALLOWED:
            rotten.append(f"{key}: unknown license {lic}")
        if donor.get("born", 0) >= donor.get("died", 0):
            rotten.append(f"{key}: born after death")
        recipients = {r.strip() for r in donor.get("recipient", "").split(",") if r.strip()}
        donors[key] = recipients

    if set(pedigree.keys()) != ORGANS:
        missing = ORGANS - set(pedigree.keys())
        extra = set(pedigree.keys()) - ORGANS
        if missing:
            rotten.append(f"pedigree: organs with no grave {sorted(missing)}")
        if extra:
            rotten.append(f"pedigree: graves for organs that do not exist {sorted(extra)}")
    for organ, listed in pedigree.items():
        names = {r.strip() for r in listed.split(",") if r.strip()}
        for name in names:
            if name not in donors:
                rotten.append(f"pedigree: {organ} names unknown donor {name}")
        if organ in OWN_SOIL and names:
            rotten.append(f"pedigree: {organ} is own soil but carries donors {sorted(names)}")
        if organ not in OWN_SOIL and not names:
            rotten.append(f"pedigree: {organ} has no donors and is not declared own soil")
        # The book and the graves must agree: what a donor's recipient
        # field lists is exactly the organs that list the donor.
        for name in names:
            if name in donors and organ not in donors[name]:
                rotten.append(f"pedigree: {name} gave to {organ} but its recipient field does not say so")
    for key, recipients in donors.items():
        for organ in recipients:
            if organ not in pedigree:
                rotten.append(f"{key}: recipient {organ} has no line in [pedigree]")
            elif key not in {r.strip() for r in pedigree[organ].split(",") if r.strip()}:
                rotten.append(f"{key}: recipient {organ} does not list {key} back")
    if rotten:
        for note in rotten:
            print("rot:", note)
        sys.exit(1)
    fed = sum(1 for o in ORGANS if pedigree.get(o, "").strip())
    print(f"morgue audit: {len(morgue) - 1} corpses, {fed} organs fed, "
          f"{len(OWN_SOIL)} from our own soil, every grave in the book agrees")


if __name__ == "__main__":
    main()
