# Flux

Conversor de archivos **de escritorio**, portable y 100 % local, escrito en Rust. No es una web:
es un programa con ventana propia (`flux.exe`) que convierte imágenes, audio, vídeo, documentos y
datos sin subir nada a ningún sitio.

- **Fácil**: arrastra archivos o carpetas, pulsa «Elegir formato», pulsa «Convertir».
- **Visual**: miniaturas de imágenes y vídeos, cada tipo con su color, y un selector de formatos
  con buscador. La pestaña *Formatos* muestra qué se puede leer y escribir y con qué motor.
- **Personalizable**: tema (Negro, Grafito, Claro), color de acento libre, tamaño de la interfaz,
  perfiles de calidad, carpeta de salida, plantilla del nombre y conversiones simultáneas.
- **Ajustes de conversión** por tipo, para todos los archivos o solo para uno: calidad, tamaño y
  modo de redimensionado, profundidad y espacio de color, transparencia, tamaño de icono, nivel de
  vectorizado a SVG; bitrate, frecuencia y canales de audio; velocidad, códec, fps, resolución y
  bitrate de vídeo; quitar metadatos.
- **Portable**: una sola carpeta, sin instalador. Los ajustes se guardan dentro de ella.
- **Seguro con tus archivos**: nunca sobrescribe nada (`foto.png`, `foto (1).png`…) y un fallo no
  deja archivos a medias.

## Qué convierte

Flux reparte cada conversión entre motores reales, igual que hace VERT:

| Motor | Se encarga de |
|---|---|
| **ffmpeg** | audio y vídeo, y GIF/WebP/APNG animados |
| **ImageMagick** | imágenes (más de 100 formatos), incluido PDF como destino |
| **pandoc** | documentos (DOCX, ODT, EPUB, HTML, Markdown, RTF, LaTeX, Typst…) |
| **Flux (Rust)** | datos (JSON, CSV, TSV, YAML, TOML), hojas de cálculo de solo lectura (XLSX, XLSM, XLS, ODS → primera hoja a CSV, JSON…) y respaldo si falta alguno de los otros |

Entre categorías también convierte lo que tiene sentido: sacar el audio de un vídeo, convertir un
vídeo en GIF/WebP animado o en una imagen, un GIF/WebP animado en vídeo, una imagen en PDF o un CSV
en una tabla de documento.

Medido con los tres motores instalados: **unas 11 600 conversiones posibles, 99,9 % correctas** en un
barrido automático (`cargo run --release -p flux-core --example sweep`). Lo que se ofrece depende
de los motores presentes y de lo que cada versión de ellos sabe hacer (por ejemplo, AVIF solo si tu
ImageMagick lo incluye); la pestaña *Ajustes → Motores* muestra qué hay.

Las imágenes de mapa de bits también se **vectorizan a SVG** (con `vtracer`, en tres niveles de
detalle).

### Lo que no hace

- **Documento → PDF**: pandoc necesita LaTeX o Typst para generar PDF y Flux no los incluye.
- **PDF → imagen**: ImageMagick necesita Ghostscript, que no se incluye.
- **PDF → otros documentos**: se extrae el texto (sin OCR, sin maquetación, sin imágenes). Sale a TXT, MD y HTML sin programas extra, y a DOCX, ODT, EPUB… si hay pandoc. Un PDF escaneado, que es solo una imagen, da error.
- MIDI → audio (necesita un banco de sonidos), formatos muy específicos como ANI o DICOM, y
  cambio de idioma de la interfaz (solo está en español).
- Formatos DRM o propietarios cerrados, y conversiones que no tienen sentido (imagen → audio).

## Usar la app

La ventana tiene cuatro pestañas: **Convertir**, **Formatos**, **Ajustes** y **Acerca de**.

1. Abre `flux.exe`.
2. Suelta archivos, carpetas o ZIP en la ventana (o «Elegir archivos…»). Un ZIP se abre y se
   añaden sus archivos (se ignoran los ocultos y `__MACOSX`). También funciona «Abrir con…» y
   `flux.exe archivo1 archivo2`.
