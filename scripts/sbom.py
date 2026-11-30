#!/usr/bin/env python3
"""Write a software bill of materials for the programs Downrange ships, as CycloneDX 1.5 JSON.

    scripts/sbom.py > dist/downrange-sbom.cdx.json
    scripts/sbom.py --check            # exit 1 if a crate has no licence in its metadata

It lists every crate the shipped programs are built from: the dependencies of downranged,
downrange-ui and downrange-gen that are used at run time or at build time, not test-only ones.
Each comes with its version, its licence as its own Cargo.toml states it, where it came from, and
the SHA-256 checksum Cargo.lock pins for it. All target platforms are included, so a crate only
used on Windows is listed for Linux too.

Needs cargo and Python 3.11 or newer. Reads Cargo.lock; changes nothing.
"""

import json
import subprocess
import sys
import tomllib
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SHIPPED = ["downranged", "downrange-ui", "downrange-gen"]


def main(argv):
    meta = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked"],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    )
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
    checksums = {(p["name"], p["version"]): p.get("checksum") for p in lock["package"]}
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

    # Walk from the shipped programs over normal and build dependencies.
    roots = [p["id"] for p in meta["packages"] if p["name"] in SHIPPED and p["id"] in meta["workspace_members"]]
    if len(roots) != len(SHIPPED):
        sys.exit(f"sbom: expected {SHIPPED} in the workspace, found {[packages[r]['name'] for r in roots]}")
    seen, todo = set(), list(roots)
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] in (None, "build") for k in d["dep_kinds"]):
                todo.append(d["pkg"])

    version = next(p["version"] for p in meta["packages"] if p["name"] == "downranged")
    components, missing = [], []
    for i in sorted(seen, key=lambda i: (packages[i]["name"], packages[i]["version"])):
        p = packages[i]
        local = p.get("source") is None
        c = {
            "type": "application" if p["name"] in SHIPPED else "library",
            "bom-ref": f"pkg:cargo/{p['name']}@{p['version']}",
            "name": p["name"],
            "version": p["version"],
            "purl": f"pkg:cargo/{p['name']}@{p['version']}",
        }
        if p.get("license"):
            c["licenses"] = [{"expression": p["license"]}]
        elif p.get("license_file"):
            c["licenses"] = [{"license": {"name": f"see {p['license_file']} in the crate"}}]
        else:
            missing.append(f"{p['name']} {p['version']}")
        if p.get("repository"):
            c["externalReferences"] = [{"type": "vcs", "url": p["repository"]}]
        if local:
            c["description"] = "part of Downrange"
        elif checksums.get((p["name"], p["version"])):
            c["hashes"] = [{"alg": "SHA-256", "content": checksums[(p["name"], p["version"])]}]
        components.append(c)

    deps = [
        {
            "ref": f"pkg:cargo/{packages[i]['name']}@{packages[i]['version']}",
            "dependsOn": sorted(
                {
                    f"pkg:cargo/{packages[d['pkg']]['name']}@{packages[d['pkg']]['version']}"
                    for d in nodes[i]["deps"]
                    if d["pkg"] in seen and any(k["kind"] in (None, "build") for k in d["dep_kinds"])
                }
            ),
        }
        for i in sorted(seen)
    ]
    bom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        # Same Cargo.lock, same serial number: the file is reproducible.
        "serialNumber": "urn:uuid:" + str(uuid.uuid5(uuid.NAMESPACE_URL, "downrange:" + version + ":" + (ROOT / "Cargo.lock").read_text())),
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "bom-ref": f"pkg:cargo/downrange@{version}",
                "name": "Downrange",
                "version": version,
                "licenses": [{"expression": "AGPL-3.0-only"}],
            },
        },
        "components": components,
        "dependencies": deps,
    }
    if "--check" in argv:
        print(f"{len(components)} crates, {len(missing)} without licence metadata")
        for m in missing:
            print("  no licence:", m)
        return 1 if missing else 0
    json.dump(bom, sys.stdout, indent=1)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
