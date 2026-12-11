"""Bundle dependency license notices from the exact locked Cargo sources."""

import hashlib
import json
import subprocess
import sys
from pathlib import Path

import winappsdk_runtime as runtime

_SCRIPTS_DIR = Path(__file__).resolve().parents[1]
if str(_SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPTS_DIR))
from repo_root import find_repo_root  # noqa: E402

ROOT = find_repo_root(__file__)
metadata = json.loads(
    subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT)
)
members = set(metadata["workspace_members"])
packages = sorted(
    (package for package in metadata["packages"] if package["id"] not in members),
    key=lambda package: (package["name"], package["version"]),
)
sections = {}
lines = [
    "PecoFence — third-party dependencies and runtime notices",
    "Includes runtime and build/test Rust dependencies from Cargo.lock plus the separately licensed Windows App SDK runtime and widget fonts.",
    "",
]
for package in packages:
    label = f"{package['name']} {package['version']}"
    lines.append(f"{label}: {package.get('license') or 'see upstream license'}")
    directory = Path(package["manifest_path"]).parent
    files = [
        path
        for path in directory.iterdir()
        if path.is_file() and path.name.lower().startswith(("license", "copying", "notice"))
    ]
    if package.get("license_file"):
        files.append(directory / package["license_file"])
    for path in sorted(set(files)):
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8", errors="replace").strip()
        if not text:
            continue
        digest = hashlib.sha256(text.encode()).hexdigest()
        entry = sections.setdefault(digest, {"names": [], "text": text})
        entry["names"].append(f"{label} / {path.name}")
for entry in sections.values():
    lines.extend(("", "=" * 72, "\n".join(entry["names"]), "=" * 72, entry["text"]))

sdk = runtime.load_runtime_manifest()
lines.extend(
    (
        "",
        "=" * 72,
        "Microsoft Windows App SDK Runtime " + runtime.PACKAGE_VERSION,
        "=" * 72,
        "Public source: " + sdk["package"]["url"],
        "NuGet SHA-256: " + sdk["package"]["sha256"],
        "Redistribution license: WINDOWS-APP-SDK-LICENSE.txt",
        "License SHA-256: " + sdk["license"]["sha256"],
        "Runtime inventory provenance: "
        + sdk["upstreamRuntimeList"]["repository"]
        + " at "
        + sdk["upstreamRuntimeList"]["commit"],
        "Runtime list: " + sdk["upstreamRuntimeList"]["path"],
        "Runtime list SHA-256: " + sdk["upstreamRuntimeList"]["sha256"],
    )
)
lines.extend(
    (
        "",
        "=" * 72,
        "Noto Sans SC 2.004 / Noto Serif SC 2.003 (subset, fonts/)",
        "=" * 72,
        "Public source: https://github.com/notofonts/noto-cjk",
        "Subsetting and provenance: third_party/noto-cjk/README.md",
        "",
        (ROOT / "third_party/noto-cjk/OFL.txt").read_text(encoding="utf-8").strip(),
    )
)
lines.extend(
    (
        "",
        "=" * 72,
        "China holiday data (holiday-cn)",
        "=" * 72,
        "Public source: https://github.com/NateScarlet/holiday-cn",
        "Provenance: third_party/holiday-cn/README.md",
        "",
        (ROOT / "third_party/holiday-cn/LICENSE").read_text(encoding="utf-8").strip(),
    )
)
Path(sys.argv[1]).write_text("\n".join(lines) + "\n", encoding="utf-8")
print(f"Bundled {len(sections)} license texts for {len(packages)} dependencies")
