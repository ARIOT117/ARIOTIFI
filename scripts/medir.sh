#!/usr/bin/env bash
# Suma la memoria (PSS) y la CPU de Spoty y su Soloist. Solo mira /proc: no toca ni manda nada.
set -euo pipefail

seconds=${1:-60}
if [[ ! "$seconds" =~ ^[1-9][0-9]*$ ]]; then
  echo "Uso: $0 [segundos]" >&2
  exit 2
fi
soloist="${XDG_DATA_HOME:-$HOME/.local/share}/spoty/bin/soloist"

find_pids() {
  local dir exe
  for dir in /proc/[0-9]*; do
    exe=$(readlink "$dir/exe" 2>/dev/null) || continue
    # Actualizado mientras corre, el enlace termina en " (deleted)".
    exe=${exe% (deleted)}
    if [[ "${exe##*/}" == spoty || "$exe" == "$soloist" ]]; then
      echo "${dir#/proc/} ${exe##*/}"
    fi
  done
}

# Tiempo de procesador (usuario + sistema) en ticks; el nombre puede traer espacios.
ticks() {
  local stat fields
  stat=$(cat "/proc/$1/stat" 2>/dev/null) || { echo 0; return; }
  read -ra fields <<<"${stat##*) }"
  echo $((fields[11] + fields[12]))
}

mapfile -t found < <(find_pids)
if ! printf '%s\n' "${found[@]}" | grep -q ' spoty$'; then
  echo "Spoty no está abierto." >&2
  exit 1
fi

if ! printf '%s\n' "${found[@]}" | grep -q ' soloist$'; then
  echo "Aviso: no hay Soloist corriendo; solo se mide Spoty." >&2
fi

declare -A before
for process in "${found[@]}"; do
  before[${process%% *}]=$(ticks "${process%% *}")
done
echo "Midiendo $seconds s…"
sleep "$seconds"

hz=$(getconf CLK_TCK)
total_pss=0
total_ticks=0
for process in "${found[@]}"; do
  pid=${process%% *}
  if [[ ! -r /proc/$pid/smaps_rollup ]]; then
    echo "El proceso $pid (${process#* }) se cerró durante la medición." >&2
    exit 1
  fi
  pss=$(awk '/^Pss:/ { print $2 }' "/proc/$pid/smaps_rollup")
  used=$(($(ticks "$pid") - before[$pid]))
  total_pss=$((total_pss + pss))
  total_ticks=$((total_ticks + used))
  LC_ALL=C awk -v n="${process#* }" -v p="$pid" -v m="$pss" -v t="$used" -v hz="$hz" -v s="$seconds" \
    'BEGIN { printf "%-8s %-8s %7.1f MiB PSS  %5.1f %% de un núcleo\n", n, p, m / 1024, 100 * t / hz / s }'
done
LC_ALL=C awk -v m="$total_pss" -v t="$total_ticks" -v hz="$hz" -v s="$seconds" \
  'BEGIN { printf "%-17s %7.1f MiB PSS  %5.1f %% de un núcleo\n", "Total", m / 1024, 100 * t / hz / s }'
