use clap::{Parser, Subcommand};
use forja_core::{convert, Category, Format, Options};
use std::{path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(
    name = "forja-cli",
    version,
    about = "Conversor de archivos local (Forja)"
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
        /// Formato de salida (png, jpg, wav, json...)
        #[arg(short, long)]
        to: String,
        /// Directorio de salida (por defecto, junto al original)
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
        /// Calidad 1-100 para formatos con pérdida (JPEG)
        #[arg(short, long, default_value_t = 85)]
        quality: u8,
        /// Sobrescribir archivos de salida que ya existan
        #[arg(long)]
        overwrite: bool,
    },
    /// Lista los formatos soportados y sus conversiones posibles
    Formats,
}

fn main() -> ExitCode {
    match Cli::parse().cmd {
        Cmd::Formats => {
            for cat in [
                Category::Image,
                Category::Audio,
                Category::Document,
                Category::Data,
            ] {
                println!("{}:", cat.label());
                for f in Format::all().iter().filter(|f| f.category() == cat) {
                    let targets: Vec<_> = f.targets().iter().map(|t| t.extension()).collect();
                    let targets = if targets.is_empty() {
                        "(solo lectura)".to_string()
                    } else {
                        targets.join(", ")
                    };
                    println!("  {:<9} → {}", f.extension(), targets);
                }
            }
            ExitCode::SUCCESS
        }
        Cmd::Convert {
            files,
            to,
            out_dir,
            quality,
            overwrite,
        } => {
            let Some(target) = Format::from_extension(&to) else {
                eprintln!("error: formato de salida desconocido: {to}");
                return ExitCode::FAILURE;
            };
            let opts = Options { quality };
            let mut failed = 0;
            for path in &files {
                match run_one(path, target, out_dir.as_deref(), &opts, overwrite) {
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
    path: &std::path::Path,
    target: Format,
    out_dir: Option<&std::path::Path>,
    opts: &Options,
    overwrite: bool,
) -> Result<PathBuf, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let from = Format::detect(name, &data).ok_or("no se pudo detectar el formato de entrada")?;
    let out = convert(&data, from, target, opts).map_err(|e| e.to_string())?;

    let dir = out_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| path.parent().map(PathBuf::from).unwrap_or_default());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("salida");
    let dest = dir.join(format!("{stem}.{}", target.extension()));
    if dest == path {
        return Err("el archivo de salida sobrescribiría el original".into());
    }
    if dest.exists() && !overwrite {
        return Err(format!(
            "{} ya existe (usa --overwrite para reemplazarlo)",
            dest.display()
        ));
    }
    std::fs::write(&dest, out).map_err(|e| e.to_string())?;
    Ok(dest)
}
