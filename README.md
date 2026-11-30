# Forja

Conversor de archivos de escritorio, portable y 100 % local, escrito en Rust.
Un único ejecutable, sin instalador, sin internet y sin programas externos
(ni ffmpeg, ni ImageMagick, ni pandoc). Tema negro y naranja.

## Formatos

| Tipo | Entrada | Salida |
|---|---|---|
| Imagen | PNG, JPG, WebP, GIF, BMP, TIFF, ICO, QOI, TGA, PNM | los mismos |
| Audio | WAV, FLAC, MP3, OGG (Vorbis), M4A/AAC | WAV, FLAC |
| Documento | Markdown, HTML, TXT | Markdown→HTML/TXT, HTML→TXT, TXT→HTML/MD |
| Datos | JSON, CSV, YAML, TOML | cualquiera entre ellos |

Notas: GIF y TIFF usan un solo fotograma; ICO se reduce a 256×256 como máximo; JPEG no admite
transparencia; CSV→JSON infiere números y booleanos; TOML exige un objeto en la raíz y no admite `null`.

No incluye todavía: vídeo, codificación a MP3/OGG/AAC, DOCX/PDF/EPUB ni imágenes HEIC/AVIF/SVG.

## Usar la app

Abre `forja` (o `forja.exe`), arrastra archivos a la ventana o pulsa **Elegir archivos…**,
elige el formato de salida y pulsa **Convertir**. Por defecto el resultado se guarda junto al
original sin pisar nada (`foto.png`, `foto (1).png`…); puedes elegir otra carpeta abajo.
También acepta archivos como argumentos: `forja foto.jpg musica.mp3`.

Además hay una versión de terminal, `forja-cli`:

```bash
forja-cli formats
forja-cli convert foto.png --to jpg --quality 80
forja-cli convert *.mp3 --to flac --out-dir salida/
```

## Compilar con GitHub (sin instalar nada)

1. Crea un repositorio en GitHub y sube este proyecto (la carpeta `.github` debe ir incluida).
2. Abre la pestaña **Actions**. El workflow **Compilar Forja** se lanza solo con cada `push`
   (o a mano con *Run workflow*) y compila para Windows, Linux y macOS (Apple Silicon e Intel).
3. Cuando termine, entra en la ejecución y descarga los ejecutables desde **Artifacts**.
4. Para publicar una versión descargable, crea una etiqueta y súbela:

   ```bash
   git tag v0.1.0
   git push origin v0.1.0
   ```

   Los ejecutables aparecerán en **Releases**.

## Compilar en tu equipo

Necesitas [Rust](https://rustup.rs). En Linux, además, estas librerías de desarrollo
(Debian/Ubuntu): `libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev libgl1-mesa-dev libegl1-mesa-dev`.

```bash
cargo build --release
# target/release/forja       (app)
# target/release/forja-cli   (terminal)
```

Notas de portabilidad: en Windows el `.exe` lleva el runtime de C incluido; en macOS puede que
tengas que permitir la app la primera vez (Ajustes → Privacidad y seguridad); en Linux hace falta
un entorno gráfico con OpenGL y las librerías habituales de X11 o Wayland.

## Estructura

| Crate | Qué hace |
|---|---|
| `forja-core` | Motor de conversión (librería, sin E/S de red) |
| `forja-app` | App de escritorio (`egui`), binario `forja` |
| `forja-cli` | Versión de terminal, binario `forja-cli` |

## Desarrollo

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

## Licencia

AGPL-3.0-or-later.
