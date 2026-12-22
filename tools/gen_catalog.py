#!/usr/bin/env python3
"""Genera crates/flux-core/src/catalog.rs a partir de las listas de formatos del zip adjunto."""
import re, sys

SRC = sys.argv[1]  # .../VERT-main/src/lib/converters
OUT = sys.argv[2]

N, F, M, P = 1, 2, 4, 8  # Native, Ffmpeg, Magick, Pandoc


def read(p):
    return open(f"{SRC}/{p}", encoding="utf-8").read()


def parse_infos(text):
    """new FormatInfo("ext", from, to ...) -> [(ext, from, to)] ignorando líneas comentadas."""
    out = []
    for line in text.splitlines():
        if line.strip().startswith("//"):
            continue
        m = re.search(r'new FormatInfo\("([a-z0-9]+)",\s*(true|false),\s*(true|false)', line)
        if m:
            out.append((m.group(1), m.group(2) == "true", m.group(3) == "true"))
    return out


entries = {}  # ext -> dict(cat, common, r, w)


def add(ext, cat, r=0, w=0, common=False):
    e = entries.setdefault(ext, dict(cat=cat, common=False, r=0, w=0))
    if e["cat"] != cat:
        raise SystemExit(f"colisión de categoría en {ext}: {e['cat']} vs {cat}")
    e["r"] |= r
    e["w"] |= w
    e["common"] = e["common"] or common


# ---------------------------------------------------------------- Imágenes
ALIAS_IMG = {"jpeg", "jpe", "jfif", "tif", "pnm", "pjpeg", "icon", "gif87", "heif"}
# Formatos «crudos»/pseudoformatos de ImageMagick que no son archivos que un usuario convierta.
PSEUDO = set("""a b g o r bgr bgra bgro rgb rgba rgbo gray graya cmyk cmyka ycbcr ycbcra yuv uyvy map mono
json yaml info ftxt strimg txt uil isobrl isobrl6 ubrl ubrl6 brf cip sixel six dxt1 dxt5 vda vst
pdf pdfa epdf ps ps2 ps3 eps2 eps3 epsf epsi ept ept2 ept3 epi pcl pal palm picon otb cal cals fax g3 g4 group4
png00 png8 png24 png32 png48 png64 bmp2 bmp3 tiff64 mtv hrz ipl vicar viff xv sun rgf""".split())

magick_main = read("magick/magick.svelte.ts")
block = magick_main[magick_main.index("supportedFormats"):]
block = block[: block.index("]);")]
img = parse_infos(block) + parse_infos(read("magick/magick-automated.ts"))
for ext, r, w in img:
    if ext in ALIAS_IMG or ext in PSEUDO:
        continue
    add(ext, "Image", M if r else 0, M if w else 0)

# Imágenes que ImageMagick lee/escribe pero la lista del original omite o marca distinto:
for ext in ("pbm", "pgm", "ppm", "pfm"):
    add(ext, "Image", M, M)

# El motor nativo de Rust (sin dependencias externas).
for ext in ("png", "jpg", "webp", "gif", "bmp", "tiff", "ico", "qoi", "tga", "ppm"):
    add(ext, "Image", N, N)
# jpg/tiff aparecen como jpeg/tif en la lista original: los dos son el mismo formato.
for ext in ("jpg", "tiff"):
    add(ext, "Image", M, M)
# ffmpeg lee y escribe imágenes animadas.
for ext in ("gif", "apng", "webp"):
    add(ext, "Image", F, F)
add("apng", "Image", F | M, F)  # ImageMagick solo lee APNG
# ffmpeg saca fotogramas sueltos de un vídeo.
for ext in ("png", "jpg", "bmp", "tiff"):
    add(ext, "Image", F, F)

# SVG: se lee con ImageMagick; se escribe vectorizando (vtracer) con el motor nativo.
entries["svg"]["w"] = N

for ext in "png jpg webp gif bmp tiff ico avif heic svg jxl psd".split():
    if ext in entries:
        entries[ext]["common"] = True

