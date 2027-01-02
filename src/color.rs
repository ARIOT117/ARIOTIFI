// Contraste y acento.

fn rgb(hex: &str) -> Option<[f64; 3]> {
    let h = hex.strip_prefix('#').unwrap_or(hex);
    if !matches!(h.len(), 3 | 6) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let step = h.len() / 3;
    Some(std::array::from_fn(|i| {
        let v = u8::from_str_radix(&h[i * step..(i + 1) * step], 16).unwrap_or(0);
        f64::from(if step == 1 { v * 17 } else { v })
    }))
}

fn to_hex(c: [f64; 3]) -> String {
    let [r, g, b] = c.map(|v| v.round().clamp(0.0, 255.0) as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn to_hsl(c: [f64; 3]) -> (f64, f64, f64) {
    let [r, g, b] = c.map(|v| v / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d + 6.0) % 6.0
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> [f64; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|v| (v + m) * 255.0)
}

fn luminance(c: [f64; 3]) -> f64 {
    let [r, g, b] = c.map(|v| {
        let c = v / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ratio(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Devuelve 1.0 (sin contraste) si algún color no es hex.
pub fn contrast(a: &str, b: &str) -> f64 {
    match (rgb(a), rgb(b)) {
        (Some(a), Some(b)) => ratio(a, b),
        _ => 1.0,
    }
}

fn near_black_or_white(c: [f64; 3]) -> bool {
    let l = to_hsl(c).2;
    !(0.08..=0.95).contains(&l)
}

/// Acento de la portada con contraste de 4.5 o más sobre la superficie.
pub fn accessible_accent(hex: &str, surface: &str) -> Option<String> {
    let base = rgb(hex)?;
    let back = rgb(surface)?;
    if near_black_or_white(base) {
        return None;
    }
    let (h, s, l) = to_hsl(base);
    let dir = if luminance(back) < 0.5 { 1.0 } else { -1.0 };
    for i in 0..=100 {
        let candidate = to_hex(from_hsl(h, s, (l + dir * f64::from(i) / 100.0).clamp(0.0, 1.0)));
        if contrast(&candidate, surface) >= 4.5 {
            return rgb(&candidate).filter(|&c| !near_black_or_white(c)).map(|_| candidate);
        }
    }
    None
}

/// Peso mínimo del segundo tono, respecto al primero, para que cuente.
const SECOND: f64 = 0.12;

/// Color que manda en una imagen RGBA, el tono (en sextos) con más píxeles saturados, y el que le
/// sigue si de verdad se nota.
pub fn dominant(rgba: &[u8]) -> (String, Option<String>) {
    let mut tones = [[0.0; 4]; 6];
    // Se muestrea uno de cada 37 píxeles; de sobra para un promedio.
    for p in rgba.chunks_exact(4).step_by(37) {
        let c = [p[0], p[1], p[2]].map(f64::from);
        let spread = (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) / 255.0;
        let weight = spread + 0.001;
        let tone = &mut tones[((to_hsl(c).0 + 30.0) / 60.0) as usize % 6];
        for i in 0..3 {
            tone[i] += c[i] * weight;
        }
        tone[3] += weight;
    }
    tones.sort_by(|a, b| b[3].total_cmp(&a[3]));
    let hex = |[r, g, b, total]: [f64; 4]| to_hex([r, g, b].map(|v| v / f64::max(total, f64::EPSILON)));
    (hex(tones[0]), (tones[1][3] >= tones[0][3] * SECOND).then(|| hex(tones[1])))
}

/// El mismo tono, claro y saturado, para que el acento se note. `None` en grises.
pub fn lively(hex: &str) -> Option<String> {
    let (h, s, l) = to_hsl(rgb(hex)?);
    (s >= 0.15).then(|| to_hex(from_hsl(h, s.max(0.8), l.clamp(0.72, 0.8))))
}

/// El blanco y el blanco al 64 % se leen encima.
fn readable(back: [f64; 3]) -> bool {
    let white = [255.0; 3];
    let secondary = back.map(|v| 255.0 * 0.64 + v * 0.36);
    ratio(white, back) >= 7.0 && ratio(secondary, back) >= 4.5
}

/// Fondo de la ventana (arriba, abajo) con el tono de la portada.
pub fn room(hex: &str) -> (String, String) {
    let tone = rgb(hex).filter(|&c| !near_black_or_white(c)).map(to_hsl).filter(|t| t.1 >= 0.15);
    let Some((h, s, _)) = tone else {
        return ("#111114".into(), "#050506".into());
    };
    let s = s.min(0.6);
    let mut l = 0.24;
    while l > 0.02 && !readable(from_hsl(h, s, l).map(f64::round)) {
        l -= 0.005;
    }
    (to_hex(from_hsl(h, s, l)), to_hex(from_hsl(h, s, l * 0.36)))
}

/// La luz detrás de la portada, en el tono más claro que aún deja leer el texto encima. Sale del
/// segundo color si es un color de verdad; si no, del que manda, y una portada gris da luz gris.
pub fn halo(dominant: &str, second: Option<&str>) -> String {
    let vivid = |hex: &str, least: f64| {
        rgb(hex).filter(|&c| !near_black_or_white(c)).map(to_hsl).filter(|t| t.1 >= least)
    };
    let tone = second.and_then(|hex| vivid(hex, 0.25)).or_else(|| vivid(dominant, 0.15));
    let (h, s) = match tone {
        // Un amarillo oscuro se ve verde sucio; como ámbar sigue pareciendo luz.
        Some((h, s, _)) => (if (38.0..75.0).contains(&h) { 38.0 } else { h }, s.clamp(0.6, 0.85)),
        None => (0.0, 0.0),
    };
    let mut l = 0.5;
    while l > 0.02 && !readable(from_hsl(h, s, l).map(f64::round)) {
        l -= 0.005;
    }
    to_hex(from_hsl(h, s, l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_and_accent() {
        assert!((contrast("#F2ECE6", "#14151A") - 15.55).abs() < 0.05);
        let a = accessible_accent("#232748", "#050506").unwrap();
        assert!(contrast(&a, "#050506") >= 4.5);
        assert_eq!(accessible_accent("#000000", "#050506"), None);
        assert_eq!(accessible_accent("no-hex", "#050506"), None);
    }

    #[test]
    fn lively_brightens_but_never_invents_a_hue() {
        let (h, s, l) = to_hsl(rgb(&lively("#6b4a52").unwrap()).unwrap());
        assert!((h - to_hsl(rgb("#6b4a52").unwrap()).0).abs() < 3.0 && s > 0.75 && l > 0.7);
        assert_eq!(lively("#808080"), None);
    }

    #[test]
    fn dominant_takes_the_strongest_tone() {
        let blue = [0, 0, 200, 255].repeat(37 * 6);
        let red = [200, 0, 0, 255].repeat(37 * 3);
        assert_eq!(dominant(&[red, blue.clone()].concat()), ("#0000c8".into(), Some("#c80000".into())));
        // Un detalle de otro color no cuenta.
        let speck = [200, 0, 0, 255].repeat(37);
        assert_eq!(dominant(&[blue.repeat(2), speck].concat()), ("#0000c8".into(), None));
    }

    #[test]
    fn halo_is_readable_and_never_invents_a_color() {
        for cover in ["#e8802a", "#2050c0", "#f2d21b", "#30c060", "#ffffff", "#000000", "no-hex"] {
            assert!(readable(rgb(&halo(cover, None)).unwrap()), "{cover}");
        }
        let hue = |hex: &str| to_hsl(rgb(hex).unwrap()).0;
        assert!((hue(&halo("#2050c0", Some("#e8802a"))) - hue("#e8802a")).abs() < 3.0);
        // Un segundo tono apagado o casi negro no cuenta.
        for dull in ["#70757a", "#050a10"] {
            assert!((hue(&halo("#2050c0", Some(dull))) - hue("#2050c0")).abs() < 3.0, "{dull}");
        }
        assert!((hue(&halo("#f2d21b", None)) - 38.0).abs() < 3.0);
        // "Back in Black": casi negra con un dejo azul.
        for grey in ["#808080", "#0d1113"] {
            let [r, g, b] = rgb(&halo(grey, None)).unwrap();
            assert!(r == g && g == b, "{grey}");
        }
    }

    #[test]
    fn room_is_readable_and_keeps_the_hue() {
        for cover in ["#e8802a", "#2050c0", "#f2d21b", "#ffffff", "#000000", "no-hex"] {
            let (top, bottom) = room(cover);
            for back in [&top, &bottom] {
                assert!(readable(rgb(back).unwrap()), "{cover} {back}");
            }
            assert!(ratio(rgb(&bottom).unwrap(), [0.0; 3]) < ratio(rgb(&top).unwrap(), [0.0; 3]));
        }
        for cover in ["#e8802a", "#2050c0", "#f2d21b"] {
            let hue = to_hsl(rgb(cover).unwrap()).0;
            assert!((to_hsl(rgb(&room(cover).0).unwrap()).0 - hue).abs() < 3.0);
        }
        for cover in ["#ffffff", "#000000", "#808080", "no-hex"] {
            assert_eq!(room(cover), ("#111114".into(), "#050506".into()));
        }
    }
}
