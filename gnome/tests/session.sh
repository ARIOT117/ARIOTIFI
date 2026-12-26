#!/usr/bin/env bash
# Sesión aislada de GNOME Shell para probar la extensión sin tocar la sesión real.
# Uso: tests/session.sh start [super] | stop | env     (env: eval "$(tests/session.sh env)")
# Con `super` carga además Súper esfuerzo y usa un bus "del sistema" privado. Sin él no se instala:
# sin logind no hay bloqueo de pantalla, que e2e.sh sí prueba.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
RUN=$ROOT/.test-run
TEST_HOME=$RUN/home
DISPLAY_NAME=mensajes-test-0
UUID=mensajes-reloj@ariot117.github.io
HELPER=mensajes-test-helper@mensajes.local
AJENAS="weatheroclock@CleoMenezesJr.github.io notification-timeout@chlumskyvaclav.gmail.com"
REAL_BUS=${DBUS_SESSION_BUS_ADDRESS:-}   # bus del entorno original, antes de cualquier eval
REAL_HOME=$HOME
SUPER=

exports() {
    cat <<EOT
export HOME='$TEST_HOME'
export XDG_CONFIG_HOME='$TEST_HOME/.config'
export XDG_DATA_HOME='$TEST_HOME/.local/share'
export XDG_CACHE_HOME='$TEST_HOME/.cache'
export XDG_STATE_HOME='$TEST_HOME/.local/state'
export XDG_RUNTIME_DIR='$RUN/runtime'
export DBUS_SESSION_BUS_ADDRESS='$(cat "$RUN/bus-address" 2>/dev/null || true)'
export WAYLAND_DISPLAY='$DISPLAY_NAME'
export GDK_BACKEND=wayland
# Sesión de logind inexistente: si heredara la real, al bloquear la prueba GNOME marcaría LockedHint en la sesión real.
export XDG_SESSION_ID=mensajes-test-sin-sesion
EOT
}

# Corta en seco si el entorno no es el de prueba (nunca tocar la sesión real).
guard() {
    [[ "$HOME" == "$TEST_HOME" && "$XDG_RUNTIME_DIR" == "$RUN/runtime" && "${XDG_SESSION_ID:-}" == mensajes-test-sin-sesion ]] || { echo "GUARDA: HOME/XDG_RUNTIME_DIR no son los de prueba" >&2; exit 99; }
    [[ "${DBUS_SESSION_BUS_ADDRESS:-}" != "unix:path=/run/user/$(id -u)/bus" && "${DBUS_SESSION_BUS_ADDRESS:-}" != "${REAL_BUS:-x}" ]] || { echo "GUARDA: el bus D-Bus es el real" >&2; exit 99; }
    [[ -n "${DBUS_SESSION_BUS_ADDRESS:-}" && "$DBUS_SESSION_BUS_ADDRESS" == "$(cat "$RUN/bus-address")" ]] || { echo "GUARDA: el bus D-Bus no es el de prueba" >&2; exit 99; }
    # No circular: el dueño de org.freedesktop.DBus en ese bus debe ser el PID guardado, y ese PID debe ser nuestro dbus-daemon.
    local owner
    owner=$(gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.GetConnectionUnixProcessID org.freedesktop.DBus 2>/dev/null | sed -n 's/.*uint32 \([0-9]*\).*/\1/p' || true)
    [[ -n "$owner" && "$owner" == "$(cat "$RUN/dbus.pid")" ]] && es_de_prueba "$owner" dbus \
        || { echo "GUARDA: el dueño del bus no es el dbus-daemon de prueba" >&2; exit 99; }
    [[ -n "$SUPER" ]] || return 0
    # El bus del sistema también debe ser privado: la extensión cambia la energía.
    [[ -n "${DBUS_SYSTEM_BUS_ADDRESS:-}" && "$DBUS_SYSTEM_BUS_ADDRESS" != *system_bus_socket* && "$DBUS_SYSTEM_BUS_ADDRESS" == "$(cat "$RUN/sysbus-address")" ]] || { echo "GUARDA: el bus del sistema no es el de prueba" >&2; exit 99; }
    owner=$(gdbus call --address "$DBUS_SYSTEM_BUS_ADDRESS" --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.GetConnectionUnixProcessID org.freedesktop.DBus 2>/dev/null | sed -n 's/.*uint32 \([0-9]*\).*/\1/p' || true)
    [[ -n "$owner" && "$owner" == "$(cat "$RUN/sysbus.pid")" ]] && es_de_prueba "$owner" dbus \
        || { echo "GUARDA: el dueño del bus del sistema no es el dbus-daemon de prueba" >&2; exit 99; }
}

# Solo mata el PID si realmente es el proceso de prueba (por cmdline y por entorno de .test-run).
es_de_prueba() {
    local pid=$1 kind=$2 cmd env
    [[ -r /proc/$pid/cmdline && -r /proc/$pid/environ ]] || return 1
    cmd=$(tr '\0' ' ' </proc/$pid/cmdline)
    env=$(tr '\0' '\n' </proc/$pid/environ)
    grep -qx "XDG_RUNTIME_DIR=$RUN/runtime" <<<"$env" || return 1
    case $kind in
        shell) [[ "$cmd" == *gnome-shell* && "$cmd" == *--headless* && "$cmd" == *$DISPLAY_NAME* ]] ;;
        dbus) [[ "$cmd" == *dbus-daemon* ]] ;;
    esac
}