# ---------------------------------------------------------------- Audio
ALIAS_AUDIO = {"aif", "oga"}
for ext, r, w in parse_infos(read("ffmpeg/audio/ffmpeg.audio.svelte.ts")):
    if ext in ALIAS_AUDIO:
        continue
    if ext == "qoa":
        w = False  # ffmpeg decodifica QOA pero no tiene codificador ni muxer
    add(ext, "Audio", F if r else 0, F if w else 0)
for ext, r, w in (("wav", 1, 1), ("flac", 1, 1), ("mp3", 1, 0), ("ogg", 1, 0), ("m4a", 1, 0), ("aac", 1, 0)):
    add(ext, "Audio", N if r else 0, N if w else 0)
for ext in "mp3 wav flac ogg opus aac m4a wma aiff".split():
    entries[ext]["common"] = True

# ---------------------------------------------------------------- Vídeo
vertd = read("vertd/vertd.svelte.ts")
video = re.search(r'export const videoFormats: string\[\] = \[(.*?)\];', vertd, re.S).group(1)
video = re.findall(r'"([a-z0-9]+)"', video)
# Contenedores que ffmpeg lee pero que exigen resoluciones/flujos muy concretos (GXF solo PAL/NTSC, AMV 2 flujos a 22 kHz).
EXTRA_NO_ENCODE = {"gxf", "amv"}
cant_encode = re.findall(r'"([a-z0-9]+)"', re.search(r"const cantEncode: string\[\] = \[(.*?)\];", vertd).group(1))
for ext in video:
    if ext in ("gif", "apng", "webp", "mpeg"):  # mpeg es alias de mpg
        continue
    add(ext, "Video", F, 0 if ext in cant_encode or ext in EXTRA_NO_ENCODE else F)
for ext in "mp4 mkv webm avi mov wmv flv mpg m4v 3gp".split():
    entries[ext]["common"] = True

# ---------------------------------------------------------------- Documentos
# (ext, lectura, escritura) tal como las declara la lista de pandoc del original.
for ext, r, w in parse_infos(read("pandoc/pandoc.svelte.ts")):
    if ext in ("json", "csv", "tsv"):
        continue  # son datos: los gestiona el motor nativo
    add(ext, "Document", P if r else 0, P if w else 0)
add("md", "Document", N, N)
add("html", "Document", N, N)
add("txt", "Document", N | P, N | P)
add("pdf", "Document", N | P, M)  # se lee como texto (sin OCR); se escribe desde imágenes
for ext in "pdf docx md html txt epub odt rtf tex".split():
    entries[ext]["common"] = True

# ---------------------------------------------------------------- Datos
for ext in ("json", "csv", "tsv", "yaml", "toml"):
    add(ext, "Data", N, N, common=True)
# Hojas de cálculo: solo lectura (primera hoja).
for ext in ("xlsx", "xlsm", "xls", "ods"):
    add(ext, "Data", N, 0, common=ext in ("xlsx", "xls"))
add("csv", "Data", P, 0)
add("tsv", "Data", P, 0)

# ---------------------------------------------------------------- Salida
CAT_ORDER = {"Image": 0, "Audio": 1, "Video": 2, "Document": 3, "Data": 4}


def mask(v):
    names = [n for n, b in (("N", N), ("F", F), ("M", M), ("P", P)) if v & b]
    return " | ".join(names) if names else "0"


rows = sorted(entries.items(), key=lambda kv: (CAT_ORDER[kv[1]["cat"]], not kv[1]["common"], kv[0]))
with open(OUT, "w", encoding="utf-8") as f:
    f.write("// ARCHIVO GENERADO por tools/gen_catalog.py. No editar a mano.\n")
    f.write("// Motores: N = nativo (Rust), F = ffmpeg, M = ImageMagick, P = pandoc.\n\n")
    f.write("use crate::format::{Category::*, Def, F, M, N, P};\n\n")
    f.write("pub(crate) static CATALOG: &[Def] = &[\n")
    for ext, e in rows:
        f.write(
            f'    Def {{ ext: "{ext}", cat: {e["cat"]}, common: {str(e["common"]).lower()}, '
            f'read: {mask(e["r"])}, write: {mask(e["w"])} }},\n'
        )
    f.write("];\n")

from collections import Counter

c = Counter(e["cat"] for e in entries.values())
print(len(entries), "formatos:", dict(c))
