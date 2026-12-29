"""THIRD-PARTY-LICENSES.txt uretir (kurulum paketine girer).

Calistirma (repo kokunden):  python -I scripts/third-party-licenses.py

Kaynaklar:
- Rust: `cargo metadata` ile `app` paketinin Windows hedefindeki NORMAL bagimliliklari (dev/build-only yok),
  lisans metinleri crate'lerin kendi LICENSE/COPYING dosyalarindan (yerel cargo onbellegi).
- MuPDF ve icindeki ucuncu taraf kutuphaneler: crates/mupdf-sys-patched/mupdf altindaki lisans dosyalari.
- npm: package.json `dependencies` ve bunlarin gecisli bagimliliklari (node_modules icindeki LICENSE dosyalari).
Ayni metin bir kez yazilir; hangi paketlere ait oldugu ustunde listelenir.
"""
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
TARGET = "x86_64-pc-windows-msvc"
LICENSE_FILE = re.compile(r"^(licen[sc]e|copying|unlicense|notice)([-_.].*)?$", re.I)
MUPDF = ROOT / "crates" / "mupdf-sys-patched" / "mupdf"
# MuPDF kaynak agacindaki, MuPDF ile birlikte derlenen ucuncu taraf kutuphaneler (ad, lisans dosyalari).
MUPDF_LIBS = [
    ("FreeType", "SPDX: FTL OR GPL-2.0-only", ["thirdparty/freetype/LICENSE.TXT"]),
    ("HarfBuzz", "MIT", ["thirdparty/harfbuzz/COPYING"]),
    ("Little CMS (lcms2)", "MIT", ["thirdparty/lcms2/LICENSE"]),
    ("OpenJPEG", "BSD-2-Clause", ["thirdparty/openjpeg/LICENSE"]),
    ("zlib", "Zlib", ["thirdparty/zlib/LICENSE"]),
    ("jbig2dec", "AGPL-3.0-or-later", ["thirdparty/jbig2dec/COPYING"]),
    ("MuJS", "ISC", ["thirdparty/mujs/COPYING"]),
    ("Gumbo parser", "Apache-2.0", ["thirdparty/gumbo-parser/COPYING"]),
    ("Brotli", "MIT", ["thirdparty/brotli/LICENSE"]),
    ("cmark-gfm", "BSD-2-Clause and MIT, see its COPYING", ["thirdparty/cmark-gfm/COPYING"]),
    ("extract (MuPDF docx output)", "AGPL-3.0-or-later", ["thirdparty/extract/COPYING"]),
    ("Tesseract", "Apache-2.0", ["thirdparty/tesseract/LICENSE"]),
    ("Leptonica", "BSD-2-Clause style", ["thirdparty/leptonica/leptonica-license.txt"]),
]
IJG = (
    "This software is based in part on the work of the Independent JPEG Group (libjpeg, bundled with MuPDF).\n"
)


URW = (
    "Base-14 fonts (URW++ Nimbus Roman/Sans/Mono, Standard Symbols, Dingbats) are embedded through MuPDF's base14-fonts feature\n"
    "(mupdf/resources/fonts/urw). The vendored source tree contains no licence file or statement for them; they are the URW++ base-35\n"
    "fonts that Artifex distributes, which are published under the GNU AGPL v3 (the same text is included above under MuPDF).\n"
    "This statement is from the maintainers' knowledge, not from a file in the tree; verify it when MuPDF is upgraded."
)


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip("\n")


def license_files(folder: Path) -> list[Path]:
    if not folder.is_dir():
        return []
    return sorted(p for p in folder.iterdir() if p.is_file() and LICENSE_FILE.match(p.name) and p.suffix.lower() != ".spdx")


def header_licence(source: Path) -> str:
    """Lisans dosyasi olmayan, metni kaynak dosyanin ilk yorumunda tasiyan crate icin o yorum."""
    comment = re.match(r"/\*(.*?)\*/", read(source), re.S).group(1)
    return "\n".join(re.sub(r"^ \* ?", "", line).rstrip() for line in comment.split("\n")).strip("\n")


