"""Check the application version in every manifest and lockfile."""
import json
import os
import tomllib
from pathlib import Path


def read(path):
    data = Path(path).read_text(encoding="utf-8")
    return json.loads(data) if path.endswith(".json") else tomllib.loads(data)


lock = read("package-lock.json")
versions = {
    "Release Please": read(".release-please-manifest.json")["."],
    "npm": read("package.json")["version"],
    "npm lock": lock["version"],
    "npm root": lock["packages"][""]["version"],
    "Tauri": read("src-tauri/tauri.conf.json")["version"],
    "Cargo": read("src-tauri/Cargo.toml")["package"]["version"],
    "Cargo lock": next(
        package["version"]
        for package in read("src-tauri/Cargo.lock")["package"]
        if package["name"] == "runnerdeck"
    ),
}
if len(set(versions.values())) != 1:
    raise SystemExit(f"Inconsistent application versions: {versions}")

tag = os.environ.get("RELEASE_TAG")
if tag and "-dev." not in tag and tag != "v" + versions["npm"]:
    raise SystemExit(f"Release tag {tag} does not match {versions['npm']}")
