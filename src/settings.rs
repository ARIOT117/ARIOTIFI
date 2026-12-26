// Ajustes en `~/.config/spoty/settings.json`. Guardar una clave nunca borra las demás.

use gtk::glib;
use serde_json::{Value, json};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

pub fn path() -> PathBuf {
    glib::user_config_dir().join("spoty/settings.json")
}

pub fn read(path: &Path, key: &str) -> Option<Value> {
    let all: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    all.get(key).cloned()
}

pub fn write(path: &Path, key: &str, value: Value) -> io::Result<()> {
    let mut all = match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(all) if all.is_object() => all,
            // Dañado: se aparta antes de escribir encima.
            _ => {
                std::fs::rename(path, path.with_extension("json.bak"))?;
                json!({})
            }
        },
        Err(e) if e.kind() == ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    all[key] = value;
    crate::lyrics::write_atomic(path, all.to_string().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::tests::temp_dir;

    #[test]
    fn keeps_other_keys_and_sets_damaged_files_aside() {
        let dir = temp_dir("settings");
        let file = dir.join("spoty/settings.json");
        let backup = dir.join("spoty/settings.json.bak");

        assert_eq!(read(&file, "lyrics"), None);
        write(&file, "lyrics", true.into()).unwrap();
        assert_eq!(read(&file, "lyrics"), Some(true.into()));

        std::fs::write(&file, r#"{"client_id":"abc","lyrics":true}"#).unwrap();
        write(&file, "lyrics", false.into()).unwrap();
        assert_eq!(read(&file, "lyrics"), Some(false.into()));
        assert_eq!(read(&file, "client_id"), Some("abc".into()));
        assert!(!backup.exists());

        for damaged in [&b"[roto"[..], b"[1]", b"{\"a\":\"\xff\"}"] {
            std::fs::write(&file, damaged).unwrap();
            assert_eq!(read(&file, "lyrics"), None);
            write(&file, "lyrics", true.into()).unwrap();
            assert_eq!(std::fs::read(&backup).unwrap(), damaged);
            assert_eq!(read(&file, "lyrics"), Some(true.into()));
        }

        // Un error de lectura que no es "no existe" (aquí, una carpeta) no escribe nada.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(write(&file, "lyrics", true.into()).is_err());
        assert!(file.is_dir());
    }
}