stop() {
    local f pid
    for f in shell dbus sysbus; do
        [[ -f $RUN/$f.pid ]] || continue
        pid=$(cat "$RUN/$f.pid")
        if [[ -n "$pid" ]] && es_de_prueba "$pid" "${f#sys}"; then
            kill "$pid" 2>/dev/null || true
            for _ in $(seq 40); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
            kill -9 "$pid" 2>/dev/null || true
        elif [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
            echo "AVISO: el PID $pid de $f.pid no es el proceso de prueba; no se mata" >&2
        fi
        rm -f "${RUN:?}/${f:?}.pid"
    done
}

start() {
    [[ "${1:-}" != super ]] || SUPER=1
    stop
    rm -rf "${RUN:?}/home"   # estado limpio en cada arranque
    mkdir -p "$TEST_HOME" "$RUN/runtime"
    chmod 0700 "$RUN/runtime"
    rm -f "${RUN:?}/runtime/${DISPLAY_NAME:?}" "${RUN:?}/runtime/${DISPLAY_NAME:?}.lock"

    if [[ -n "$SUPER" ]]; then
        # Bus "del sistema" privado. No sale en `env`: allí loginctl debe seguir viendo el real.
        eval "$(exports)"
        dbus-daemon --session --fork --print-address=3 --print-pid=4 3>"$RUN/sysbus-address" 4>"$RUN/sysbus.pid"
        export DBUS_SYSTEM_BUS_ADDRESS=$(head -n1 "$RUN/sysbus-address")
        printf %s "$DBUS_SYSTEM_BUS_ADDRESS" >"$RUN/sysbus-address"
    fi

    # El bus se crea con el entorno de prueba, pero sin dirección todavía.
    eval "$(exports)"
    dbus-daemon --session --fork --print-address=3 --print-pid=4 3>"$RUN/bus-address" 4>"$RUN/dbus.pid"
    tr -d '\n' <"$RUN/bus-address" >"$RUN/bus-address.tmp" && mv "$RUN/bus-address.tmp" "$RUN/bus-address"
    eval "$(exports)"
    guard

    local ext=$XDG_DATA_HOME/gnome-shell/extensions e
    mkdir -p "$ext" "$XDG_DATA_HOME/applications"
    ln -sfn "$ROOT/$UUID" "$ext/$UUID"
    ln -sfn "$ROOT/tests/$HELPER" "$ext/$HELPER"
    if [[ -n "$SUPER" ]]; then
        ln -sfn "$ROOT/tests/hanabi-falsa" "$ext/hanabi-extension@jeffshee.github.io"
        # Copia para no dejar gschemas.compiled en las fuentes. La activa e2e-super-esfuerzo.sh.
        cp -r "$ROOT/super-esfuerzo@ariot117.github.io" "$ext/"
        glib-compile-schemas --strict "$ext/super-esfuerzo@ariot117.github.io/schemas"
    fi
    # Extensiones ajenas: copia, el original solo se lee.
    for e in $AJENAS; do
        [[ -d "$REAL_HOME/.local/share/gnome-shell/extensions/$e" ]] && cp -r "$REAL_HOME/.local/share/gnome-shell/extensions/$e" "$ext/"
    done
    # App de prueba con id D-Bus válido, para el camino org.gtk.Notifications (el del portal).
    printf '[Desktop Entry]\nType=Application\nName=Firefox de prueba\nExec=true\nIcon=web-browser\n' \
        >"$XDG_DATA_HOME/applications/org.mensajes.firefox.desktop"

    gsettings set org.gnome.shell welcome-dialog-last-shown-version '999'
    gsettings set org.gnome.shell disable-user-extensions false
    gsettings set org.gnome.shell enabled-extensions "['$UUID', '$HELPER']"

    XDG_SESSION_TYPE=wayland gnome-shell --headless --wayland --no-x11 --virtual-monitor 1920x1080 \
        --wayland-display "$DISPLAY_NAME" >"$RUN/shell.log" 2>&1 &
    echo $! >"$RUN/shell.pid"

    for _ in $(seq 150); do
        gdbus call --session --dest org.mensajes.TestHelper --object-path /org/mensajes/TestHelper \
            --method org.mensajes.TestHelper.Eval "'1'" >/dev/null 2>&1 && return 0
        kill -0 "$(cat "$RUN/shell.pid")" 2>/dev/null || { echo "gnome-shell murió; ver $RUN/shell.log" >&2; exit 1; }
        sleep 0.2
    done
    echo "Tiempo agotado esperando org.gnome.Shell y el helper; ver $RUN/shell.log" >&2
    exit 1
}

case "${1:-}" in
    start) shift; start "$@" ;;
    stop) stop ;;
    env) exports ;;
    *) echo "Uso: $0 start [super] | stop | env" >&2; exit 2 ;;
esac
