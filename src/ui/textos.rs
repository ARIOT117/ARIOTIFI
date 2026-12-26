// Lo que se le dice a la persona cuando algo falla.

use crate::api::ApiError;
use crate::auth::AuthError;

fn wait(seconds: u64) -> String {
    let seconds = seconds.max(1);
    let unit = if seconds == 1 { "segundo" } else { "segundos" };
    format!("Spotify pide esperar {seconds} {unit}")
}

pub fn library(error: &ApiError) -> String {
    match error {
        ApiError::NeedsLogin => "Entra a tu cuenta para ver tu música".into(),
        ApiError::Offline => "Sin internet. No pude cargar tu música".into(),
        ApiError::Wait(s) => wait(*s),
        ApiError::NotAllowed => "Spotify no deja ver tu biblioteca desde Spoty".into(),
        ApiError::Other(detail) => format!("No pude cargar tu música: {detail}"),
    }
}

pub fn list(error: &ApiError) -> String {
    match error {
        ApiError::NeedsLogin => "Entra a tu cuenta para ver tu música".into(),
        ApiError::Offline => "Sin internet. No pude abrir la lista".into(),
        ApiError::Wait(s) => wait(*s),
        ApiError::NotAllowed => "Spotify no deja abrir esta lista desde Spoty".into(),
        ApiError::Other(detail) => format!("No pude abrir la lista: {detail}"),
    }
}

pub fn search(error: &ApiError) -> String {
    match error {
        ApiError::NeedsLogin => "Entra a tu cuenta para buscar".into(),
        ApiError::Offline => "Sin internet. No pude buscar".into(),
        ApiError::Wait(s) => wait(*s),
        ApiError::NotAllowed => "Spotify no deja buscar desde Spoty".into(),
        ApiError::Other(detail) => format!("No pude buscar: {detail}"),
    }
}

pub fn play(error: &ApiError) -> String {
    match error {
        ApiError::NeedsLogin => "Entra a tu cuenta para reproducir".into(),
        ApiError::Offline => "Sin internet. No pude reproducir".into(),
        ApiError::Wait(s) => wait(*s),
        ApiError::NotAllowed => "Spotify no deja reproducir esto desde Spoty".into(),
        ApiError::Other(detail) => format!("No pude reproducir: {detail}"),
    }
}

pub fn login(error: AuthError) -> &'static str {
    match error {
        AuthError::NeedsLogin => "La sesión ya no sirve. Vuelve a entrar",
        AuthError::Offline => "Sin internet. No pude entrar a tu cuenta",
        AuthError::Denied => "Spotify no autorizó la entrada",
        AuthError::Keyring => "No pude guardar la sesión en el llavero. Desbloquéalo y vuelve a intentar",
        AuthError::PortBusy => "Otro programa ocupa el puerto de entrada (8898). Ciérralo y vuelve a intentar",
        AuthError::Cancelled => "Se acabó el tiempo sin respuesta del navegador",
        AuthError::NoBrowser => "No pude abrir el navegador",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_texts() {
        assert_eq!(library(&ApiError::Wait(1)), "Spotify pide esperar 1 segundo");
        assert_eq!(library(&ApiError::Wait(0)), "Spotify pide esperar 1 segundo");
        assert_eq!(play(&ApiError::Wait(7)), "Spotify pide esperar 7 segundos");
        assert_eq!(list(&ApiError::NotAllowed), "Spotify no deja abrir esta lista desde Spoty");
        assert!(library(&ApiError::Offline).starts_with("Sin internet"));
        let all = [
            AuthError::NeedsLogin,
            AuthError::Offline,
            AuthError::Denied,
            AuthError::Keyring,
            AuthError::PortBusy,
            AuthError::Cancelled,
            AuthError::NoBrowser,
        ];
        let texts: std::collections::HashSet<_> = all.into_iter().map(login).collect();
        assert_eq!(texts.len(), all.len());
    }
}