def rust_packages() -> list[dict]:
    raw = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--offline", "--filter-platform", TARGET],
        cwd=ROOT, check=True, capture_output=True,
    ).stdout
    meta = json.loads(raw.decode("utf-8"))
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    by_id = {p["id"]: p for p in meta["packages"]}
    root = next(p["id"] for p in meta["packages"] if p["name"] == "app")
    seen, stack = set(), [root]
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            # kind None = normal bagimlilik; "dev" ve "build" disarida kalir.
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    members = set(meta["workspace_members"])
    # Calisma alanindaki kendi paketler listede yok; yamali MuPDF yol bagimliliklari (kaynak yok) ayri bolumde.
    return sorted((by_id[i] for i in seen if i not in members and by_id[i]["source"]), key=lambda p: (p["name"], p["version"]))


def npm_packages() -> list[tuple[str, str, str, Path]]:
    top = json.loads((ROOT / "package.json").read_text(encoding="utf-8"))
    found: dict[str, tuple[str, str, Path]] = {}
    stack = [(n, ROOT) for n in top.get("dependencies", {})]  # (paket adi, onu isteyen klasor)
    while stack:
        name, requirer = stack.pop()
        # Node cozumlemesi: isteyenin node_modules'u, sonra yukari dogru ROOT'a kadar.
        folder, base = None, requirer
        while True:
            if (base / "node_modules" / name / "package.json").is_file():
                folder = base / "node_modules" / name
                break
            if base == ROOT or base == base.parent:
                break
            base = base.parent
        if folder is None:
            continue
        pkg = json.loads((folder / "package.json").read_text(encoding="utf-8"))
        key = f"{pkg['name']}@{pkg['version']}"
        if key in found:
            continue
        lic = pkg.get("license") or pkg.get("licenses") or "unknown"
        found[key] = (pkg["version"], lic if isinstance(lic, str) else json.dumps(lic), folder)
        stack += [(n, folder) for n in pkg.get("dependencies", {})]
    return sorted((k.rsplit("@", 1)[0], v[0], v[1], v[2]) for k, v in found.items())


def main() -> None:
    # (baslik satiri, lisans metni) gruplari: ayni metin bir kez.
    groups: dict[str, dict] = {}
    notes: list[str] = []

    def add(title: str, text: str) -> None:
        h = hashlib.sha256(text.encode("utf-8")).hexdigest()
        groups.setdefault(h, {"text": text, "who": []})["who"].append(title)

    crates = rust_packages()
    for p in crates:
        title = f"{p['name']} {p['version']} (Rust crate, {p['license'] or 'see licence file'})"
        files = license_files(Path(p["manifest_path"]).parent)
        if p["name"] == "qrcodegen" and not files:
            add(title, header_licence(Path(p["manifest_path"]).parent / "src" / "lib.rs"))
        elif not files:
            notes.append(f"{title}: no licence file in the crate; licence as declared in Cargo.toml: {p['license']}; {p['repository'] or ''}".rstrip("; "))
        for f in files:
            add(title, read(f))
    add("MuPDF (patched copy in crates/mupdf-sys-patched)", read(MUPDF / "COPYING"))
    for name, spdx, files in MUPDF_LIBS:
        for rel in files:
            add(f"{name} (bundled with MuPDF, {spdx})", read(MUPDF / rel))
    add("Tesseract language data, tur and eng (tessdata_fast, Apache-2.0)", read(ROOT / "crates" / "core" / "tessdata" / "LICENSE"))
    notes.append(IJG.strip())
    notes.append(URW.strip())
    npm = npm_packages()
    for name, version, lic, folder in npm:
        title = f"{name} {version} (npm, {lic})"
        files = license_files(folder)
        if not files:
            notes.append(f"{title}: no licence file in the package; licence as declared in package.json: {lic}")
        for f in files:
            add(title, read(f))

    bar = "=" * 78
    out = [
        "THIRD-PARTY LICENSES",
        "",
        "Yadatas is licensed under the GNU Affero General Public License v3.0 (see LICENSE).",
        "It includes the third-party software listed below. This file is generated by",
        "scripts/third-party-licenses.py; do not edit it by hand.",
        "",
        f"Rust crates: {len(crates)}, npm packages: {len(npm)}.",
        "",
    ]
    for g in sorted(groups.values(), key=lambda g: (g["who"][0].lower(), len(g["text"]))):
        out += [bar, *sorted(set(g["who"]), key=str.lower), bar, "", g["text"], ""]
    if notes:
        out += [bar, "Notes", bar, "", *notes, ""]
    OUT.write_text("\n".join(out), encoding="utf-8", newline="\n")
    print(f"{OUT.name}: {len(groups)} distinct licence texts, {len(crates)} crates, {len(npm)} npm packages, {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    sys.exit(main())