3. En cada archivo, pulsa **Elegir formato**. Con la casilla «Aplicar también a los demás del
   mismo tipo» marcada, vale para todos los de esa categoría. **Poner todos en…** elige el mismo
   formato para toda la lista.
4. Si quieres, pulsa **Ajustes** en un archivo para cambiar calidad, tamaño, códecs…, solo para él
   o para todos.
5. Pulsa **Convertir** (uno) o **Convertir todo**. **Detener todo** cancela lo que está en marcha.
6. **Descargar todo (.zip)** reúne los convertidos en un solo ZIP; **Limpiar** quita de la lista
   los terminados, los fallidos o todos.

Cada tarjeta terminada muestra el tiempo y el motor usado. Si un motor falla, Flux prueba el
siguiente compatible. En *Ajustes → Conversión* puedes elegir un formato de destino por defecto
para cada tipo y activar o no la detección del tipo por contenido; en *Ajustes → Salida*, la
plantilla del nombre con `%name%`, `%extension%`, `%date%`, `%time%`, `%datetime%` y `%unix%`.

Flux recuerda el último formato elegido para cada tipo de origen.

También hay una versión de terminal:

```bash
flux-cli tools                              # qué motores se han encontrado
flux-cli formats --from mp4                 # a qué se puede convertir un MP4
flux-cli convert clip.mp4 --to mp3
flux-cli convert *.png --to webp --quality 80 --out-dir salida/
```

## Conseguir el .exe de Windows (con GitHub, sin instalar nada)

1. Crea un repositorio en GitHub y sube todo el contenido de esta carpeta, **incluida `.github`**.
2. Abre la pestaña **Actions**. El workflow *Compilar Flux (Windows portable)* arranca solo con
   cada `push` a `main` (o a mano con *Run workflow*).
3. Cuando termine (unos 10–20 minutos la primera vez), entra en la ejecución y descarga
   **Flux-Windows-portable** desde *Artifacts*.
4. Descomprime el zip donde quieras y abre `flux.exe`.

Para un enlace de descarga fijo, sube una etiqueta y el zip aparecerá en *Releases*:

```bash
git tag v0.1.0
git push origin v0.1.0
```

El workflow compila Flux, descarga ffmpeg, pandoc e ImageMagick, los coloca en `tools/` y,
**antes de crear el zip, convierte archivos reales con esos motores**. Si alguna conversión de la
prueba falla, el flujo se detiene y no se publica nada roto.

Contenido del zip:

```
Flux/
  flux.exe          la app
  flux-cli.exe      la versión de terminal
  saves/             mientras exista esta carpeta, los ajustes se guardan en saves/settings.json
  tools/             ffmpeg.exe, pandoc.exe y imagemagick/ (no hace falta instalar nada)
  licencias/         licencias de los programas incluidos
```

## Compilar en tu equipo

Necesitas [Rust](https://rustup.rs). En Linux, además, estas librerías de desarrollo
(Debian/Ubuntu): `libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev libgl1-mesa-dev libegl1-mesa-dev`.

```bash
cargo build --release
# target/release/flux       (app)
# target/release/flux-cli   (terminal)
```

Sin la carpeta `tools/`, Flux usa los programas que encuentre en el `PATH` y, si no hay ninguno,
su motor nativo (imágenes habituales, WAV/FLAC, Markdown/HTML/TXT y datos). Puedes indicar otra
carpeta en *Ajustes → Motores*.

En Windows el `.exe` lleva el runtime de C incluido. En macOS puede que debas permitir la app la
primera vez (Ajustes del Sistema → Privacidad y seguridad).

## Estructura

| Crate | Qué hace |
|---|---|
| `flux-core` | Catálogo de formatos, reparto entre motores (con cancelación y respaldo) y motor nativo |
| `flux-app` | App de escritorio (`egui`), binario `flux` |
| `flux-cli` | Versión de terminal, binario `flux-cli` |

`tools/gen_catalog.py` regenera `catalog.rs` (qué motor lee y escribe cada formato).

## Desarrollo

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run --release -p flux-core --example sweep   # barrido de todas las conversiones
```

## Licencia

AGPL-3.0-or-later. Los programas de `tools/` mantienen sus propias licencias (ver `licencias/`).
