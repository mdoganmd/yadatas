"""Deneme PDF'lerini üretir. Kullanım: make_fixtures.py [<çıktı klasörü> [--2d1 | --all [--large]]]"""
import os
import random
import shutil
import sys
from pathlib import Path

import pymupdf

A4 = (595, 842)
FILLER = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. " * 3


def small(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.insert_text((72, 100), "Sayin Ahmet Yilmaz, TC 12345678901 numarali basvurunuz alindi.", fontsize=11)
    p.insert_text((72, 130), "Bu satir yerinden oynamamali.", fontsize=11)
    w = pymupdf.Widget()
    w.field_type = pymupdf.PDF_WIDGET_TYPE_TEXT
    w.field_name = "adsoyad"
    w.rect = pymupdf.Rect(72, 160, 300, 180)
    p.add_widget(w)
    doc.new_page(width=A4[0], height=A4[1]).insert_text((72, 100), "Ikinci sayfa.", fontsize=11)
    doc.save(path)


def report(path):
    doc = pymupdf.open()
    for n in range(1, 101):
        p = doc.new_page(width=A4[0], height=A4[1])
        p.insert_text((72, 100), f"Sayfa {n}", fontsize=18)
        p.insert_textbox(pymupdf.Rect(72, 130, 523, 400), FILLER, fontsize=11)
    doc.save(path, garbage=3, deflate=True)


def rotated(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.insert_text((72, 100), "Dondurulmus sayfa", fontsize=14)
    p.set_rotation(90)
    doc.save(path)


def mixed(path):
    doc = pymupdf.open()
    doc.new_page(width=595, height=842).insert_text((72, 100), "A4 dikey", fontsize=14)
    doc.new_page(width=1191, height=842).insert_text((72, 100), "A3 yatay", fontsize=14)
    doc.save(path)


def poster(path):
    doc = pymupdf.open()
    doc.new_page(width=14400, height=14400).insert_text((720, 1440), "Poster", fontsize=400)
    doc.save(path)


def meta(path):
    doc = pymupdf.open()
    for _ in range(2):
        doc.new_page(width=A4[0], height=A4[1])
    doc.set_metadata({
        "title": "Deneme Raporu", "author": "Ayşe Yılmaz", "subject": "Özet", "keywords": "deneme, rapor",
        "creator": "make_fixtures", "producer": "PyMuPDF",
        "creationDate": "D:20261014094200+03'00'", "modDate": "D:20261103160800+03'00'",
    })
    doc.save(path)


def encrypted(src, path):
    doc = pymupdf.open(src)
    doc.save(path, encryption=pymupdf.PDF_ENCRYPT_AES_256, user_pw="test123", owner_pw="owner-test123")


def corrupt(path):
    with open(path, "wb") as f:
        f.write(random.Random(1).randbytes(2048))


def scan(path):
    doc = pymupdf.open()
    w, h = 2480, 3508
    for _ in range(100):
        pix = pymupdf.Pixmap(pymupdf.csGRAY, w, h, os.urandom(w * h), False)
        jpeg = pix.tobytes("jpeg", jpg_quality=75)
        doc.new_page(width=A4[0], height=A4[1]).insert_image(pymupdf.Rect(0, 0, *A4), stream=jpeg)
    doc.save(path)


def long(path):
    doc = pymupdf.open()
    for n in range(1, 1001):
        doc.new_page(width=A4[0], height=A4[1]).insert_text((72, 100), f"Sayfa {n}", fontsize=18)
    doc.save(path, garbage=3, deflate=True)


def book(path):
    """3C-4 kitap modu: 12 sayfa, 7. sayfa yatay (842x595), ötekiler A4 dikey; büyük sayfa numarası ve aranabilir "Sayfa N".
    Ham PDF yazılır: bayt bayt aynı çıkar (PyMuPDF her seferinde yeni /ID koyar)."""
    kids = " ".join(f"{3 + 2 * i} 0 R" for i in range(12))
    objs = ["<< /Type /Catalog /Pages 2 0 R >>", f"<< /Type /Pages /Kids [{kids}] /Count 12 >>"]
    for n in range(1, 13):
        w, h = (842, 595) if n == 7 else (595, 842)
        objs.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {4 + 2 * (n - 1)} 0 R {FONT} >>")
        big = (w - 110 * len(str(n))) // 2  # kabaca ortada; 200 pt Helvetica rakamı ~111 pt genişlikte
        objs.append((f"", f"BT /F1 24 Tf 72 {h - 100} Td (Sayfa {n}) Tj ET BT /F1 200 Tf {big} {h // 2 - 70} Td ({n}) Tj ET".encode()))
    raw_pdf(path, objs)


def links(path):
    doc = pymupdf.open()
    doc.new_page(width=A4[0], height=A4[1])
    doc.new_page(width=A4[0], height=A4[1]).insert_text((72, 100), "Hedef sayfa", fontsize=11)
    p = doc[0]
    items = [
        (100, {"kind": pymupdf.LINK_URI, "uri": "https://example.com/"}),
        (140, {"kind": pymupdf.LINK_URI, "uri": "mailto:kisi@example.com"}),
        (180, {"kind": pymupdf.LINK_GOTO, "page": 1}),
        (220, {"kind": pymupdf.LINK_LAUNCH, "file": "calc.exe"}),
        (260, {"kind": pymupdf.LINK_URI, "uri": "file:///C:/Windows/System32/calc.exe"}),
        (300, {"kind": pymupdf.LINK_URI, "uri": "javascript:app.alert(1)"}),
    ]
    for y, d in items:
        p.insert_text((20, y + 14), "Link", fontsize=11)
        p.insert_link({**d, "from": pymupdf.Rect(72, y, 272, y + 20)})
    doc.save(path)


def nonembedded(path):
    doc = pymupdf.open()
    page = doc.new_page(width=A4[0], height=A4[1])
    fonts = {}
    for name, base in [("F1", "Calibri,Bold"), ("F2", "Verdana"), ("F3", "YokBoyleBirYaziTipi")]:
        desc = doc.get_new_xref()
        doc.update_object(desc, f"<< /Type /FontDescriptor /FontName /{base} /Flags 32 /FontBBox [-500 -300 1300 1000] "
                                "/ItalicAngle 0 /Ascent 750 /Descent -250 /CapHeight 650 /StemV 80 >>")
        font = doc.get_new_xref()
        doc.update_object(font, f"<< /Type /Font /Subtype /TrueType /BaseFont /{base} /Encoding /WinAnsiEncoding /FontDescriptor {desc} 0 R >>")
        fonts[name] = font
    content = doc.get_new_xref()
    doc.update_object(content, "<< >>")
    doc.update_stream(content, b"BT /F1 18 Tf 72 742 Td (Kalin Calibri) Tj ET BT /F2 14 Tf 72 700 Td (Verdana satiri) Tj ET "
                               b"BT /F3 14 Tf 72 660 Td (Eksik yazi tipi) Tj ET")
    res = " ".join(f"/{n} {x} 0 R" for n, x in fonts.items())
    doc.xref_set_key(page.xref, "Resources", f"<< /Font << {res} >> >>")
    doc.xref_set_key(page.xref, "Contents", f"{content} 0 R")
    doc.save(path)


def outline(path):
    doc = pymupdf.open()
    for n in range(1, 7):
        doc.new_page(width=A4[0], height=A4[1]).insert_text((72, 100), f"Sayfa {n} işaret", fontsize=14)
    doc.set_toc([[1, "Bölüm 2", 2], [1, "Bölüm 4", 4], [1, "Bölüm 6", 6]])
    doc[0].insert_link({"kind": pymupdf.LINK_GOTO, "page": 4, "from": pymupdf.Rect(72, 200, 272, 220)})
    doc.save(path)


def signed(path, line=None):
    doc = pymupdf.open()
    doc.new_page(width=A4[0], height=A4[1])
    if line:
        doc[0].insert_text((72, 100), line, fontsize=12)
    doc.new_page(width=A4[0], height=A4[1])
    w = pymupdf.Widget()
    w.field_type = pymupdf.PDF_WIDGET_TYPE_SIGNATURE
    w.field_name = "imza"
    w.rect = pymupdf.Rect(72, 700, 272, 760)
    w = doc[0].add_widget(w)
    sig = doc.get_new_xref()
    doc.update_object(sig, "<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached "
                           "/ByteRange [0 0 0 0] /Contents <00> /M (D:20261114000000Z) >>")
    doc.xref_set_key(w.xref, "V", f"{sig} 0 R")
    doc.save(path)


def encrypted_outline(src, path):
    doc = pymupdf.open(src)
    doc.save(path, encryption=pymupdf.PDF_ENCRYPT_AES_256, user_pw="test123", owner_pw="sahip456",
             permissions=pymupdf.PDF_PERM_PRINT)


def raw_pdf(path, objs):
    """Elle yazılan PDF (pymupdf gerekmez). objs: 1'den başlayan ardışık nesne gövdeleri; (sözlük, bayt) çifti akıştır."""
    out = bytearray(b"%PDF-1.7\n")
    offs = []
    for n, body in enumerate(objs, 1):
        offs.append(len(out))
        if isinstance(body, tuple):
            d, data = body
            out += f"{n} 0 obj\n<< {d} /Length {len(data)} >>\nstream\n".encode() + data + b"\nendstream\nendobj\n"
        else:
            out += f"{n} 0 obj\n{body}\nendobj\n".encode()
    xref = len(out)
    out += f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode()
    for o in offs:
        out += f"{o:010d} 00000 n \n".encode()
    out += f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    with open(path, "wb") as f:
        f.write(out)


def _text_stream(text):
    return b"BT /F1 14 Tf 72 700 Td (" + text.encode("latin-1") + b") Tj ET"


FONT = "/Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"


def tagged(path):
    """3 sayfa; 2. sayfa ("Gizli sayfa icerigi") etiket ağacı, adlandırılmış hedef, OpenAction, form alanı ve
    açıklama yanıtı (/IRT) ile başka yerlerden de başvurulur. Silinen sayfa dosyada kalmamalı."""
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> /StructTreeRoot 10 0 R "
        "/AcroForm << /Fields [9 0 R] >> "
        "/Names << /Dests << /Names [(acik) [3 0 R /Fit] (gizli) [4 0 R /Fit]] >> >> "
        "/Dests << /eskiacik [3 0 R /Fit] /eskigizli [4 0 R /Fit] >> /OpenAction [4 0 R /Fit] >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R {FONT} /Annots [13 0 R] /StructParents 0 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 7 0 R {FONT} /Annots [9 0 R] >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 8 0 R {FONT} >>",
        ("", _text_stream("Acik sayfa 1")),
        ("", _text_stream("Gizli sayfa icerigi")),
        ("", _text_stream("Acik sayfa 3")),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (gizlialan) /V (GizliDeger) /Rect [72 600 300 620] /P 4 0 R /F 4 >>",
        "<< /Type /StructTreeRoot /K [11 0 R] /ParentTree 12 0 R >>",
        "<< /Type /StructElem /S /P /P 10 0 R /Pg 4 0 R /K 0 >>",
        "<< /Nums [0 [11 0 R]] >>",
        "<< /Type /Annot /Subtype /Text /Rect [72 650 90 668] /Contents (yanit) /IRT 9 0 R /P 3 0 R /F 4 >>",
    ])


