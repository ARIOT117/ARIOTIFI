// Portadas de la repisa: pocas descargas a la vez, decodificadas al tamaño en que se ven y pocas en memoria.

use super::demo_cover;
use crate::covers;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// Lado máximo decodificado: cubre la celda y la portada del disco abierto.
const SIDE: i32 = 300;
/// Miniatura de fila: 40 px, al doble para pantallas densas.
const THUMB: i32 = 80;
const PARALLEL: usize = 6;
const KEPT: usize = 96;

struct Job {
    url: String,
    waiting: Vec<u32>,
    running: bool,
}

/// Quién espera qué. Quien se va deja de esperar: así nunca recibe la portada de otro disco.
#[derive(Default)]
struct Queue(Vec<Job>);

impl Queue {
    fn want(&mut self, url: &str, who: u32) {
        self.forget(who);
        match self.0.iter_mut().find(|j| j.url == url) {
            Some(job) => job.waiting.push(who),
            None => self.0.push(Job { url: url.into(), waiting: vec![who], running: false }),
        }
    }

    /// Lo que nadie espera y no ha empezado ya no se descarga.
    fn forget(&mut self, who: u32) {
        for job in &mut self.0 {
            job.waiting.retain(|w| *w != who);
        }
        self.0.retain(|j| j.running || !j.waiting.is_empty());
    }

    fn next(&mut self) -> Option<String> {
        if self.0.iter().filter(|j| j.running).count() >= PARALLEL {
            return None;
        }
        let job = self.0.iter_mut().find(|j| !j.running)?;
        job.running = true;
        Some(job.url.clone())
    }

    fn done(&mut self, url: &str) -> Vec<u32> {
        let at = self.0.iter().position(|j| j.url == url);
        at.map_or_else(Vec::new, |i| self.0.remove(i).waiting)
    }
}

#[derive(Default)]
struct State {
    queue: Queue,
    holders: HashMap<u32, glib::WeakRef<gtk::Image>>,
    /// Las más recientes al final.
    kept: VecDeque<(String, gdk::Texture)>,
    last_id: u32,
}

/// El estado y el lado al que se decodifica.
#[derive(Clone)]
pub struct Covers(Rc<RefCell<State>>, i32);

impl Default for Covers {
    fn default() -> Covers {
        Covers(Rc::default(), SIDE)
    }
}

/// Promedia bloques de píxeles RGBA: reducir sin dientes.
fn average(source: &[u8], (w, h): (usize, usize), stride: usize, (dw, dh): (usize, usize)) -> Vec<u8> {
    let mut out = Vec::with_capacity(dw * dh * 4);
    for y in 0..dh {
        let (top, bottom) = (y * h / dh, ((y + 1) * h / dh).max(y * h / dh + 1));
        for x in 0..dw {
            let (left, right) = (x * w / dw, ((x + 1) * w / dw).max(x * w / dw + 1));
            let mut sum = [0u32; 4];
            for row in top..bottom {
                for pixel in source[row * stride + left * 4..row * stride + right * 4].chunks_exact(4) {
                    sum.iter_mut().zip(pixel).for_each(|(s, p)| *s += u32::from(*p));
                }
            }
            let count = ((bottom - top) * (right - left)) as u32;
            out.extend(sum.map(|s| (s / count) as u8));
        }
    }
    out
}

/// La misma portada con su lado mayor en `side` píxeles a lo sumo.
pub fn shrink(texture: gdk::Texture, side: i32) -> gdk::Texture {
    let (w, h) = (texture.width(), texture.height());
    let largest = w.max(h);
    if largest <= side {
        return texture;
    }
    let (dw, dh) = ((w * side / largest).max(1), (h * side / largest).max(1));
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let pixels = average(&bytes, (w as usize, h as usize), stride, (dw as usize, dh as usize));
    let bytes = glib::Bytes::from_owned(pixels);
    gdk::MemoryTexture::new(dw, dh, gdk::MemoryFormat::R8g8b8a8, &bytes, dw as usize * 4).upcast()
}

/// Bloquea: va en un hilo aparte.
fn load(url: &str, side: i32) -> Option<gdk::Texture> {
    let texture = match demo_cover(url) {
        Some(png) => gdk::Texture::from_bytes(&glib::Bytes::from_static(png)),
        None => gdk::Texture::from_filename(covers::fetch(url)?),
    };
    Some(shrink(texture.ok()?, side))
}

impl Covers {
    /// Aparte de las grandes: no las sacan de memoria ni las hacen esperar.
    pub fn thumbs() -> Covers {
        Covers(Rc::default(), THUMB)
    }

    /// Un número propio para cada lugar que enseña portadas.
    pub fn place(&self) -> u32 {
        let mut state = self.0.borrow_mut();
        state.last_id += 1;
        state.last_id
    }

    /// Quita lo que hubiera en `image` y pone la portada de `url` cuando esté.
    pub fn show(&self, place: u32, image: &gtk::Image, url: Option<&str>) {
        image.set_paintable(None::<&gdk::Paintable>);
        let mut state = self.0.borrow_mut();
        state.queue.forget(place);
        let Some(url) = url else { return };
        if let Some(i) = state.kept.iter().position(|k| k.0 == url) {
            let found = state.kept.remove(i).expect("posición recién hallada");
            image.set_paintable(Some(&found.1));
            state.kept.push_back(found);
            return;
        }
        state.holders.insert(place, image.downgrade());
        state.queue.want(url, place);
        drop(state);
        self.pump();
    }

    fn pump(&self) {
        loop {
            let Some(url) = self.0.borrow_mut().queue.next() else { return };
            let (covers, side) = (self.clone(), self.1);
            glib::spawn_future_local(async move {
                let address = url.clone();
                let loaded = gio::spawn_blocking(move || load(&address, side)).await.ok().flatten();
                let mut state = covers.0.borrow_mut();
                let waiting = state.queue.done(&url);
                if let Some(texture) = loaded {
                    for image in waiting.iter().filter_map(|w| state.holders.get(w)?.upgrade()) {
                        image.set_paintable(Some(&texture));
                    }
                    state.kept.push_back((url, texture));
                    if state.kept.len() > KEPT {
                        state.kept.pop_front();
                    }
                }
                drop(state);
                covers.pump();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recycled_cell_never_gets_a_late_cover() {
        let mut queue = Queue::default();
        queue.want("a", 1);
        assert_eq!(queue.next().as_deref(), Some("a"));
        queue.want("b", 1);
        assert!(queue.done("a").is_empty());
        assert_eq!(queue.next().as_deref(), Some("b"));
        assert_eq!(queue.done("b"), [1]);
    }

    #[test]
    fn at_most_six_at_once_and_none_for_cells_that_left() {
        let mut queue = Queue::default();
        for i in 0..10 {
            queue.want(&i.to_string(), i);
        }
        queue.forget(7);
        let started: Vec<_> = std::iter::from_fn(|| queue.next()).collect();
        assert_eq!(started, ["0", "1", "2", "3", "4", "5"]);
        queue.done("0");
        queue.done("1");
        assert_eq!(std::iter::from_fn(|| queue.next()).collect::<Vec<_>>(), ["6", "8"]);
    }

    #[test]
    fn shrinking_averages_blocks() {
        let source = [0, 0, 0, 255, 100, 100, 100, 255, 0, 0, 0, 255, 100, 100, 100, 255];
        assert_eq!(average(&source, (2, 2), 8, (1, 1)), [50, 50, 50, 255]);
    }
}
