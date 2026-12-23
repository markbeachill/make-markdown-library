"""Collect the licence notices of everything built into the app.

    python desktop/tools/licences.py OUTPUT
"""

import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
WANTED = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")


def packages(manifest: Path) -> dict[str, dict]:
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc", "--manifest-path", str(manifest)],
        check=True, capture_output=True,
    ).stdout
    return {f"{p['name']} {p['version']}": p for p in json.loads(out)["packages"] if p["source"]}


def main() -> None:
    output = Path(sys.argv[1])
    found = packages(HERE / "Cargo.toml") | packages(HERE / "app" / "Cargo.toml")
    # The same text is printed once, under every package that uses it.
    texts: dict[str, list[str]] = {}

    def add(name: str, file: Path) -> None:
        text = "\n".join(line.rstrip() for line in file.read_text("utf-8", "replace").strip().splitlines())
        names = texts.setdefault(text, [])
        if name not in names:
            names.append(name)

    lines = ["Markdown Library is built from the following open-source packages.", ""]
    for name, p in sorted(found.items()):
        lines.append(f"{name}: {p['license'] or 'see the notice below'}")
        for file in sorted(Path(p["manifest_path"]).parent.iterdir()):
            if file.is_file() and file.name.upper().startswith(WANTED):
                add(name, file)
    # PDFium, Tesseract and Leptonica are not Rust packages, but are built in too.
    add("PDFium and the libraries inside it", HERE / "tools" / "pdfium-licences.txt")
    tesseract = next(p for p in found.values() if p["name"] == "xberg-tesseract")
    for file in sorted((Path(tesseract["manifest_path"]).parent / "licenses").iterdir()):
        add(file.name.removesuffix("-LICENSE").title(), file)
    for file in sorted((HERE / "app" / "ui" / "vendor").glob("*LICENSE.txt")):
        add(file.name.removesuffix("-LICENSE.txt").lower(), file)
    for text, names in texts.items():
        lines += ["", "=" * 78, ", ".join(names), "=" * 78, "", text]
    output.write_text("\n".join(lines) + "\n", "utf-8")
    print(f"{len(found)} packages, {len(texts)} notices")


if __name__ == "__main__":
    main()