def annots(path):
    """1 sayfa: vurgu ve metin ek açıklaması (kopyalanmalı), açılır pencere (atlanır), iç bağlantı (atlanır)."""
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R {FONT} /Annots [5 0 R 6 0 R 7 0 R 8 0 R] >>",
        ("", _text_stream("Not sayfasi")),
        "<< /Type /Annot /Subtype /Highlight /Rect [72 695 200 712] /QuadPoints [72 712 200 712 72 695 200 695] /C [1 1 0] /Contents (vurgu notu) /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Text /Rect [300 700 318 718] /Contents (metin notu) /Popup 7 0 R /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Popup /Rect [320 700 420 760] /Parent 6 0 R /P 3 0 R >>",
        "<< /Type /Annot /Subtype /Link /Rect [72 500 200 520] /Dest [3 0 R /Fit] /P 3 0 R /F 4 >>",
    ])


def orphan(path):
    """2 sayfa + sayfa ağacı dışında, /Names /Dests ile başvurulan bir sayfa nesnesi (bayat hedef). Düz bir yeniden
    sıralama yazımı bunun yüzünden reddedilmemeli."""
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R /Names << /Dests << /Names [(eski) [5 0 R /Fit]] >> >> >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R {FONT} >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 7 0 R {FONT} >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 8 0 R {FONT} >>",
        ("", _text_stream("Ilk sayfa")),
        ("", _text_stream("Ikinci sayfa")),
        ("", _text_stream("Yetim sayfa")),
    ])


