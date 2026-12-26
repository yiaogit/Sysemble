#!/usr/bin/env python3
"""Hold the inventories that `sbom` steps write against CycloneDX's own schema.

Usage:
    python tools/check-sbom-schema.py [--schema DIR] [--require] [FILE ...]

Without FILE the runtime's own code writes one inventory for each package
manager it knows (this needs cargo). The schema (CycloneDX 1.5 and the two
files it refers to) is fetched into a temporary directory and never kept; it is
the one with the digests below or it is not used. Without a network this says
that it skipped, and ends with 0; with --require it ends with 1.

    --schema DIR   take the three files from DIR instead of the network
    --require      being unable to check is a failure

Exit codes: 0 all of them hold (or skipped), 1 one does not, 2 usage error or
a missing dependency.

Requires: jsonschema
    pip install jsonschema
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = "https://raw.githubusercontent.com/CycloneDX/specification/1.5/schema/"
SCHEMA = "bom-1.5.schema.json"
FILES = {
    SCHEMA: "067f7824b08653839ea050ae9e09ca48375eadc2652b0e2a299476e7db90335b",
    "spdx.schema.json": "4f6e2b05c05d26a4f2dc5879fbc2fca94b0a28db46289d0c51345621b71cfbfc",
    "jsf-0.82.schema.json": "8bae002c25e723db7ee1f26afde680ae1a2b1a8f6b4b4b0fd65dc3becb090aae",
}


class Unreachable(Exception):
    """The schema is not to be had here."""


def schema_files(directory: Path | None) -> dict[str, dict]:
    files = {}
    for name, digest in FILES.items():
        if directory is not None:
            data = (directory / name).read_bytes()
        else:
            try:
                with urllib.request.urlopen(SOURCE + name, timeout=30) as answer:
                    data = answer.read()
            except (urllib.error.URLError, OSError) as error:
                raise Unreachable(f"{SOURCE}{name}: {error}") from error
        found = hashlib.sha256(data).hexdigest()
        if found != digest:
            raise ValueError(f"{name} is another file than the one this was written for: {found}")
        files[name] = json.loads(data)
    return files


def validator(files: dict[str, dict]):
    from jsonschema import Draft7Validator, FormatChecker
    from referencing import Registry, Resource
    from referencing.jsonschema import DRAFT7

    # The schema refers to its neighbours by their file names; its own `$id`
    # makes web addresses of these.
    base = files[SCHEMA]["$id"].rsplit("/", 1)[0]
    resources = [(f"{base}/{name}", Resource(contents=text, specification=DRAFT7)) for name, text in files.items()]
    Draft7Validator.check_schema(files[SCHEMA])
    return Draft7Validator(files[SCHEMA], registry=Registry().with_resources(resources), format_checker=FormatChecker())


def samples(directory: Path) -> list[Path]:
    """Inventories written by the code that writes them in a verdict."""
    command = ["cargo", "test", "-q", "-p", "sysemble-runtime", "--lib", "--"]
    command += ["--ignored", "--exact", "inventory::inventory_tests::samples_for_the_schema"]
    environment = {**os.environ, "SYSEMBLE_SBOM_SAMPLES": str(directory)}
    subprocess.run(command, cwd=ROOT, env=environment, check=True, stdout=subprocess.DEVNULL)
    return sorted(directory.glob("*.json"))


def problems(check, document: object) -> list[str]:
    def told(error) -> str:
        place = "/".join(str(part) for part in error.absolute_path) or "(the whole)"
        return f"{place}: {error.message[:300]}"

    found = [told(error) for error in check.iter_errors(document)]
    # What the schema says in words only: a reference names one thing.
    if isinstance(document, dict):
        described = (document.get("metadata") or {}).get("component") or {}
        named = [described.get("bom-ref"), *(one.get("bom-ref") for one in document.get("components") or [])]
        named = [name for name in named if name is not None]
        found += [f"bom-ref {name!r} is there twice" for name in sorted({name for name in named if named.count(name) > 1})]
        for composition in document.get("compositions") or []:
            found += [f"compositions name {name!r}, which is not there" for name in composition.get("assemblies") or [] if name not in named]
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--schema", type=Path, metavar="DIR")
    parser.add_argument("--require", action="store_true")
    parser.add_argument("files", nargs="*", type=Path, metavar="FILE")
    asked = parser.parse_args()
    try:
        files = schema_files(asked.schema)
        check = validator(files)
    except Unreachable as error:
        print(f"skipped: the schema cannot be fetched: {error}")
        return 1 if asked.require else 0
    except ImportError as error:
        print(f"error: {error}; run: pip install jsonschema", file=sys.stderr)
        return 2
    except (OSError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    print(f"schema: CycloneDX 1.5, {SCHEMA} sha256 {FILES[SCHEMA]}")

    with tempfile.TemporaryDirectory(prefix="sysemble-sbom-") as directory:
        documents = asked.files or samples(Path(directory))
        if not documents:
            print("error: no inventory was written", file=sys.stderr)
            return 1
        failures = 0
        for path in documents:
            try:
                document = json.loads(path.read_bytes())
                found = problems(check, document)
                said = f"{len(document.get('components') or [])} components" if not found else ""
            except (OSError, ValueError, AttributeError) as error:
                found = [f"cannot be read: {error}"]
            failures += bool(found)
            print(f"{'FAIL' if found else 'ok  '}  {path.name}  {'' if found else said}".rstrip())
            for line in found[:20]:
                print(f"      {line}")
    print(f"{len(documents) - failures} hold, {failures} do not")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
