// Formas de flower-music@ariot117/ui/paint.js. Las medidas en unidades del widget
// original (onda de 12 de alto, botón de 46, barritas de 9) se escalan al tamaño pedido.

use gtk::cairo::{Context, Error, LineCap, LineJoin};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub type Rgb = (f64, f64, f64);

/// Hasta dónde crece el eco de la flor.
pub const ECHO: f64 = 1.25;

fn smooth(edge: f64, x: f64) -> f64 {
    let t = (x / edge).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn fmt_time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

fn rounded(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, PI * 1.5);
    cr.close_path();
}

/// Segmentos de Hermite con tangentes analíticas: sin bordes de polígono.
pub fn flower(cr: &Context, cx: f64, cy: f64, radius: f64, amplitude: f64, angle: f64) {
    let sample = |a: f64| {
        let r = radius * (1.0 - amplitude + amplitude * (10.0 * a).cos());
        let dr = -radius * amplitude * 10.0 * (10.0 * a).sin();
        let (sin, cos) = (a + angle).sin_cos();
        [cx + r * cos, cy + r * sin, dr * cos - r * sin, dr * sin + r * cos]
    };
    let step = TAU / 100.0;
    let mut p = sample(0.0);
    cr.move_to(p[0], p[1]);
    for i in 1..=100 {
        let q = sample(f64::from(i) * step);
        cr.curve_to(
            p[0] + p[2] * step / 3.0,
            p[1] + p[3] * step / 3.0,
            q[0] - q[2] * step / 3.0,
            q[1] - q[3] * step / 3.0,
            q[0],
            q[1],
        );
        p = q;
    }
    cr.close_path();
}

/// Altura de la onda respecto a la línea, en unidades del widget original.
pub fn wave_y(x: f64, len: f64, phase: f64, amplitude: f64) -> f64 {
    let env = smooth(14.0, x) * smooth(12.0, len - x);
    2.2 * amplitude * env * (x * TAU / 30.0 - phase * TAU).sin()
}

pub fn wave(cr: &Context, w: f64, h: f64, fraction: f64, phase: f64, amplitude: f64) -> Result<(), Error> {
    if w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    let k = h / 12.0;
    cr.scale(k, k);
    let w = w / k;
    let (pad, cy) = (2.0, 6.0);
    let head = pad + (w - 2.0 * pad).max(0.0) * fraction.clamp(0.0, 1.0);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
    cr.set_line_width(3.0);
    if head + 4.0 < w - pad {
        cr.move_to(head + 4.0, cy);
        cr.line_to(w - pad, cy);
        cr.stroke()?;
    }
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
    cr.set_line_width(2.5);
    let len = head - pad;
    if len <= 0.0 {
        return Ok(());
    }
    cr.move_to(pad, cy);
    // Más fino no se distingue y cairo tarda más del doble en cada cuadro.
    let step = 1.5;
    let mut x = step;
    while x <= len {
        cr.line_to(pad + x, cy + wave_y(x, len, phase, amplitude));
        x += step;
    }
    cr.line_to(head, cy);
    cr.stroke()
}

pub fn play(cr: &Context, w: f64, h: f64, playing: bool, angle: f64, breathing: f64) -> Result<(), Error> {
    let size = w.min(h);
    let k = size / 46.0;
    // El margen deja sitio a la respiración (2 %) sin recortar los pétalos.
    flower(cr, w / 2.0, h / 2.0, (size / 2.0 / 1.02 - 0.8) * breathing, 0.028, angle);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.fill()?;
    cr.set_source_rgb(0.07, 0.06, 0.08);
    cr.translate(w / 2.0, h / 2.0);
    cr.scale(k * 18.0 / 22.0, k * 18.0 / 22.0);
    if playing {
        rounded(cr, -7.2, -7.5, 4.2, 15.0, 1.4);
        rounded(cr, 3.0, -7.5, 4.2, 15.0, 1.4);
    } else {
        cr.move_to(-5.3, -8.0);
        cr.curve_to(-5.3, -9.0, -4.3, -9.0, -3.5, -8.4);
        cr.line_to(8.4, -0.9);
        cr.curve_to(9.2, -0.4, 9.2, 0.4, 8.4, 0.9);
        cr.line_to(-3.5, 8.4);
        cr.curve_to(-4.3, 9.0, -5.3, 9.0, -5.3, 8.0);
        cr.close_path();
    }
    cr.fill()
}

/// Un pétalo de luz que sale de la flor al empezar a sonar; `t` va de 0 a 1.
pub fn echo(cr: &Context, w: f64, h: f64, angle: f64, t: f64) -> Result<(), Error> {
    let out = 1.0 - (1.0 - t).powi(3);
    flower(cr, w / 2.0, h / 2.0, w.min(h) / 2.0 * (1.0 + (ECHO - 1.0) * out), 0.028, angle);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.34 * (1.0 - t));
    cr.fill()
}

/// La nota que el widget dibuja cuando no hay portada.
pub fn note(cr: &Context, w: f64, h: f64) -> Result<(), Error> {
    rounded(cr, 0.0, 0.0, w, h, 16.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.06);
    cr.fill()?;
    // En grupo, para que el palo y la cabeza no sumen transparencia donde se cruzan.
    cr.push_group();
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    cr.set_line_width(w * 0.025);
    cr.move_to(w * 0.55, h * 0.65);
    cr.line_to(w * 0.55, h * 0.35);
    cr.line_to(w * 0.70, h * 0.32);
    cr.stroke()?;
    cr.arc(w * 0.46, h * 0.65, w * 0.09, 0.0, TAU);
    cr.fill()?;
    cr.pop_group_to_source()?;
    cr.paint_with_alpha(0.32)
}

/// "Canciones que te gustan" no trae portada: la flor sobre el mismo fondo que la nota.
pub fn liked(cr: &Context, w: f64, h: f64) -> Result<(), Error> {
    rounded(cr, 0.0, 0.0, w, h, 16.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.09);
    cr.fill()?;
    flower(cr, w / 2.0, h / 2.0, w * 0.2, 0.05, 0.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
    cr.fill()
}

/// El DJ: anillo verde sobre un cuadro azul.
pub fn dj(cr: &Context, w: f64, h: f64) -> Result<(), Error> {
    rounded(cr, 0.0, 0.0, w, h, 16.0);
    cr.set_source_rgb(0.12, 0.20, 0.78);
    cr.fill()?;
    cr.arc(w / 2.0, h / 2.0, w * 0.24, 0.0, TAU);
    cr.set_source_rgb(0.20, 0.86, 0.45);
    cr.set_line_width(w * 0.09);
    cr.stroke()
}

/// Las tres barritas; `seconds` es `None` cuando deben quedarse quietas.
pub fn bars(cr: &Context, h: f64, seconds: Option<f64>, color: Rgb) -> Result<(), Error> {
    let k = h / 9.0;
    cr.scale(k, k);
    cr.set_source_rgb(color.0, color.1, color.2);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_width(2.5);
    for i in 0..3 {
        let i = f64::from(i);
        let f = seconds.map_or(0.45, |s| 0.35 + 0.65 * (0.5 + 0.5 * (s * TAU / 1.1 + i * 2.3).sin()));
        cr.move_to(1.25 + i * 4.5, 7.75);
        cr.line_to(1.25 + i * 4.5, 7.75 - 6.5 * f);
        cr.stroke()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_and_time() {
        assert_eq!(wave_y(0.0, 200.0, 0.3, 1.0), 0.0);
        assert_eq!(wave_y(100.0, 200.0, 0.3, 0.0), 0.0);
        assert_eq!(fmt_time(251_000), "4:11");
    }
}
