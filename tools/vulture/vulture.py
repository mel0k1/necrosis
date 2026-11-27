import sys
import tomllib

REQUIRED = ("name", "born", "died", "license", "organ", "recipient")
ALLOWED = {
    "MIT",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "GPL-2.0",
    "GPL-3.0",
    "LGPL-2.1",
    "ISC",
    "Apache-2.0",
    "Ancient-Unix",
    "Public-Domain",
}


def main():
    with open("donors.toml", "rb") as f:
        morgue = tomllib.load(f)
    rotten = []
    for key, donor in morgue.items():
        for field in REQUIRED:
            if field not in donor:
                rotten.append(f"{key}: no {field}")
        lic = donor.get("license", "")
        if lic and lic not in ALLOWED:
            rotten.append(f"{key}: unknown license {lic}")
        if donor.get("born", 0) >= donor.get("died", 0):
            rotten.append(f"{key}: born after death")
    if rotten:
        for note in rotten:
            print("rot:", note)
        sys.exit(1)
    print(f"morgue audit: {len(morgue)} corpses, every one has a will")


if __name__ == "__main__":
    main()