def leak(path):
    """3 sayfa; 1. sayfanın /AA /O eylemi 2. sayfaya gider ve temizlenmez: 2. sayfayı silen yazım yedek denetime takılmalı."""
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R {FONT} /AA << /O << /S /GoTo /D [4 0 R /Fit] >> >> >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 7 0 R {FONT} >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 8 0 R {FONT} >>",
        ("", _text_stream("Sayfa bir")),
        ("", _text_stream("Sayfa iki")),
        ("", _text_stream("Sayfa uc")),
    ])


def stale(path):
    """leak.pdf gibi (1. sayfanın /AA eylemi 2. sayfaya gider) ve hiçbir yerden başvurulmayan fazladan bir sayfa
    nesnesi (artımlı güncelleme artığı) taşır; ulaşılamaz nesne yedek denetimin payını şişirmemeli."""
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R {FONT} /AA << /O << /S /GoTo /D [4 0 R /Fit] >> >> >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 7 0 R {FONT} >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 8 0 R {FONT} >>",
        ("", _text_stream("Sayfa bir")),
        ("", _text_stream("Sayfa iki")),
        ("", _text_stream("Sayfa uc")),
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 8 0 R {FONT} >>",
    ])


def broken_page(path):
    """Üç sayfa: ortadaki Flate akışı bozuk; diğerlerinde Türkçe arama metni var."""
    font = "/Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [1 /dotlessi] >> >> >> >>"
    text = b"BT /F1 14 Tf 72 700 Td (K\\001r\\001k deneme) Tj ET"
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R {font} >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 7 0 R {font} >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 8 0 R {font} >>",
        ("", text),
        ("/Filter /FlateDecode", b"bozuk flate akisi"),
        ("", text),
    ])


