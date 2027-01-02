#!/usr/bin/env bash
# Instala Spoty para este usuario; con --quitar borra lo que instaló y nada más.
set -euo pipefail

case "${1:-}" in
  '' | --quitar) ;;
  *) echo "Uso: $0 [--quitar]" >&2; exit 2 ;;
esac

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
share="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin/spoty"
entry="$share/applications/io.github.ariot117.Spoty.desktop"
icon="$share/icons/hicolor/scalable/apps/io.github.ariot117.Spoty.svg"

if [[ "${1:-}" == --quitar ]]; then
  rm -f -- "$bin" "$entry" "$icon"
  echo "Spoty quedó desinstalado. Tu sesión y tu configuración siguen en su lugar."
  exit 0
fi

missing=()
command -v cargo >/dev/null 2>&1 || missing+=("cargo")
command -v cc >/dev/null 2>&1 || missing+=("cc")
if command -v pkg-config >/dev/null 2>&1; then
  pkg-config --exists 'gtk4 >= 4.14' || missing+=("gtk4 >= 4.14")
else
  missing+=("pkg-config")
fi
if ((${#missing[@]} > 0)); then
  echo "Falta para compilar: ${missing[*]}" >&2
  ID=""
  ID_LIKE=""
  if [[ -r /etc/os-release ]]; then
    # shellcheck disable=SC1091
    . /etc/os-release
  fi
  case " ${ID:-} ${ID_LIKE:-} " in
    *" fedora "* | *" rhel "* | *" centos "*)
      echo "Instala con: sudo dnf install cargo gcc pkgconf-pkg-config gtk4-devel" >&2
      ;;
    *" debian "* | *" ubuntu "*)
      echo "Instala con: sudo apt install cargo gcc pkg-config libgtk-4-dev" >&2
      ;;
  esac
  exit 1
fi

cargo build --release --manifest-path "$repo/Cargo.toml"
install -Dm755 "${CARGO_TARGET_DIR:-$repo/target}/release/spoty" "$bin"
install -Dm644 "$repo/assets/icons/io.github.ariot117.Spoty.svg" "$icon"
# La sesión gráfica puede no tener ~/.local/bin en el PATH.
mkdir -p "$(dirname -- "$entry")"
# La ruta se escapa dos veces: una para el .desktop (la barra invertida) y otra para sed.
exec=$(printf '%s' "$bin" | sed -e 's/\\/\\\\\\\\/g' -e 's/[\\&|]/\\&/g')
sed "s|^Exec=spoty$|Exec=\"$exec\"|" "$repo/spoty.desktop" >"$entry"
# Si hay una caché de iconos vieja, así GTK vuelve a mirar la carpeta.
touch "$share/icons/hicolor"
echo "Spoty quedó instalado. Búscalo en tus aplicaciones."
