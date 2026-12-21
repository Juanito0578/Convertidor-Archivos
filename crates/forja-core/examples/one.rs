// Ayuda de depuración: convierte un archivo e imprime el resultado completo.
//   cargo run -p forja-core --example one -- entrada.ext salida_ext
use forja_core::{convert_file, engine_for, Format, Options, Tools};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let tools = Tools::discover();
    let src = std::path::Path::new(&a[1]);
    let from = Format::detect(&a[1], &[]).expect("formato de origen");
    let to = Format::from_extension(&a[2]).expect("formato de destino");
    println!("motor: {:?}", engine_for(&tools, from, to));
    let dst = std::env::temp_dir().join(format!("one_out.{}", to.out_ext()));
    let _ = std::fs::remove_file(&dst);
    println!(
        "{:?}",
        convert_file(&tools, src, from, to, &Options::default(), &dst)
    );
}
