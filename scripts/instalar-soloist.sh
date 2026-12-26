#!/usr/bin/env bash
# Instala o renueva Soloist, el reproductor oficial de Spotify. Cada versión caduca a los 90 días.
# Si algo falla, se queda la versión que ya había.
set -euo pipefail

# Spoty lo pasa a bash por la entrada estándar: entre llaves se lee entero antes de correr.
{

url=https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz
base="${XDG_DATA_HOME:-$HOME/.local/share}/spoty"
mkdir -p "$base/bin" "$base/soloist"
chmod 700 "$base" "$base/soloist"

tmp=$(mktemp -d "$base/descarga.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT

curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
  --max-time 300 --output "$tmp/soloist.tar.gz" "$url"
mkdir "$tmp/contenido"
tar -xzf "$tmp/soloist.tar.gz" -C "$tmp/contenido" --no-same-owner
nuevo="$tmp/contenido/soloist"
if [[ ! -f "$nuevo" || -L "$nuevo" ]]; then
  echo "La descarga no trae el programa esperado." >&2
  exit 1
fi
chmod 755 "$nuevo"
"$nuevo" --version </dev/null
mv -f -- "$nuevo" "$base/bin/soloist"
echo "Soloist quedó instalado en $base/bin/soloist"
exit 0
}