def quadrants_jpg(path):
    """32x16 JPEG, Exif yönü yok: sol üst kırmızı, sağ üst yeşil, sol alt mavi, sağ alt sarı (Exif yönü testleri için)."""
    from PIL import Image

    img = Image.new("RGB", (32, 16))
    for x in range(32):
        for y in range(16):
            img.putpixel((x, y), [[(255, 0, 0), (0, 255, 0)], [(0, 0, 255), (255, 255, 0)]][y // 8][x // 16])
    img.save(path, "JPEG", quality=95, subsampling=0)


def _widget(page, ftype, name, rect, value=None, flags=0, **kw):
    w = pymupdf.Widget()
    w.field_type = ftype
    w.field_name = name
    w.rect = pymupdf.Rect(*rect)
    if value is not None:
        w.field_value = value
    w.field_flags = flags
    for k, v in kw.items():
        setattr(w, k, v)
    return page.add_widget(w)


def forms(path):
    """2B form deneme dosyası, iki sayfa. 1. sayfada her alan türü; 2. sayfada 'adsoyad' adlı ikinci alan."""
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.insert_text((72, 60), "Basvuru formu", fontsize=14)
    T, C, R = pymupdf.PDF_WIDGET_TYPE_TEXT, pymupdf.PDF_WIDGET_TYPE_CHECKBOX, pymupdf.PDF_WIDGET_TYPE_RADIOBUTTON
    _widget(p, T, "adsoyad", (72, 80, 300, 100))
    _widget(p, T, "aciklama", (72, 110, 300, 170), flags=pymupdf.PDF_TX_FIELD_IS_MULTILINE)
    _widget(p, T, "tckn", (72, 180, 300, 200), flags=pymupdf.PDF_TX_FIELD_IS_COMB, text_maxlen=11)
    _widget(p, T, "posta", (72, 210, 160, 230), text_maxlen=5)
    _widget(p, C, "kabul", (72, 240, 90, 258))
    for x in (72, 120):
        _widget(p, R, "cinsiyet", (x, 270, x + 18, 288))
    _widget(p, pymupdf.PDF_WIDGET_TYPE_COMBOBOX, "il", (72, 300, 300, 320),
            choice_values=["Adana", "Ankara", "Antalya", "Bursa", "İstanbul"])
    _widget(p, pymupdf.PDF_WIDGET_TYPE_COMBOBOX, "ilce", (72, 330, 300, 350), flags=pymupdf.PDF_CH_FIELD_IS_EDIT,
            choice_values=["Merkez", "Cankaya", "Kadikoy"])
    _widget(p, pymupdf.PDF_WIDGET_TYPE_LISTBOX, "diller", (72, 360, 300, 420),
            flags=pymupdf.PDF_CH_FIELD_IS_MULTI_SELECT, choice_values=["Turkce", "Ingilizce", "Almanca", "Fransizca"])
    _widget(p, pymupdf.PDF_WIDGET_TYPE_TEXT, "basvuruno", (72, 430, 300, 450), value="BSV-2026-0418",
            flags=pymupdf.PDF_FIELD_IS_READ_ONLY)
    _widget(p, pymupdf.PDF_WIDGET_TYPE_BUTTON, "gonder", (72, 460, 160, 485), field_label="Gonder")
    _widget(p, pymupdf.PDF_WIDGET_TYPE_SIGNATURE, "imza", (72, 700, 272, 760))
    # radyo kutularının açık durum adları K ve E olsun (pymupdf "None" adını verir)
    p.insert_font(fontname="arial", fontfile="C:/Windows/Fonts/arial.ttf")  # Helvetica'da "ı" yok
    for w, on, label in zip([w for w in p.widgets() if w.field_name == "cinsiyet"], ("K", "E"), ("Kad\u0131n", "Erkek")):
        p.insert_text((w.rect.x1 + 4, w.rect.y1 - 4), label, fontname="arial", fontsize=11)
        dot = doc.get_new_xref()
        doc.update_object(dot, "<< /Type /XObject /Subtype /Form /BBox [0 0 18 18] >>")
        doc.update_stream(dot, b"q 0 g 5 5 8 8 re f Q")
        off = doc.xref_get_key(w.xref, "AP/N/Off")[1]
        doc.xref_set_key(w.xref, "AP/N", f"<< /Off {off} /{on} {dot} 0 R >>")
        doc.xref_set_key(w.xref, "AS", "/Off")
        doc.xref_set_key(int(doc.xref_get_key(w.xref, "Parent")[1].split()[0]), "V", "/Off")
    q = doc.new_page(width=A4[0], height=A4[1])
    q.insert_text((72, 60), "Ikinci sayfa", fontsize=14)
    _widget(q, pymupdf.PDF_WIDGET_TYPE_TEXT, "adsoyad", (72, 80, 300, 100))
    doc.save(path)


_ACROFORM = ("/NeedAppearances true /DA (/Helv 0 Tf 0 g) "
             "/DR << /Font << /Helv << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>")


def forms_noap(path):
    """/AP'siz yazı, onay ve liste kutusu (combo değil); NeedAppearances true."""
    raw_pdf(path, [
        f"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R] {_ACROFORM} >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R {FONT} /Annots [5 0 R 6 0 R 7 0 R] >>",
        ("", _text_stream("Gorunumsuz form")),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (yazi) /V (Merhaba) /Rect [72 600 300 620] /P 3 0 R /F 4 /DA (/Helv 12 Tf 0 g) >>",
        "<< /Type /Annot /Subtype /Widget /FT /Btn /T (onay) /V /Yes /AS /Yes /Rect [72 560 90 578] /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Widget /FT /Ch /T (liste) /Opt [(Bir) (Iki) (Uc)] /V (Iki) /Rect [72 480 300 520] /P 3 0 R /F 4 /DA (/Helv 12 Tf 0 g) >>",
    ])


def forms_js(path):
    """/AA hesaplamalı iki yazı alanı (toplam, kdv) ve /CO; girdiler fiyat ve adet. JavaScript çalıştırılmamalı."""
    def calc(js):
        return f"/AA << /C << /S /JavaScript /JS ({js}) >> >>"
    raw_pdf(path, [
        f"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R 8 0 R] /CO [7 0 R 8 0 R] {_ACROFORM} >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R {FONT} /Annots [5 0 R 6 0 R 7 0 R 8 0 R] >>",
        ("", _text_stream("Hesapli form")),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (fiyat) /V (10) /Rect [72 600 200 620] /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (adet) /V (3) /Rect [72 570 200 590] /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (toplam) /V (30) /Rect [72 540 200 560] /P 3 0 R /F 4 "
        + calc("event.value = Number(this.getField\\(\"fiyat\"\\).value) * Number(this.getField\\(\"adet\"\\).value);") + " >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (kdv) /V (6) /Rect [72 510 200 530] /P 3 0 R /F 4 "
        + calc("event.value = Number(this.getField\\(\"toplam\"\\).value) * 0.2;") + " >>",
    ])


def forms_encrypted(src, path):
    """Kullanıcı şifresi test123; form doldurma izni (bit 9) kapalı, yalnız yazdırma açık."""
    doc = pymupdf.open(src)
    doc.save(path, encryption=pymupdf.PDF_ENCRYPT_AES_256, user_pw="test123", owner_pw="sahip456",
             permissions=pymupdf.PDF_PERM_PRINT)


def forms_rotated(path):
    """/Rotate 90 ve /Rotate 270 sayfa; her birinde yazı alanı ve onay kutusu."""
    doc = pymupdf.open()
    for rot in (90, 270):
        p = doc.new_page(width=A4[0], height=A4[1])
        p.insert_text((72, 60), f"Rotate {rot}", fontsize=14)
        _widget(p, pymupdf.PDF_WIDGET_TYPE_TEXT, f"yazi{rot}", (72, 80, 300, 100))
        _widget(p, pymupdf.PDF_WIDGET_TYPE_CHECKBOX, f"onay{rot}", (72, 120, 90, 138))
        p.set_rotation(rot)
    doc.save(path)


def forms_broken(path):
    """/FT'siz alan; /Rect'i sayı olmayan alan; /Kids döngüsü kuran alan; yanında sağlam yazı alanı (saglam)."""
    raw_pdf(path, [
        f"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R 8 0 R] {_ACROFORM} >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R {FONT} /Annots [5 0 R 6 0 R 7 0 R 8 0 R] >>",
        ("", _text_stream("Bozuk alanli form")),
        "<< /Type /Annot /Subtype /Widget /T (ftsiz) /V (x) /Rect [72 700 300 720] /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (rectsiz) /Rect [/a /b /c /d] /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (dongu) /Kids [7 0 R] /Rect [72 620 300 640] /P 3 0 R /F 4 >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (saglam) /V (Merhaba) /Rect [72 580 300 600] /P 3 0 R /F 4 /DA (/Helv 12 Tf 0 g) >>",
    ])


def forms_200(path):
    """Tek sayfada 200 yazı alanı (4 sütun x 50 satır)."""
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    for i in range(200):
        c, r = divmod(i, 50)
        x, y = 20 + c * 142, 20 + r * 15
        _widget(p, pymupdf.PDF_WIDGET_TYPE_TEXT, f"f{i + 1:03d}", (x, y, x + 130, y + 13))
    doc.save(path)


def plain_form(path):
    """Alansız düz form: kutucuk çizgileri ve 'Tarih:' satırı yalnız çizim ve metin."""
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.insert_text((72, 60), "Duz form", fontsize=14)
    for i, label in enumerate(("Ad Soyad:", "Adres:")):
        y = 100 + i * 40
        p.insert_text((72, y), label, fontsize=11)
        p.draw_rect(pymupdf.Rect(160, y - 14, 400, y + 6))
    p.insert_text((72, 200), "Onay:", fontsize=11)
    p.draw_rect(pymupdf.Rect(160, 186, 176, 202))
    p.insert_text((72, 240), "Tarih:", fontsize=11)
    p.draw_line((160, 242), (300, 242))
    doc.save(path)


# ---- 2C: kalıcı silme deneme dosyaları (kişisel veriler uydurmadır) ----
def tc_checksum(d9):
    d = [int(c) for c in d9]
    d10 = ((sum(d[0::2]) * 7) - sum(d[1::2])) % 10
    return d9 + str(d10) + str((sum(d) + d10) % 10)


def iban_check(bban):
    """'TR' + 2 sağlama hanesi + bban (22 hane); mod 97 kuralı."""
    n = int(bban + "292700")  # T=29, R=27, 00
    return f"TR{98 - n % 97:02d}{bban}"


TC_OK = tc_checksum("284910573")  # 28491057310
TC_BAD = TC_OK[:-1] + str((int(TC_OK[-1]) + 1) % 10)
IBAN_OK = iban_check("0006100519786457841326")
IBAN_BAD = IBAN_OK[:-1] + str((int(IBAN_OK[-1]) + 1) % 10)
IBAN_OK_G = " ".join(IBAN_OK[i:i + 4] for i in range(0, 26, 4))
ARIAL = "C:/Windows/Fonts/arial.ttf"


def _txt(page, y, text, size=11, x=72, turkish=False):
    # Helvetica düz metin verir; gömülü Arial boşlukları NBSP çıkardığı için yalnız Türkçe harfli satırda kullanılır
    if turkish:
        page.insert_text((x, y), text, fontname="arial", fontfile=ARIAL, fontsize=size)
    else:
        page.insert_text((x, y), text, fontsize=size)


def _text_png(text, w=220, h=40, at=None, lines=None):
    """PNG: tek satır yazı; ya da `lines` = [(x, y, metin)] ile sayfa ölçüsünde, metin sayfadaki yerinde."""
    d = pymupdf.open()
    p = d.new_page(width=w, height=h)
    for x, y, t in lines or [(6, h - 12, text)]:
        p.insert_text((x, y), t, fontsize=22)
    return p.get_pixmap(dpi=144).tobytes("png")


def redact_personal(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    lines = [
        "Dilekce - Mehmet Demir",
        f"Ad Soyad: Mehmet Demir  TC Kimlik No: 284 910 573 {TC_OK[-2:]}",
        f"Kimlik (bitisik): {TC_OK}   Gecersiz numara: {TC_BAD}",
        f"IBAN: {IBAN_OK}",
        f"IBAN gruplu: {IBAN_OK_G}",
        f"Gecersiz IBAN: {IBAN_BAD}",
        "Telefon: 0532 418 72 90   +90 (312) 555 12 34   05324187290",
        "E-posta: mehmet.demir@eposta.org",
        "\u0130SMA\u0130L I\u015eIK \u0131l\u0131k \u0131rmak",
        "Basvuru sahibi olarak ben Mehmet",
        "Demir, yukaridaki bilgilerin dogru oldugunu beyan ederim.",
    ]
    for i, t in enumerate(lines):
        _txt(p, 100 + i * 30, t, 14 if i == 0 else 11, turkish=t.startswith("İSMA"))
    q = doc.new_page(width=A4[0], height=A4[1])
    _txt(q, 100, "Ikinci sayfa: Mehmet Demir imzasi.")
    doc.set_metadata({"title": "Dilekce Mehmet Demir", "author": "Mehmet Demir", "creator": "make_fixtures",
                      "producer": "PyMuPDF", "creationDate": "D:20261114000000+00'00'", "modDate": "D:20261114000000+00'00'"})
    doc.set_xml_metadata('<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">'
                         '<rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator><rdf:Seq><rdf:li>Mehmet Demir</rdf:li>'
                         '</rdf:Seq></dc:creator></rdf:Description></rdf:RDF></x:xmpmeta>')
    doc.save(path)


def redact_rotated(path):
    doc = pymupdf.open()
    for rot in (90, 270):
        p = doc.new_page(width=A4[0], height=A4[1])
        _txt(p, 100, f"Ad Soyad: Mehmet Demir (Rotate {rot})")
        _txt(p, 130, f"TC: {TC_OK}")
        _txt(p, 160, f"Gecersiz TC: {TC_BAD}")
        _txt(p, 190, f"IBAN: {IBAN_OK}")
        _txt(p, 220, f"Gecersiz IBAN: {IBAN_BAD}")
        p.set_rotation(rot)
    doc.save(path)


def redact_image_text(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.insert_image(pymupdf.Rect(72, 100, 292, 140), stream=_text_png("GIZLI 12345"))
    _txt(p, 125, "Gercek metin satiri", x=310)
    doc.save(path)


def redact_scan_ocr(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    rows = [(72, 100, f"Gizli Ad Soyad {TC_OK}"), (72, 140, f"Gecersiz numara {TC_BAD}")]
    p.insert_image(pymupdf.Rect(0, 0, 595, 842), stream=_text_png("", 595, 842, lines=rows))
    for x, y, t in rows:  # görünmez katman görseldeki yazının tam üstünde (aynı konum ve boyut)
        p.insert_text((x, y), t, fontsize=22, render_mode=3)
    doc.save(path)


def redact_incremental(path):
    """İlk sürüm elle yazılır (düz dizgi: eski metin ham baytlarda aranabilsin); sonra artımlı kayıtla içerik değişir."""
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R {FONT} >>",
        ("", _text_stream("ESKI-SURUM-GIZLI")),
    ])
    doc = pymupdf.open(path)
    doc.update_stream(4, _text_stream("YENI-SURUM"))
    doc.saveIncr()


def redact_annot_field(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    _txt(p, 100, "Mehmet Demir", 12)
    p.add_freetext_annot(pymupdf.Rect(72, 88, 200, 106), "Mehmet Demir", fontsize=12).update()
    note = p.add_text_annot((300, 90), "Not: Mehmet Demir")
    note.set_popup(pymupdf.Rect(320, 90, 460, 150))
    _widget(p, pymupdf.PDF_WIDGET_TYPE_TEXT, "adsoyad", (70, 86, 210, 108), value="Mehmet Demir")
    p.add_freetext_annot(pymupdf.Rect(72, 400, 300, 420), "Bagimsiz not", fontsize=12).update()
    # iki kutulu 'telefon': kutu A (230,88,320,106) ad satırının yanında, kutu B (72,300,172,320) uzakta (ekran, y aşağı)
    par = doc.get_new_xref()
    kids = [doc.get_new_xref(), doc.get_new_xref()]
    doc.update_object(par, f"<< /FT /Tx /T (telefon) /V (0532 418 72 90) /Kids [{kids[0]} 0 R {kids[1]} 0 R] >>")
    for k, r in zip(kids, ("230 736 320 754", "72 522 172 542")):
        doc.update_object(k, f"<< /Type /Annot /Subtype /Widget /Parent {par} 0 R /Rect [{r}] /F 4 /P {p.xref} 0 R "
                             "/DA (/Helv 11 Tf 0 g) >>")
    doc.xref_set_key(p.xref, "Annots", doc.xref_get_key(p.xref, "Annots")[1].rstrip("]") + f" {kids[0]} 0 R {kids[1]} 0 R]")
    cat = doc.pdf_catalog()
    doc.xref_set_key(cat, "AcroForm/Fields", doc.xref_get_key(cat, "AcroForm/Fields")[1].rstrip("]") + f" {par} 0 R]")
    doc.save(path)


def redact_xobject(path):
    """İki sayfa da aynı Form XObject'i (Arial gömülü, "Ortak Metin Ayşe") çizer."""
    src = pymupdf.open()
    sp = src.new_page(width=300, height=40)
    sp.insert_text((0, 28), "Ortak Metin Ayşe", fontname="arial", fontfile=ARIAL, fontsize=14)
    doc = pymupdf.open()
    for _ in range(2):
        doc.new_page(width=A4[0], height=A4[1]).show_pdf_page(pymupdf.Rect(72, 100, 372, 140), src, 0)
    doc = pymupdf.open("pdf", doc.tobytes())  # show_pdf_page doldurur nesne numaralarını kayıtta; bir tur yeniden aç
    res = [int(doc.xref_get_key(pg.xref, "Resources")[1].split()[0]) for pg in doc]  # Resources dolaylı nesne
    first = doc.xref_get_key(res[0], "XObject/fzFrm0")[1]
    doc.xref_set_key(res[1], "XObject/fzFrm0", first)  # ikinci sayfa aynı nesneyi gösterir
    doc.save(path, garbage=3)


def redact_hex(path):
    import zlib
    comp = zlib.compress(b"BT /F1 14 Tf 72 640 Td (Mehmet Demir) Tj ET", 9)
    utf16 = "FEFF" + "Mehmet Demir".encode("utf-16-be").hex().upper()
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents [4 0 R 5 0 R] {FONT} /Annots [6 0 R] >>",
        ("", b"BT /F1 14 Tf 72 700 Td <4D65686D6574> Tj ET\nBT /F1 14 Tf 72 670 Td (\\115ehmet) Tj ET"),
        ("/Filter /FlateDecode", comp),
        f"<< /Type /Annot /Subtype /Text /Rect [400 700 420 720] /Contents <{utf16}> /F 4 >>",
    ])


def redact_encrypted(src, path):
    doc = pymupdf.open(src)
    doc.save(path, encryption=pymupdf.PDF_ENCRYPT_AES_256, user_pw="test123", owner_pw="sahip456",
             permissions=pymupdf.PDF_PERM_PRINT)


def redact_100(path):
    doc = pymupdf.open()
    for n in range(1, 101):
        p = doc.new_page(width=A4[0], height=A4[1])
        for i, t in enumerate((f"Sayfa {n} - Ad Soyad: Mehmet Demir", f"TC: {TC_OK}", f"IBAN: {IBAN_OK}",
                               "Telefon: 0532 418 72 90", "E-posta: mehmet.demir@eposta.org",
                               f"Gecersiz TC: {TC_BAD}", f"Gecersiz IBAN: {IBAN_BAD}",
                               "Dolgu metni birinci satir.", "Dolgu metni ikinci satir.")):
            _txt(p, 100 + i * 24, t)
    doc.save(path, garbage=3, deflate=True)


# ---- 2D-1: metin düzenleme ve yalnız metni silme ----
def edit_basic(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    font = p.insert_font(fontname="gara", fontfile="C:/Windows/Fonts/GARA.TTF")
    p.insert_text((72, 205), "PDF", fontsize=160)
    for y, name, text in (
        (280, "tiro", "Times satiri"),
        (310, "helv", "Helvetica satiri"),
        (340, "cour", "Courier satiri"),
        (370, "gara", "Garamond satiri"),
        (400, "hebo", "Kalin satir"),
        (430, "heit", "Italik satir"),
    ):
        p.insert_text((72, y), text, fontname=name, fontsize=14)
    p.insert_text((72, 480), "Renkli satir", fontsize=14, color=(0.12, 0.35, 0.75))
    point = pymupdf.Point(72, 535)
    p.insert_text(point, "Egik satir", fontsize=14, morph=(point, pymupdf.Matrix(15)))
    _txt(p, 765, "Dipnot", 6)
    doc.subset_fonts()
    descendant = int(doc.xref_get_key(font, "DescendantFonts")[1].strip("[]").split()[0])
    descriptor = int(doc.xref_get_key(descendant, "FontDescriptor")[1].split()[0])
    for xref, key in ((font, "BaseFont"), (descendant, "BaseFont"), (descriptor, "FontName")):
        doc.xref_set_key(xref, key, "/ABCDEF+Garamond")
    doc.save(path, garbage=3, deflate=True, no_new_id=True)


def edit_tight(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    for i, text in enumerate(("İŞĞ", "Alt satir", "İŞĞ", "Baska alt satir")):
        _txt(p, 100 + 14 * i, text, 14, turkish=True)
    doc.subset_fonts()
    doc.save(path, garbage=3, deflate=True, no_new_id=True)


def edit_link(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    email = "yazar@example.com"
    _txt(p, 100, email, 14)
    _txt(p, 150, "Komsu satir", 14)
    p.insert_link({"kind": pymupdf.LINK_URI, "from": pymupdf.Rect(70, 82, 215, 106), "uri": f"mailto:{email}"})
    _widget(p, pymupdf.PDF_WIDGET_TYPE_TEXT, "saydam", (170, 87, 235, 106),
            value="Deger", fill_color=None, border_color=None, text_fontsize=8)
    p.add_freetext_annot(pymupdf.Rect(185, 95, 280, 115), "Aciklama", fontsize=9).update()
    doc.save(path, no_new_id=True)


def edit_rotated(path):
    doc = pymupdf.open()
    for rot in (90, 270):
        p = doc.new_page(width=A4[0], height=A4[1])
        _txt(p, 100, f"Duz satir {rot}", 14)
        p.set_rotation(rot)
    doc.save(path, no_new_id=True)


def edit_ocr(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    text = "Taranmis satir"
    p.insert_image(pymupdf.Rect(72, 70, 292, 110), stream=_text_png(text))
    p.insert_text((78, 98), text, fontsize=22, render_mode=3)
    doc.save(path, deflate=True, no_new_id=True)


def edit_unreadable(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    _txt(p, 100, "ABC", 14, turkish=True)
    _txt(p, 130, "Gercek soru?", 14)
    doc.subset_fonts()
    font = next(f[0] for f in p.get_fonts() if f[4] == "arial")
    # Glifler görünür kalırken Unicode karşılıkları kaybolur.
    doc.xref_set_key(font, "ToUnicode", "null")
    doc.save(path, garbage=3, deflate=True, no_new_id=True)


def edit_rtl(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.insert_htmlbox(pymupdf.Rect(72, 70, 523, 125), '<p dir="rtl" lang="ar">مرحبا بكم</p>',
                     css="p { font-size: 18pt; text-align: right; }")
    doc.save(path, garbage=3, deflate=True, no_new_id=True)


def edit_shared_xobject(path):
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 5 0 R /Resources 7 0 R >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R /Resources 8 0 R >>",
        ("", b"/Ortak Do"),
        ("", b"/Ortak Do"),
        "<< /XObject 9 0 R >>",
        "<< /XObject 9 0 R >>",
        "<< /Ortak 10 0 R >>",
        (f"/Type /XObject /Subtype /Form /BBox [0 0 595 842] {FONT}", _text_stream("Ortak satir")),
    ])


def _landscape_png():
    doc = pymupdf.open()
    p = doc.new_page(width=360, height=180)
    for y in range(180):
        shade = y / 180
        p.draw_rect((0, y, 360, y + 1), color=None, fill=(0.22 + shade * 0.65, 0.55 + shade * 0.22, 0.79))
    p.draw_circle((269, 49), 22, color=None, fill=(1, 0.91, 0.62))
    for ridge, color in (
        ([(0, 137), (75, 73), (121, 112), (192, 65), (285, 130), (360, 99)], (0.29, 0.43, 0.51)),
        ([(0, 157), (94, 123), (173, 155), (282, 111), (360, 143)], (0.16, 0.34, 0.30)),
    ):
        p.draw_polyline([*ridge, (360, 180), (0, 180)], color=None, fill=color, closePath=True)
    return p.get_pixmap().tobytes("png")


def redact_textonly_art(path, with_text=True):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.draw_rect(p.rect, color=None, fill=(0.94, 0.87, 0.72))
    p.insert_image(pymupdf.Rect(95, 105, 455, 285), stream=_landscape_png())
    p.draw_circle((165, 180), 53, color=(0.58, 0.26, 0.15), width=4)
    if with_text:
        _txt(p, 185, "Yalniz metin silinecek", 22)
        _txt(p, 330, "Ikinci satir", 14)
    doc.save(path, deflate=True, no_new_id=True)


def redact_textonly_clip(path):
    doc = pymupdf.open()
    p = doc.new_page(width=A4[0], height=A4[1])
    p.insert_font(fontname="hebo")
    png = _landscape_png()
    image = 0
    for mode in (4, 5, 6, 7):
        y = 120 + (mode - 4) * 140
        image = p.insert_image(pymupdf.Rect(72, y - 60, 272, y + 40), stream=png if image == 0 else None, xref=image)
        xref = p.get_contents()[-1]
        clip = f"q BT /hebo 72 Tf {mode} Tr 72 {A4[1] - y} Td (Kip {mode}) Tj ET\n".encode()
        doc.update_stream(xref, clip + doc.xref_stream(xref) + b"\nQ")
    doc.save(path, deflate=True, no_new_id=True)


def redact_unreachable(path):
    font = "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>"
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R "
        f"/Resources << {font} /Pattern << /Desen 5 0 R >> /ExtGState << /Maske 6 0 R >> >> >>",
        ("", b"q /Pattern cs /Desen scn 72 685 120 40 re f Q\n"
             b"q /Maske gs .2 .4 .7 rg 72 585 120 40 re f Q\n"
             b"BT /F1 14 Tf 125 700 Td (Duz metin) Tj 0 -100 Td (Duz metin) Tj ET"),
        (f"/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 120 40] "
         f"/XStep 120 /YStep 40 /Matrix [1 0 0 1 72 685] /Resources << {font} >>",
         b"BT /F1 20 Tf 5 15 Td (Ada) Tj ET"),
        "<< /Type /ExtGState /SMask << /S /Alpha /G 7 0 R >> >>",
        (f"/Type /XObject /Subtype /Form /BBox [72 585 192 625] /Group << /S /Transparency /CS /DeviceGray >> "
         f"/Resources << {font} >>", b"BT /F1 20 Tf 77 600 Td (Ada) Tj ET"),
    ])


def redact_actualtext(path):
    def properties(actual, alt):
        return f"/ActualText ({actual}) /Alt ({alt}) /E ({actual}) /T ({actual})"

    def elem(page, mcid, actual, alt):
        return f"<< /Type /StructElem /S /P /P 7 0 R /Pg {page} 0 R /K {mcid} {properties(actual, alt)} >>"

    font = FONT.removeprefix("/Resources << ").removesuffix(" >>")
    inline = properties("Satir ici", "Satir ici aciklama")
    raw_pdf(path, [
        "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> /StructTreeRoot 7 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 5 0 R /StructParents 0 "
        f"/Resources << {font} /Properties << /Adli 13 0 R >> >> >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R /StructParents 1 {FONT} >>",
        ("", b"/P << /MCID 0 >> BDC BT /F1 14 Tf 72 700 Td (Kismi parca) Tj ET EMC\n"
             b"/P << /MCID 1 >> BDC BT /F1 14 Tf 72 660 Td (Ada) Tj ET EMC\n"
             + f"/Span << {inline} >> BDC BT /F1 14 Tf 72 620 Td (Satir ici) Tj ET EMC\n".encode()
             + b"/Span /Adli BDC BT /F1 14 Tf 72 580 Td (Adli ozellik) Tj ET EMC\n"
               b"/P << /MCID 2 >> BDC BT /F1 14 Tf 72 540 Td (Eslesen metin) Tj ET EMC"),
        ("", b"/P << /MCID 0 >> BDC " + _text_stream("Ada") + b" EMC"),
        "<< /Type /StructTreeRoot /K [8 0 R 9 0 R 10 0 R 11 0 R] /ParentTree 12 0 R /ParentTreeNextKey 2 >>",
        elem(3, 0, "Kismi parca", "Kismi parca"),
        elem(3, 1, "Ada", "Ada"),
        elem(3, 2, "Eslesen metin", "Farkli aciklama"),
        elem(4, 0, "Ada", "Korunan aciklama"),
        "<< /Nums [0 [8 0 R 9 0 R 10 0 R] 1 [11 0 R]] >>",
        f"<< {properties('Adli ozellik', 'Adli aciklama')} >>",
    ])


def fixtures_2d1(out):
    for make in (
        edit_basic, edit_tight, edit_link, edit_rotated, edit_ocr, edit_unreadable, edit_rtl, edit_shared_xobject,
        redact_textonly_art, redact_textonly_clip, redact_unreachable, redact_actualtext,
    ):
        make(os.path.join(out, make.__name__ + ".pdf"))
    redact_textonly_art(os.path.join(out, "redact_textonly_art_ref.pdf"), with_text=False)


def main():
    if len(sys.argv) == 1:
        fixtures = Path(__file__).resolve().parents[1] / "tests" / "fixtures"
        fixtures_2d1(fixtures)
        book(os.path.join(fixtures, "book_12.pdf"))
        return
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    j = lambda n: os.path.join(out, n)
    if "--2d1" in sys.argv:
        fixtures_2d1(out)
        return
    if "--all" not in sys.argv:  # varsayılan yalnız 2C dosyaları: eskiler yeniden yazılmaz (PyMuPDF her seferinde yeni /ID koyar)
        redact_personal(j("redact_personal.pdf"))
        redact_rotated(j("redact_rotated.pdf"))
        redact_image_text(j("redact_image_text.pdf"))
        redact_scan_ocr(j("redact_scan_ocr.pdf"))
        redact_incremental(j("redact_incremental.pdf"))
        redact_annot_field(j("redact_annot_field.pdf"))
        redact_xobject(j("redact_xobject.pdf"))
        redact_hex(j("redact_hex.pdf"))
        redact_encrypted(j("redact_personal.pdf"), j("redact_encrypted.pdf"))
        signed(j("redact_signed.pdf"), "Ad Soyad: Mehmet Demir")
        redact_100(j("redact_100.pdf"))
        return
    small(j("small.pdf"))
    report(j("report.pdf"))
    rotated(j("rotated.pdf"))
    mixed(j("mixed.pdf"))
    poster(j("poster.pdf"))
    links(j("links.pdf"))
    meta(j("meta.pdf"))
    nonembedded(j("nonembedded.pdf"))
    encrypted(j("small.pdf"), j("encrypted.pdf"))
    outline(j("outline.pdf"))
    signed(j("signed.pdf"))
    encrypted_outline(j("outline.pdf"), j("encrypted_outline.pdf"))
    corrupt(j("corrupt.pdf"))
    tagged(j("tagged.pdf"))
    annots(j("annots.pdf"))
    orphan(j("orphan.pdf"))
    leak(j("leak.pdf"))
    stale(j("stale.pdf"))
    broken_page(j("broken_page.pdf"))
    forms(j("forms.pdf"))
    forms_noap(j("forms_noap.pdf"))
    forms_js(j("forms_js.pdf"))
    forms_encrypted(j("forms.pdf"), j("forms_encrypted.pdf"))
    forms_rotated(j("forms_rotated.pdf"))
    forms_broken(j("forms_broken.pdf"))
    forms_200(j("forms_200.pdf"))
    plain_form(j("plain_form.pdf"))
    quadrants_jpg(j("quadrants.jpg"))
    shutil.copy(j("small.pdf"), j("türkçe adı ğüşiöç.pdf"))
    if "--large" in sys.argv:
        os.makedirs(j("generated"), exist_ok=True)
        scan(j("generated/scan.pdf"))
        long(j("generated/long.pdf"))


if __name__ == "__main__":
    main()
