// Solo en compilación de depuración. Pensado para un compositor que no enseñe nada en el escritorio.
//
// `SPOTY_SHOT=ruta.png` guarda la ventana y sale. `SPOTY_SIZE=AxB` fija el tamaño,
// `SPOTY_CLICK=Colección,#3,Pausar` pulsa esos botones (por etiqueta o ayuda; `#n` abre el
// disco n de la repisa) y `SPOTY_FOCUS=n` avanza el foco n veces. `SPOTY_ROUNDS=n` mide en vez de capturar:
// recorre la repisa ida y vuelta n veces.

use crate::ui::coleccion::Coleccion;
use crate::ui::sala::Sala;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

async fn wait(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

pub fn run(window: &gtk::ApplicationWindow, sala: &Sala, coleccion: &Coleccion) {
    let var = |name| std::env::var(name).unwrap_or_default();
    let shot = std::env::var_os("SPOTY_SHOT");
    let rounds: u32 = var("SPOTY_ROUNDS").parse().unwrap_or(0);
    if shot.is_none() && rounds == 0 {
        return;
    }
    if let Some((w, h)) = var("SPOTY_SIZE").split_once('x') {
        let (w, h) = (w.parse().unwrap_or(1100), h.parse().unwrap_or(760));
        window.set_default_size(w, h);
        // Broadway finge un monitor de 1024x768; el mínimo sí se respeta por encima de eso.
        window.set_size_request(w, h);
    }
    let (window, sala, coleccion) = (window.clone(), sala.clone(), coleccion.clone());
    glib::spawn_future_local(async move {
        wait(900).await;
        for name in var("SPOTY_CLICK").split(',').filter(|n| !n.is_empty()) {
            match name.strip_prefix('#').and_then(|n| n.parse().ok()) {
                Some(position) => coleccion.open(position),
                None => match find_button(window.upcast_ref(), name) {
                    Some(button) => button.emit_clicked(),
                    None => eprintln!("No hay botón «{name}»"),
                },
            }
            wait(900).await;
        }
        if rounds > 0 {
            measure(&window, &sala, &coleccion, rounds).await;
            window.close();
            return;
        }
        for _ in 0..var("SPOTY_FOCUS").parse().unwrap_or(0) {
            window.child_focus(gtk::DirectionType::TabForward);
            gtk::prelude::GtkWindowExt::set_focus_visible(&window, true);
        }
        wait(900).await;
        if let Some(path) = shot {
            save(&window, &path);
        }
        window.close();
    });
}

fn save(window: &gtk::ApplicationWindow, path: &std::ffi::OsStr) {
    let (w, h) = (window.width(), window.height());
    let snapshot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(window)).snapshot(&snapshot, w.into(), h.into());
    let renderer = gtk::gsk::CairoRenderer::new();
    let display = gtk::prelude::WidgetExt::display(window);
    if let (Some(node), Ok(())) = (snapshot.to_node(), renderer.realize_for_display(&display)) {
        let area = gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
        if let Err(error) = renderer.render_texture(node, Some(&area)).save_to_png(path) {
            eprintln!("No se pudo guardar la captura: {error}");
        }
        renderer.unrealize();
    }
}

fn memory() -> u64 {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let pss = text.lines().find_map(|l| l.strip_prefix("Pss:")?.trim().strip_suffix(" kB")?.parse::<u64>().ok());
    pss.unwrap_or(0) / 1024
}

/// Cuánto tarda cada cuadro (de antes de pintar a después) mientras se recorre la repisa.
async fn measure(window: &gtk::ApplicationWindow, sala: &Sala, coleccion: &Coleccion, rounds: u32) {
    let Some(clock) = window.frame_clock() else { return };
    // Por cuadro: actualizar y acomodar (enlazar celdas) y, aparte, el total con el dibujo.
    let times: Rc<RefCell<(Option<Instant>, Vec<f64>, Vec<f64>)>> = Rc::default();
    let since = |times: &(Option<Instant>, Vec<f64>, Vec<f64>)| times.0.map(|t| t.elapsed().as_secs_f64() * 1000.0);
    let start = times.clone();
    clock.connect_before_paint(move |_| start.borrow_mut().0 = Some(Instant::now()));
    let layout = times.clone();
    clock.connect_layout(move |_| {
        let mut times = layout.borrow_mut();
        if let Some(ms) = since(&times) {
            times.1.push(ms);
        }
    });
    let end = times.clone();
    clock.connect_after_paint(move |_| {
        let mut times = end.borrow_mut();
        if let Some(ms) = since(&times) {
            times.2.push(ms);
        }
        times.0 = None;
    });
    wait(2000).await;
    println!("PSS al abrir: {} MiB; Sala animando: {}", memory(), sala.animating());
    {
        let mut times = times.borrow_mut();
        times.1.clear();
        times.2.clear();
    }
    let adjustment = coleccion.adjustment();
    let display = gdk::Display::default().map(|d| d.name().to_string()).unwrap_or_default();
    for round in 1..=rounds {
        for down in [true, false] {
            let mut frames = 0;
            loop {
                let top = adjustment.upper() - adjustment.page_size();
                let value = adjustment.value();
                if (down && value >= top - 1.0) || (!down && value <= 0.0) || frames > 5000 {
                    break;
                }
                adjustment.set_value(value + if down { 60.0 } else { -60.0 });
                frames += 1;
                wait(16).await;
            }
        }
        wait(1500).await;
        println!("PSS tras la vuelta {round}: {} MiB; Sala animando: {}", memory(), sala.animating());
    }
    let times = times.borrow();
    for (name, list) in [("acomodar", &times.1), ("cuadro completo", &times.2)] {
        let mut all = list.clone();
        all.sort_by(f64::total_cmp);
        let at = |p: f64| all.get(((all.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(0.0);
        let over = all.iter().filter(|t| **t > 16.7).count();
        println!(
            "{display}, {name}: {} cuadros; mediana {:.1} ms, p95 {:.1} ms, p99 {:.1} ms, máximo {:.1} ms; {over} sobre 16.7 ms",
            all.len(),
            at(0.5),
            at(0.95),
            at(0.99),
            at(1.0),
        );
    }
}

fn find_button(widget: &gtk::Widget, name: &str) -> Option<gtk::Button> {
    if !widget.is_mapped() {
        return None;
    }
    if let Some(button) = widget.downcast_ref::<gtk::Button>()
        && (button.tooltip_text().as_deref() == Some(name) || button.label().as_deref() == Some(name))
    {
        return Some(button.clone());
    }
    std::iter::successors(widget.first_child(), |w| w.next_sibling()).find_map(|w| find_button(&w, name))
}
