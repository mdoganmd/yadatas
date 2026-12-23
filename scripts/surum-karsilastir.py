"""İki `surum_dokumu` klasörünü karşılaştırır. Ekrana belge metni yazmaz, yalnız sayılar.

Kullanım:  .devtools/venv/Scripts/python.exe scripts/surum-karsilastir.py <eski> <yeni> [--cikti KLASÖR] [--esik YÜZDE]
           ... scripts/surum-karsilastir.py --kendini-sina
Çıkış kodu: 0 fark yok, 1 fark var.
"""
import argparse
import difflib
import json
import sys
import tempfile
from pathlib import Path

import numpy as np
import pymupdf


def chars(old, new):
    """(eklenen, silinen) karakter sayısı."""
    if old == new:
        return 0, 0
    added = removed = 0
    for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, old, new, autojunk=False).get_opcodes():
        if tag != "equal":
            removed += i2 - i1
            added += j2 - j1
    return added, removed


def load_png(path):
    pix = pymupdf.Pixmap(str(path))
    return np.frombuffer(pix.samples, np.uint8).reshape(pix.height, pix.width, pix.n)[:, :, :3]


def pixels(old_png, new_png, side_path, threshold):
    """(farklı piksel yüzdesi, en büyük fark)."""
    a, b = load_png(old_png), load_png(new_png)
    h, w = max(a.shape[0], b.shape[0]), max(a.shape[1], b.shape[1])

    def pad(img):
        canvas = np.zeros((h, w, 3), np.uint8)
        canvas[: img.shape[0], : img.shape[1]] = img
        return canvas

    pa, pb = pad(a), pad(b)
    delta = np.abs(pa.astype(np.int16) - pb.astype(np.int16)).max(axis=2)
    if a.shape != b.shape:
        # boyutu değişen sayfada örtüşmeyen alan bütünüyle farklıdır
        delta[min(a.shape[0], b.shape[0]):, :] = 255
        delta[:, min(a.shape[1], b.shape[1]):] = 255
    percent = 100.0 * np.count_nonzero(delta) / delta.size
    if percent > threshold:
        mask = pa.copy() // 3 + 170
        mask[delta > 0] = (255, 0, 0)
        gap = np.full((h, 8, 3), 128, np.uint8)
        side = np.ascontiguousarray(np.hstack([pa, gap, pb, gap, mask]))
        side_path.parent.mkdir(parents=True, exist_ok=True)
        pymupdf.Pixmap(pymupdf.csRGB, side.shape[1], side.shape[0], side.tobytes(), False).save(str(side_path))
    return percent, int(delta.max())


def strip(value, keys):
    """Ayrıca sayılan alanlar çıkarılmış kopya: kalan her fark "öteki" sütununa düşer."""
    if isinstance(value, dict):
        return {k: strip(v, keys) for k, v in value.items() if k not in keys}
    if isinstance(value, list):
        return [strip(v, keys) for v in value]
    return value


def compare_file(old_dir, new_dir, name, out, threshold):
    old = json.loads((old_dir / name / "belge.json").read_text(encoding="utf-8"))
    new = json.loads((new_dir / name / "belge.json").read_text(encoding="utf-8"))
    r = {"sayfa": "", "eklenen": 0, "silinen": 0, "arama": 0, "piksel%": 0.0, "enbüyük": 0, "word/md": 0, "öteki": 0}
    sub = "" if "pdf" not in old and "pdf" not in new else "pdf"
    op = old.get(sub, {}) if sub else old
    np_ = new.get(sub, {}) if sub else new
    counts = op.get("pageCount", 0), np_.get("pageCount", 0)
    r["sayfa"] = str(counts[0]) if counts[0] == counts[1] else f"{counts[0]}→{counts[1]}"

    old_pages, new_pages = op.get("pages", []), np_.get("pages", [])
    for i in range(max(len(old_pages), len(new_pages))):
        a = old_pages[i] if i < len(old_pages) else {}
        b = new_pages[i] if i < len(new_pages) else {}
        added, removed = chars(a.get("text", ""), b.get("text", ""))
        r["eklenen"] += added
        r["silinen"] += removed
        fa, fb = a.get("render", {}).get("file"), b.get("render", {}).get("file")
        if fa and fb:
            percent, peak = pixels(old_dir / name / sub / fa, new_dir / name / sub / fb,
                                   out / name / f"sayfa-{i + 1:03}.png", threshold)
            r["piksel%"] = max(r["piksel%"], percent)
            r["enbüyük"] = max(r["enbüyük"], peak)
        elif fa or fb:
            r["piksel%"], r["enbüyük"] = 100.0, 255

    sa, sb = op.get("search", []), np_.get("search", [])
    r["arama"] = sum(1 for i in range(max(len(sa), len(sb))) if sa[i:i + 1] != sb[i:i + 1])
    for kind in ("docx", "markdown"):
        a, b = old.get(kind, {}), new.get(kind, {})
        r["word/md"] += sum(chars(a.get("text", ""), b.get("text", ""))) + abs(a.get("media", 0) - b.get("media", 0))
    counted = {"text", "search", "digest", "file", "media", "pageCount"}
    r["öteki"] = int(strip(old, counted) != strip(new, counted))
    return r


