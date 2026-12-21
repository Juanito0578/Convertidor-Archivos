//! Barrido de comprobación: crea un archivo de ejemplo de cada formato posible y prueba TODAS las
//! conversiones que la app ofrecería con las herramientas instaladas en esta máquina.
//!
//!     cargo run --release -p forja-core --example sweep
//!
//! Imprime cuántas salen bien y agrupa los fallos por motivo.

use forja_core::{convert_file, engine_for, targets, Category, Engine, Format, Options, Tools};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

fn main() {
    let tools = Tools::discover();
    println!(
        "Motores: ffmpeg={} imagemagick={} pandoc={}",
        tools.ffmpeg.is_some(),
        tools.magick.is_some(),
        tools.pandoc.is_some()
    );
    let root = std::env::temp_dir().join(format!("forja-sweep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let opts = Options {
        anim_width: 64,
        ..Options::default()
    };
    let f = |e: &str| Format::from_extension(e).unwrap();

    // Archivos base, uno por categoría.
    let base_png = root.join("base.png");
    {
        let img = image::RgbaImage::from_fn(64, 48, |x, y| {
            image::Rgba([x as u8 * 4, y as u8 * 5, 120, 255])
        });
        img.save(&base_png).unwrap();
    }
    let base_mkv = root.join("base.mkv");
    let base_wav = root.join("base.wav");
    if let Some(ff) = &tools.ffmpeg {
        let run = |args: &[&str]| {
            let ok = std::process::Command::new(ff)
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "ffmpeg no pudo crear el archivo base");
        };
        run(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=64x48:rate=8:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "ffv1",
            "-c:a",
            "flac",
            "-shortest",
            base_mkv.to_str().unwrap(),
        ]);
        run(&[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            base_wav.to_str().unwrap(),
        ]);
    }
    let base_md = root.join("base.md");
    std::fs::write(
        &base_md,
        "# Título\n\nTexto con **negrita**.\n\n- uno\n- dos\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
    )
    .unwrap();
    let base_json = root.join("base.json");
    std::fs::write(&base_json, r#"[{"a":1,"b":"x"},{"a":2,"b":"y"}]"#).unwrap();

    let base_for = |cat: Category| -> (PathBuf, Format) {
        match cat {
            Category::Image => (base_png.clone(), f("png")),
            Category::Audio => (base_wav.clone(), f("wav")),
            Category::Video => (base_mkv.clone(), f("mkv")),
            Category::Document => (base_md.clone(), f("md")),
            Category::Data => (base_json.clone(), f("json")),
        }
    };

    // pandoc no escribe RTF según el catálogo, pero sí puede leerlo: se crea una semilla aparte.
    let rtf_seed = root.join("seed_rtf.rtf");
    if let Some(p) = &tools.pandoc {
        let _ = std::process::Command::new(p)
            .args(["-f", "markdown", "-t", "rtf", "-s", "-o"])
            .arg(&rtf_seed)
            .arg(&base_md)
            .status();
    }

    // 1) Semillas: un archivo de cada formato que se pueda crear a partir de la base.
    let mut seeds: Vec<(Format, PathBuf)> = Vec::new();
    let mut no_seed: BTreeMap<Category, Vec<&str>> = BTreeMap::new();
    for fm in Format::all() {
        let (base, base_fmt) = base_for(fm.category());
        if fm == base_fmt {
            seeds.push((fm, base));
            continue;
        }
        let dst = root.join(format!("seed_{}.{}", fm.ext(), fm.out_ext()));
        if base.exists() && convert_file(&tools, &base, base_fmt, fm, &opts, &dst).is_ok() {
            seeds.push((fm, dst));
        } else {
            no_seed.entry(fm.category()).or_default().push(fm.ext());
        }
    }
    if rtf_seed.exists() {
        seeds.push((f("rtf"), rtf_seed.clone()));
        if let Some(v) = no_seed.get_mut(&Category::Document) {
            v.retain(|e| *e != "rtf");
        }
    }
    println!(
        "\nSemillas creadas: {} de {} formatos",
        seeds.len(),
        Format::all().count()
    );
    for (cat, v) in &no_seed {
        println!("  sin semilla ({}): {}", cat.label(), v.join(" "));
    }

    // 2) Todas las conversiones ofrecidas desde cada semilla.
    let stats: Mutex<BTreeMap<Category, (u32, u32)>> = Mutex::new(BTreeMap::new());
    let failures: Mutex<BTreeMap<String, Vec<String>>> = Mutex::new(BTreeMap::new());
    let by_engine: Mutex<BTreeMap<&'static str, (u32, u32)>> = Mutex::new(BTreeMap::new());
    let queue = Mutex::new(seeds.clone());
    let out_dir = root.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    std::thread::scope(|s| {
        for t in 0..8 {
            let (tools, opts, queue, stats, failures, by_engine, out_dir) = (
                &tools, &opts, &queue, &stats, &failures, &by_engine, &out_dir,
            );
            s.spawn(move || loop {
                let Some((from, src)) = queue.lock().unwrap().pop() else {
                    break;
                };
                for to in targets(tools, from) {
                    let engine = engine_for(tools, from, to).unwrap();
                    let dst = out_dir.join(format!(
                        "t{t}_{}_to_{}.{}",
                        from.ext(),
                        to.ext(),
                        to.out_ext()
                    ));
                    let r = convert_file(tools, &src, from, to, opts, &dst);
                    let ok = r.is_ok()
                        && std::fs::metadata(&dst)
                            .map(|m| m.len() > 0)
                            .unwrap_or(false);
                    let _ = std::fs::remove_file(&dst);
                    let mut st = stats.lock().unwrap();
                    let e = st.entry(from.category()).or_default();
                    e.0 += 1;
                    let mut be = by_engine.lock().unwrap();
                    let b = be.entry(engine.label()).or_default();
                    b.0 += 1;
                    if ok {
                        e.1 += 1;
                        b.1 += 1;
                    } else {
                        let msg = match r {
                            Err(e) => e.to_string(),
                            Ok(()) => "archivo vacío".into(),
                        };
                        // Clave corta para agrupar: motor + primera frase del error.
                        // Se quitan rutas y direcciones de memoria para poder agrupar.
                        let msg: String = msg
                            .split_whitespace()
                            .filter(|w| !w.starts_with("0x") && !w.contains("forja-sweep"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let key = format!(
                            "[{} → {}] {}",
                            engine.label(),
                            to.ext(),
                            msg.chars().take(130).collect::<String>()
                        );
                        failures
                            .lock()
                            .unwrap()
                            .entry(key)
                            .or_default()
                            .push(format!("{}→{}", from.ext(), to.ext()));
                    }
                }
            });
        }
    });

    println!("\n== Resultado por categoría de origen (conversiones ofrecidas / correctas)");
    let (mut tot, mut good) = (0, 0);
    for (cat, (n, ok)) in stats.lock().unwrap().iter() {
        println!(
            "  {:<10} {:>6} / {:>6}  ({:.1}%)",
            cat.label(),
            n,
            ok,
            *ok as f64 * 100.0 / *n as f64
        );
        tot += n;
        good += ok;
    }
    println!(
        "  {:<10} {:>6} / {:>6}  ({:.1}%)",
        "TOTAL",
        tot,
        good,
        good as f64 * 100.0 / tot as f64
    );

    println!("\n== Por motor");
    for (e, (n, ok)) in by_engine.lock().unwrap().iter() {
        println!("  {:<12} {:>6} / {:>6}", e, n, ok);
    }

    let fails = failures.lock().unwrap();
    println!("\n== Fallos agrupados por motivo ({} motivos)", fails.len());
    let mut v: Vec<_> = fails.iter().collect();
    v.sort_by_key(|(_, l)| std::cmp::Reverse(l.len()));
    for (reason, list) in v.iter().take(40) {
        let sample: Vec<_> = list.iter().take(8).cloned().collect();
        println!(
            "  {:>4}x {}\n        ej: {}",
            list.len(),
            reason,
            sample.join(", ")
        );
    }
    let _ = Engine::Native;
    let _ = std::fs::remove_dir_all(&root);
}
