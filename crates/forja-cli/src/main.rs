use clap::{Parser, Subcommand};
use forja_core::{convert_file, engine_for, targets, Category, Engine, Format, Options, Tools};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "forja-cli",
    version,
    about = "Forja en la terminal: conversor de archivos local"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Convierte uno o varios archivos
    Convert {
        /// Archivos de entrada
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Formato de salida (png, mp3, mp4, docx, json…)
        #[arg(short, long)]
        to: String,
        /// Carpeta de salida (por defecto, junto al original)
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
        /// Calidad 1-100 de imágenes con pérdida
        #[arg(short, long, default_value_t = 85)]
        quality: u8,
        /// Bitrate de audio con pérdida (kbps)
        #[arg(long, default_value_t = 192)]
        audio_kbps: u32,
        /// Calidad de vídeo: 0 (mejor) a 51 (peor)
        #[arg(long, default_value_t = 23)]
        video_crf: u8,
        /// Reemplazar archivos de salida que ya existan
        #[arg(long)]
        overwrite: bool,
    },
    /// Lista los formatos y a qué se puede convertir cada uno
    Formats {
        /// Mostrar solo las conversiones desde este formato
        #[arg(long)]
        from: Option<String>,
    },
    /// Muestra qué motores (ffmpeg, ImageMagick, pandoc) se han encontrado
    Tools,
}

fn main() -> ExitCode {
    let tools = Tools::discover();
    match Cli::parse().cmd {
        Cmd::Tools => {
            for (e, p) in [
                (Engine::Ffmpeg, &tools.ffmpeg),
                (Engine::Magick, &tools.magick),
                (Engine::Pandoc, &tools.pandoc),
            ] {
                match p {
                    Some(p) => println!("{:<12} {}", e.label(), p.display()),
                    None => println!("{:<12} no encontrado", e.label()),
                }
            }
            println!("{:<12} incluido", Engine::Native.label());
            ExitCode::SUCCESS
        }
        Cmd::Formats { from } => {
            if let Some(ext) = from {
                let Some(f) = Format::from_extension(&ext) else {
                    eprintln!("error: formato desconocido: {ext}");
                    return ExitCode::FAILURE;
                };
                let list: Vec<String> = targets(&tools, f)
                    .iter()
                    .map(|t| t.ext().to_string())
                    .collect();
                println!(
                    "{f} → {}",
                    if list.is_empty() {
                        "(nada con los motores disponibles)".into()
                    } else {
                        list.join(", ")
                    }
                );
                return ExitCode::SUCCESS;
            }
            for cat in Category::ALL {
                let list: Vec<&str> = Format::by_category(cat)
                    .filter(|f| !targets(&tools, *f).is_empty())
                    .map(|f| f.ext())
                    .collect();
                println!("{} ({}):\n  {}\n", cat.label(), list.len(), list.join(" "));
            }
            ExitCode::SUCCESS
        }
        Cmd::Convert {
            files,
            to,
            out_dir,
            quality,
            audio_kbps,
            video_crf,
            overwrite,
        } => {
            let Some(target) = Format::from_extension(&to) else {
                eprintln!("error: formato de salida desconocido: {to}");
                return ExitCode::FAILURE;
            };
            let opts = Options {
                quality,
                audio_kbps,
                video_crf,
                ..Options::default()
            };
            let mut failed = 0;
            for path in &files {
                match run_one(&tools, path, target, out_dir.as_deref(), &opts, overwrite) {
                    Ok(out) => println!("{} → {}", path.display(), out.display()),
                    Err(e) => {
                        eprintln!("error en {}: {e}", path.display());
                        failed += 1;
                    }
                }
            }
            if failed == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn run_one(
    tools: &Tools,
    path: &Path,
    to: Format,
    out_dir: Option<&Path>,
    opts: &Options,
    overwrite: bool,
) -> Result<PathBuf, String> {
    let mut head = vec![0u8; 64];
    let n = std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .map_err(|e| format!("no se pudo leer: {e}"))?;
    head.truncate(n);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let from = Format::detect(name, &head).ok_or("no se pudo detectar el formato de entrada")?;
    if engine_for(tools, from, to).is_none() {
        let list: Vec<String> = targets(tools, from)
            .iter()
            .map(|t| t.ext().to_string())
            .collect();
        return Err(format!(
            "no se puede convertir {from} a {to}. Desde {from} se puede a: {}",
            if list.is_empty() {
                "(nada; faltan motores, mira `forja-cli tools`)".into()
            } else {
                list.join(", ")
            }
        ));
    }

    let dir = out_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| path.parent().map(Path::to_path_buf).unwrap_or_default());
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("salida");
    let dest = dir.join(format!("{stem}.{}", to.out_ext()));
    if dest == path {
        return Err("el archivo de salida sobrescribiría el original".into());
    }
    if dest.exists() && !overwrite {
        return Err(format!(
            "{} ya existe (usa --overwrite para reemplazarlo)",
            dest.display()
        ));
    }
    if dest.exists() {
        // Convierte a un nombre libre y reemplaza al terminar, para no perder el original si falla.
        let tmp = dir.join(format!(".{stem}.forja-overwrite.{}", to.out_ext()));
        convert_file(tools, path, from, to, opts, &tmp).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    } else {
        convert_file(tools, path, from, to, opts, &dest).map_err(|e| e.to_string())?;
    }
    Ok(dest)
}
