// Biblioteca inventada de `--demo`: sin red ni sesión.

use super::Track;
use crate::api::{ApiError, DJ, Kind, PAGE, Record};

const PLACES: [&str; 20] = [
    "Puerto", "Jardín", "Cuarto", "Río", "Nave", "Faro", "Patio", "Salón", "Marea", "Ladera", "Sierra", "Azotea",
    "Umbral", "Bosque", "Duna", "Terraza", "Bahía", "Cumbre", "Llano", "Mirador",
];
const TRAITS: [&str; 25] = [
    "de Sal", "sin Reloj", "de Papel", "Azul", "de Invierno", "Celeste", "de Vidrio", "en Calma", "de Cobre",
    "Gris", "de Abril", "Al Alba", "de Humo", "Verde", "del Norte", "de Lino", "Sin Nombre", "de Ámbar",
    "del Sur", "de Agua", "de Cal", "de Arena", "de Octubre", "Sin Fin", "de Niebla",
];
const ARTISTS: [&str; 7] = [
    "Orilla Doble", "Cobalto Verde", "Mara Quiroz", "Teo Abundis", "Los Faroles Mudos", "Ina Valdor", "Nueve Tejados",
];
const COVERS: [&str; 3] = ["luz", "rio", "nav"];

fn title(n: usize) -> String {
    format!("{} {}", PLACES[n % PLACES.len()], TRAITS[(n / PLACES.len() + n) % TRAITS.len()])
}

pub fn library() -> Result<Vec<Record>, ApiError> {
    #[cfg(debug_assertions)]
    match std::env::var("SPOTY_COLLECTION").as_deref() {
        Ok("entrar") => return Err(ApiError::NeedsLogin),
        Ok("error") => return Err(ApiError::Offline),
        _ => {}
    }
    let record = |n: usize| {
        let kind = match n {
            0 => Kind::Liked,
            n if n % 3 == 0 => Kind::Playlist,
            _ => Kind::Album,
        };
        Record {
            uri: format!("demo:disc:{n}"),
            id: n.to_string(),
            title: if n == 0 { "Canciones que te gustan".into() } else { title(n) },
            subtitle: if n == 0 { String::new() } else { ARTISTS[n % ARTISTS.len()].into() },
            // Cada una con su dirección, para que la memoria se mida como con portadas distintas.
            cover_url: (n > 0 && n % 17 != 0).then(|| format!("demo:{}#{n}", COVERS[n % COVERS.len()])),
            kind,
        }
    };
    let mut records: Vec<_> = (0..500).map(record).collect();
    records[1] = Record {
        uri: DJ.into(),
        title: "DJ".into(),
        subtitle: "Toca para que elija".into(),
        cover_url: None,
        ..records[1].clone()
    };
    Ok(records)
}

/// Búsqueda sobre la biblioteca inventada.
pub fn search(q: &str) -> Result<Vec<Track>, ApiError> {
    #[cfg(debug_assertions)]
    match std::env::var("SPOTY_SEARCH").as_deref() {
        Ok("entrar") => return Err(ApiError::NeedsLogin),
        Ok("error") => return Err(ApiError::Offline),
        Ok("espera") => return Err(ApiError::Wait(7)),
        _ => {}
    }
    let q = q.trim().to_lowercase();
    let mut found = super::demo_tracks_of(&library()?[3], None);
    found.extend(super::demo_tracks_of(&library()?[0], None));
    found.retain(|t| t.title.to_lowercase().contains(&q) || t.artist.to_lowercase().contains(&q));
    for (i, track) in found.iter_mut().enumerate() {
        track.cover_url = Some(format!("demo:{}#s{i}", COVERS[i % COVERS.len()]));
        track.thumb_url = track.cover_url.clone();
    }
    found.truncate(10);
    Ok(found)
}

pub fn tracks(record: &Record, offset: u32) -> Result<(Vec<Track>, bool), ApiError> {
    let n: usize = record.id.parse().unwrap_or(0);
    let total = match record.kind {
        Kind::Liked => 230,
        Kind::Album => 12,
        Kind::Playlist => 30 + (n as u32 % 4) * 40,
    };
    let song = |i: u32| {
        let seed = n * 31 + i as usize * 7;
        let own = record.kind == Kind::Album;
        // Fuera de un álbum cada canción trae la suya, y alguna ninguna.
        let cover_url = if own {
            record.cover_url.clone()
        } else {
            (seed % 13 != 0).then(|| format!("demo:{}#c{seed}", COVERS[seed % COVERS.len()]))
        };
        Track {
            uri: format!("demo:song:{n}:{i}"),
            title: title(seed),
            artist: if own { record.subtitle.clone() } else { ARTISTS[(seed + i as usize) % ARTISTS.len()].into() },
            album: record.title.clone(),
            thumb_url: cover_url.clone(),
            cover_url,
            duration_ms: 150_000 + (seed as u64 * 1733) % 150_000,
        }
    };
    let end = total.min(offset.saturating_add(PAGE));
    Ok(((offset..end).map(song).collect(), end < total))
}