def differs(r):
    return "→" in r["sayfa"] or any(v for k, v in r.items() if k != "sayfa")


def compare(old_dir, new_dir, out, threshold=0.1):
    def names(root):
        return {p.parent.relative_to(root).as_posix() for p in root.glob("*/belge.json")}

    a, b = names(old_dir), names(new_dir)
    if not a or not b:
        sys.exit("döküm klasörü boş ya da yanlış")
    rows = {n: compare_file(old_dir, new_dir, n, out, threshold) for n in sorted(a & b)}
    return rows, sorted(a - b), sorted(b - a)


def report(rows, only_old, only_new):
    cols = ["sayfa", "eklenen", "silinen", "arama", "piksel%", "enbüyük", "word/md", "öteki"]
    print("  ".join(f"{c:>8}" for c in cols) + "  dosya")
    for name, r in rows.items():
        cells = [f"{r[c]:8.3f}" if c == "piksel%" else f"{r[c]:>8}" for c in cols]
        print("  ".join(cells) + f"  {name}")
    changed = sum(differs(r) for r in rows.values())
    print(f"\nÖzet: karşılaştırılan {len(rows)}, farklı {changed}, yalnız eskide {len(only_old)}, yalnız yenide {len(only_new)}")
    for label, key in (("eklenen karakter", "eklenen"), ("silinen karakter", "silinen"), ("arama farkı", "arama"),
                       ("word/md farkı", "word/md"), ("öteki alan farkı olan dosya", "öteki")):
        print(f"  {label}: {sum(r[key] for r in rows.values())}")
    print(f"  en yüksek piksel oranı: %{max((r['piksel%'] for r in rows.values()), default=0):.3f}")
    print(f"  en büyük piksel farkı: {max((r['enbüyük'] for r in rows.values()), default=0)}")
    return 1 if changed or only_old or only_new else 0


def self_test():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)

        def fake(folder, text, shade, hits, pages):
            d = root / folder / "a.pdf"
            d.mkdir(parents=True)
            samples = bytearray([255] * 300)
            samples[0] = shade
            pymupdf.Pixmap(pymupdf.csRGB, 10, 10, bytes(samples), False).save(str(d / "sayfa-001.png"))
            doc = {"opened": True, "pageCount": pages, "search": [{"word": "x", "count": hits}],
                   "pages": [{"text": text, "render": {"file": "sayfa-001.png"}}]}
            (d / "belge.json").write_text(json.dumps(doc), encoding="utf-8")

        fake("eski", "abcd", 255, 1, 1)
        fake("ayni", "abcd", 255, 1, 1)
        fake("yeni", "abXXd", 200, 2, 2)
        rows, *_ = compare(root / "eski", root / "ayni", root / "c1")
        assert not differs(rows["a.pdf"]), rows
        rows, *_ = compare(root / "eski", root / "yeni", root / "c2")
        r = rows["a.pdf"]
        assert (r["sayfa"], r["eklenen"], r["silinen"], r["arama"], r["enbüyük"]) == ("1→2", 2, 1, 1, 55), r
        assert abs(r["piksel%"] - 1.0) < 1e-9, r
        assert (root / "c2" / "a.pdf" / "sayfa-001.png").is_file()
    print("kendini sınama: tamam")


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    p = argparse.ArgumentParser()
    p.add_argument("eski", nargs="?", type=Path)
    p.add_argument("yeni", nargs="?", type=Path)
    p.add_argument("--cikti", type=Path, help="yan yana görüntüler (varsayılan: <yeni>-fark)")
    p.add_argument("--esik", type=float, default=0.1, help="yan yana görüntü için farklı piksel yüzdesi")
    p.add_argument("--kendini-sina", action="store_true")
    args = p.parse_args()
    if args.kendini_sina:
        self_test()
        return 0
    if not args.eski or not args.yeni:
        p.error("eski ve yeni klasör gerekli")
    out = args.cikti or args.yeni.with_name(args.yeni.name + "-fark")
    return report(*compare(args.eski, args.yeni, out, args.esik))


if __name__ == "__main__":
    sys.exit(main())
