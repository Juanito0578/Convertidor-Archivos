//! Logo de Flux: un rayo oscuro sobre un cuadrado redondeado con degradado naranja.
//! Se dibuja por código (sin archivos de imagen) con suavizado por sobremuestreo.

/// Contorno del rayo en un cuadro de 100 × 100.
const BOLT: [(f32, f32); 7] = [
    (64.0, 5.0),
    (22.0, 55.0),
    (45.0, 55.0),
    (36.0, 95.0),
    (80.0, 38.0),
    (56.0, 38.0),
    (70.0, 5.0),
];

fn inside_bolt(x: f32, y: f32) -> bool {
    let mut inside = false;
    for (i, &(xi, yi)) in BOLT.iter().enumerate() {
        let (xj, yj) = BOLT[(i + BOLT.len() - 1) % BOLT.len()];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
    }
    inside
}

/// ¿Cae el punto (0..100) dentro del cuadrado de esquinas redondeadas?
fn inside_tile(x: f32, y: f32) -> bool {
    const R: f32 = 22.0;
    let cx = x.clamp(R, 100.0 - R);
    let cy = y.clamp(R, 100.0 - R);
    (x - cx).powi(2) + (y - cy).powi(2) <= R * R
}

/// Imagen RGBA de `size` × `size` píxeles.
pub fn rgba(size: usize) -> Vec<u8> {
    const SS: usize = 3; // sobremuestreo por lado
    let mut out = vec![0u8; size * size * 4];
    for py in 0..size {
        for px in 0..size {
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / size as f32 * 100.0;
                    let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / size as f32 * 100.0;
                    if !inside_tile(x, y) {
                        continue;
                    }
                    // Degradado diagonal de naranja claro a naranja intenso.
                    let t = ((x + y) / 200.0).clamp(0.0, 1.0);
                    let (cr, cg, cb) = if inside_bolt(x, y) {
                        (12.0, 12.0, 14.0)
                    } else {
                        (255.0, 168.0 - 78.0 * t, 46.0 - 46.0 * t)
                    };
                    r += cr;
                    g += cg;
                    b += cb;
                    a += 1.0;
                }
            }
            if a > 0.0 {
                let i = (py * size + px) * 4;
                out[i] = (r / a) as u8;
                out[i + 1] = (g / a) as u8;
                out[i + 2] = (b / a) as u8;
                out[i + 3] = (a / (SS * SS) as f32 * 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_has_rounded_transparent_corners_and_dark_bolt() {
        let s = 128;
        let img = rgba(s);
        let px = |x: usize, y: usize| &img[(y * s + x) * 4..(y * s + x) * 4 + 4];
        assert_eq!(px(0, 0)[3], 0, "la esquina es transparente");
        let bg = px(110, 20);
        assert!(bg[3] == 255 && bg[0] > 200, "el fondo es naranja: {bg:?}");
        let bolt = px(s * 45 / 100, s * 50 / 100); // dentro del rayo
        assert!(
            bolt[0] < 40 && bolt[3] == 255,
            "el rayo es oscuro: {bolt:?}"
        );
    }

    /// Exporta el logo a PNG: `FLUX_LOGO_OUT=logo.png cargo test -p flux-app export_logo -- --ignored`.
    #[test]
    #[ignore]
    fn export_logo_png() {
        let out = std::env::var("FLUX_LOGO_OUT").expect("indica FLUX_LOGO_OUT");
        image::RgbaImage::from_raw(512, 512, rgba(512))
            .unwrap()
            .save(out)
            .unwrap();
    }
}
