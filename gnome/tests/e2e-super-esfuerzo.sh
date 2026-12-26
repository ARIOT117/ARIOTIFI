#!/usr/bin/env bash
# Pruebas de Súper esfuerzo en la sesión aislada. Uso: tests/e2e-super-esfuerzo.sh
set -uo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
SESSION=$ROOT/tests/session.sh
RUN=$ROOT/.test-run
UUID=super-esfuerzo@ariot117.github.io
HANABI=hanabi-extension@jeffshee.github.io
CAPTURAS=$ROOT/tests/capturas
PASS=0; FAIL=0
RESUMEN=()
declare -A PID

cleanup() {
    local p
    for p in $(jobs -p); do kill "$p" 2>/dev/null; done
    "$SESSION" stop
}
trap cleanup EXIT
mkdir -p "$CAPTURAS"

summary() {
    echo; echo "===== RESUMEN ====="
    printf '%s\n' "${RESUMEN[@]}"
    echo "PASS=$PASS FAIL=$FAIL"
}
die() { echo "FAIL  $*" >&2; RESUMEN+=("FAIL  $*"); FAIL=$((FAIL+1)); summary; exit 1; }
ok() { echo "PASS  $1"; RESUMEN+=("PASS  $1"); PASS=$((PASS+1)); }

ev() {
    local e=${1//\\/\\\\}; e=${e//\'/\\\'}
    local out
    out=$(gdbus call --session --dest org.mensajes.TestHelper --object-path /org/mensajes/TestHelper \
        --method org.mensajes.TestHelper.Eval "'$e'" 2>&1) || { echo "gdbus: $out"; return 2; }
    python3 -I -c 'import ast,re,sys; t=ast.literal_eval(re.sub(r"^\((true|false),", lambda m: "("+m.group(1).capitalize()+",", sys.stdin.read())); print(t[1]); sys.exit(0 if t[0] else 1)' <<<"$out"
}
act() { ev "$2" >/dev/null || die "$1 (la expresión falló: $2)"; }
eq() {
    local got; got=$(ev "$2")
    [[ "$got" == "$3" ]] || die "$1 (esperado $3, obtenido $got)"
    ok "$1"
}
espera() {
    local n=$((${3:-8} * 10)) got
    for _ in $(seq "$n"); do
        got=$(ev "$2" 2>&1); [[ "$got" == true ]] && { ok "$1"; return; }
        sleep 0.1
    done
    die "$1 (tiempo agotado; último valor: $got)"
}
shot() {
    sleep 0.6
    gdbus call --session --dest org.mensajes.TestHelper --object-path /org/mensajes/TestHelper \
        --method org.mensajes.TestHelper.Screenshot "'$CAPTURAS/$1'" >/dev/null || die "captura $1"
    [[ -s "$CAPTURAS/$1" ]] || die "captura $1 vacía"
    ok "captura tests/capturas/$1"
}

LISTA='Main.panel.statusArea.dateMenu._messageList'
LIMPIAR="$LISTA._clearButton"
FILA="$LIMPIAR.get_parent()"
SEL='find("super-esfuerzo")'
NORMAL="$SEL.get_children()[0]"
SUPER="$SEL.get_children()[1]"
MENU='Main.panel.statusArea.dateMenu.menu'
HAY="Main.messageTray.getSources().flatMap(s=>s.notifications).length"
activa_ext() { echo "Main.extensionManager.lookup('$1').state===1"; }

CLICK() {
    act "click real" "(()=>{const b=$1;const [x,y]=b.get_transformed_position();const [w,h]=b.get_transformed_size();const v=state.ptr;v.notify_absolute_motion(Clutter.CURRENT_TIME,x+w/2,y+h/2);for(let i=0;i<${2:-1};i++){v.notify_button(Clutter.CURRENT_TIME,Clutter.BUTTON_PRIMARY,Clutter.ButtonState.PRESSED);v.notify_button(Clutter.CURRENT_TIME,Clutter.BUTTON_PRIMARY,Clutter.ButtonState.RELEASED)}return 1})()"
}
TECLA() {
    act "tecla $1" "(()=>{const v=state.kbd??=global.stage.context.get_backend().get_default_seat().create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);v.notify_keyval(Clutter.CURRENT_TIME,Clutter.KEY_$1,Clutter.KeyState.PRESSED);v.notify_keyval(Clutter.CURRENT_TIME,Clutter.KEY_$1,Clutter.KeyState.RELEASED);return 1})()"
}

# --- energía falsa en el bus del sistema de prueba
perfil_dbus() {
    gdbus call --address "$(cat "$RUN/sysbus-address")" --dest net.hadess.PowerProfiles --object-path /net/hadess/PowerProfiles \
        --method "org.freedesktop.DBus.Properties.$1" net.hadess.PowerProfiles ActiveProfile "${@:2}"
}
perfil() { perfil_dbus Get | sed "s/.*<'\(.*\)'>.*/\1/"; }
pon_perfil() { perfil_dbus Set "<'$1'>" >/dev/null || die "no se pudo poner $1"; }
avisos() { gsettings get org.gnome.desktop.notifications show-banners; }
pon_avisos() { gsettings set org.gnome.desktop.notifications show-banners "$1"; }
guardado() { GSETTINGS_SCHEMA_DIR="$XDG_DATA_HOME/gnome-shell/extensions/$UUID/schemas" gsettings get org.gnome.shell.extensions.super-esfuerzo "$1"; }
igual() { [[ "$2" == "$3" ]] || die "$1 (esperado $3, obtenido $2)"; ok "$1"; }

hanabi() {
    gnome-extensions "$1" "$HANABI" || die "hanabi $1"
    local s=1; [[ $1 == disable ]] && s=2
    for _ in $(seq 50); do [[ "$(ev "Main.extensionManager.lookup('$HANABI').state")" == "$s" ]] && return; sleep 0.1; done
    die "hanabi $1 no surtió efecto"
}
HANABI_ON=$(activa_ext $HANABI)

# modo <Super|Normal>: pulsa el botón con el calendario abierto y espera a que termine.
modo() {
    local b=$NORMAL v=false
    [[ $1 == Super ]] && { b=$SUPER; v=true; }
    act "abrir calendario" "($MENU.open(),1)"
    sleep 0.4
    CLICK "$b"
    for _ in $(seq 80); do [[ "$(guardado super-esfuerzo)" == "$v" ]] && break; sleep 0.1; done
    [[ "$(guardado super-esfuerzo)" == "$v" ]] || die "no cambió a modo $1"
    sleep 0.7   # lo que sigue al guardado: energía, apps, Hanabi
}
comprueba() { # <prueba> <perfil> <avisos> <hanabi true|false>
    igual "$1: energía $2" "$(perfil)" "$2"
    igual "$1: avisos $3" "$(avisos)" "$3"
    eq "$1: Hanabi encendida=$4" "$HANABI_ON" "$4"
}

abre_app() { # <id> [archivo de salida]
    gjs -m "$ROOT/tests/app-falsa.js" "$@" >>"$RUN/apps.log" 2>&1 &
    PID[$1]=$!
    espera "ventana de $1" "global.get_window_actors().some(a=>a.meta_window.title==='$1')"
}
viva() { kill -0 "${PID[$1]}" 2>/dev/null; }
muerta() { for _ in $(seq 50); do viva "$1" || return 0; sleep 0.1; done; return 1; }

"$SESSION" start super || die "no arrancó la sesión de prueba"
eval "$("$SESSION" env)"
[[ "$HOME" == "$RUN/home" && "$DBUS_SESSION_BUS_ADDRESS" == "$(cat "$RUN/bus-address")" ]] || die "el entorno no es el de prueba"
LOG=$RUN/shell.log
igual "aislamiento: el shell usa el bus del sistema de prueba" \
    "$(tr '\0' '\n' </proc/"$(cat "$RUN/shell.pid")"/environ | sed -n 's/^DBUS_SYSTEM_BUS_ADDRESS=//p')" "$(cat "$RUN/sysbus-address")"
DBUS_SYSTEM_BUS_ADDRESS=$(cat "$RUN/sysbus-address") python3 "$ROOT/tests/energia-falsa.py" balanced 2>"$RUN/energia.log" &
ENERGIA_PID=$!

# Apps falsas: ningún Exec llama a programas reales.
APPS="$XDG_DATA_HOME/applications"
for id in firefox_firefox brave_brave io.github.ariot117.Spoty discord; do
    printf '[Desktop Entry]\nType=Application\nName=%s falsa\nExec=true\n' "$id" >"$APPS/$id.desktop"
done
printf '#!/bin/sh\necho quit >>"%s/apps.log"\ntouch "%s/zapfast-salir"\n' "$RUN" "$RUN" >"$HOME/zapfast-quit"
chmod +x "$HOME/zapfast-quit"
printf '[Desktop Entry]\nType=Application\nName=ZapFast falsa\nExec=true\nActions=quit;\n\n[Desktop Action quit]\nName=Quit\nExec="%s"\n' "$HOME/zapfast-quit" >"$APPS/zapfast.desktop"
: >"$RUN/apps.log"

sleep 3
# Un puntero virtual nuevo nace en la esquina activa y abre Actividades: se crea y se aparta antes de cerrar la vista.
act "crear puntero" "(state.ptr=global.stage.context.get_backend().get_default_seat().create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE),1)"
sleep 0.3
act "apartar puntero" "(state.ptr.notify_absolute_motion(Clutter.CURRENT_TIME,200,500),1)"
sleep 0.5
act "cerrar overview" "Main.overview.hide()"
espera "arranque: overview cerrado" "!Main.overview.visible"
# Sin logind en el bus de prueba, GNOME avisa que no puede bloquear: fuera.
sleep 1
act "quitar avisos del arranque" "(Main.messageTray.getSources().forEach(s=>s.destroy()),1)"
act "recordar la fila original" "(state.n=$FILA.get_n_children(),1)"
gnome-extensions enable $UUID || die "enable $UUID"
espera "arranque: extensión activa" "$(activa_ext $UUID)"
espera "arranque: apps falsas reconocidas" "['firefox_firefox','brave_brave','io.github.ariot117.Spoty','zapfast'].every(i=>!!Shell.AppSystem.get_default().lookup_app(i+'.desktop'))"

# --- 1. Interfaz
DERECHA="(()=>{const [fx]=$FILA.get_transformed_position(),[sx]=$SEL.get_transformed_position();return Math.abs(fx+$FILA.width-(sx+$SEL.width)-12)<=1})()"
SIN_PISAR="(()=>{const r=a=>{const [x,y]=a.get_transformed_position(),[w,h]=a.get_transformed_size();return {x,y,w,h}};const a=r($SEL),b=r($LISTA._placeholder);return !$LISTA._placeholder.visible||a.y>=b.y+b.h||b.y>=a.y+a.h})()"
CABE="$SEL.width>=$SEL.get_preferred_width(-1)[1]&&$SEL.get_children().every(b=>!(b.get_child().clutter_text??b.get_child()).get_layout().is_ellipsized())"
act "abrir calendario" "($MENU.open(),1)"
sleep 0.5
eq "1: a la derecha de la fila (sin notificaciones)" "$DERECHA" true
eq "1: el aviso de 'Sin notificaciones' no lo tapa" "$SIN_PISAR" true
eq "1: cabe sin cortarse" "$CABE" true
eq "1: Normal resaltado al inicio" "$NORMAL.checked&&!$SUPER.checked" true
eq "1: nombres accesibles" "$SEL.get_children().map(b=>b.accessible_name).join('|')" '"Modo normal|Modo Súper esfuerzo"'
MARCADOS="$SEL.get_children().map(b=>b.get_accessible().ref_state_set().contains_state(imports.gi.Atk.StateType.CHECKED)).join()"
eq "1: estado accesible marcado" "$MARCADOS" '"true,false"'
shot super-normal-sin-avisos.png
act "avisos de prueba" "(Main.notify('Aviso de prueba','Con una notificación en la lista'),Main.notify('Otro aviso','cuerpo'),1)"
espera "1: con notificaciones aparece Limpiar" "$LIMPIAR.visible"
sleep 0.5
eq "1: a la derecha de la fila (con notificaciones)" "$DERECHA&&$CABE" true
eq "1: no se encima con Limpiar" "$LIMPIAR.get_transformed_position()[0]+$LIMPIAR.width<=$SEL.get_transformed_position()[0]" true
shot super-normal-con-avisos.png

# Teclado
pon_avisos true
act "foco en Limpiar" "($LIMPIAR.grab_key_focus(),1)"
TECLA Tab
espera "teclado: Tab llega a Normal" "global.stage.key_focus===$NORMAL" 3
TECLA Tab
espera "teclado: Tab llega a Súper esfuerzo" "global.stage.key_focus===$SUPER" 3
TECLA Return
espera "teclado: Enter activa Súper esfuerzo" "$SUPER.checked&&!$NORMAL.checked" 3
eq "teclado: estado accesible marcado" "$MARCADOS" '"false,true"'
shot super-activo-con-avisos.png
TECLA ISO_Left_Tab
act "asegurar foco en Normal" "($NORMAL.grab_key_focus(),1)"
TECLA space
espera "teclado: Espacio vuelve a Normal" "$NORMAL.checked" 3
CLICK "$LIMPIAR"
espera "1: Limpiar sigue funcionando" "$HAY===0&&!$LIMPIAR.visible"
modo Super
espera "selector resaltado en Súper esfuerzo" "$SUPER.checked"
eq "captura sin avisos ni vista de actividades" "$HAY===0&&!Main.overview.visible" true
shot super-activo-sin-avisos.png
modo Normal

# --- 2 y 3. Ida y vuelta
rm -f "$RUN/zapfast-salir"; : >"$RUN/apps.log"   # los pasos de arriba ya llamaron a quit
pon_perfil balanced; pon_avisos true; hanabi enable
for a in firefox_firefox brave_brave io.github.ariot117.Spoty discord; do abre_app "$a"; done
abre_app zapfast "$RUN/zapfast-salir"
modo Super
comprueba 2 performance false false
for a in firefox_firefox brave_brave io.github.ariot117.Spoty; do
    muerta "$a" && grep -qx "cierre $a" "$RUN/apps.log" && ok "2: $a recibió cierre normal y terminó" || die "2: $a no se cerró: $(cat "$RUN/apps.log")"
done
muerta zapfast && grep -qx quit "$RUN/apps.log" && ok "2: ZapFast terminó con su acción quit" || die "2: ZapFast sigue: $(cat "$RUN/apps.log")"
viva discord && ! grep -qx "cierre discord" "$RUN/apps.log" && ok "2: la quinta app sigue abierta" || die "2: se cerró la quinta app"
modo Normal
comprueba "3 (balanced/true/encendida)" balanced true true

# ZapFast en segundo plano, sin ventana.
rm -f "$RUN/zapfast-salir"; : >"$RUN/apps.log"
abre_app zapfast "$RUN/zapfast-salir"
act "cerrar su ventana" "global.get_window_actors().map(a=>a.meta_window).find(w=>w.title==='zapfast').delete(0)"
espera "ZapFast sin ventana" "!global.get_window_actors().some(a=>a.meta_window.title==='zapfast')"
viva zapfast || die "la ZapFast falsa no quedó en segundo plano"
pon_perfil power-saver; pon_avisos false; hanabi disable
modo Super
muerta zapfast && ok "2: ZapFast en segundo plano también termina" || die "2: ZapFast sin ventana sigue"
comprueba "3 (super)" performance false false
modo Normal
comprueba "3 (power-saver/false/apagada)" power-saver false false

# --- 4. Cambios a mano
pon_perfil balanced; pon_avisos true; hanabi enable
modo Super
pon_perfil power-saver; pon_avisos true; hanabi enable
modo Normal
comprueba "4 (a mano)" power-saver true true
pon_perfil balanced; pon_avisos false
modo Super
pon_perfil balanced
modo Normal
comprueba "4 (solo energía a mano)" balanced false true

# --- 5. Doble clic
pon_perfil balanced; pon_avisos true; hanabi enable
act "abrir calendario" "($MENU.open(),1)"; sleep 0.4
CLICK "$SUPER" 2
sleep 1.5
CLICK "$SUPER"
sleep 1
igual "5: conserva la energía anterior" "$(guardado energia-previa)" "'balanced'"
igual "5: conserva los avisos anteriores" "$(guardado avisos-previos)" true
igual "5: conserva Hanabi anterior" "$(guardado hanabi-previa)" true
modo Normal
comprueba 5 balanced true true

# --- 6. Orden de carga
ORDEN="(o=>o.indexOf('$HANABI')<o.indexOf('$UUID'))(Main.extensionManager._extensionOrder)"
UNO="(c=>{let n=0;const f=a=>{if(a.name==='super-esfuerzo')n++;a.get_children().forEach(f)};f(global.stage);return n===1&&c.get_n_children()===state.n+1})($FILA)"
for caso in antes despues; do
    hanabi disable
    if [[ $caso == antes ]]; then
        gnome-extensions disable $UUID; espera "6: apagada para reordenar" "!($(activa_ext $UUID))"
        hanabi enable
        gnome-extensions enable $UUID; espera "6: encendida después de Hanabi" "$(activa_ext $UUID)"
    else
        hanabi enable
    fi
    eq "6: Hanabi cargada $caso" "$ORDEN" "$([[ $caso == antes ]] && echo true || echo false)"
    act "recordar selector" "(state.sel=$SEL,1)"
    modo Super
    comprueba "6 ($caso, ida)" performance false false
    eq "6 ($caso): GNOME reinició la nuestra solo si cargó después de Hanabi" "$SEL!==state.sel" "$([[ $caso == antes ]] && echo true || echo false)"
    eq "6 ($caso): un solo selector, en Súper esfuerzo" "$UNO&&$SUPER.checked" true
    modo Normal
    comprueba "6 ($caso, vuelta)" balanced true true
    eq "6 ($caso): un solo selector, en Normal" "$UNO&&$NORMAL.checked" true
    # Cuatro pulsaciones seguidas, sin esperar a que GNOME termine de apagar Hanabi.
    act "clics alternados" "((s,n)=>{[s,n,s,n].forEach(b=>b.emit('clicked',0));return 1})($SUPER,$NORMAL)"
    sleep 2.5
    comprueba "6 ($caso, clics alternados)" balanced true true
    eq "6 ($caso, clics alternados): un solo selector, en Normal" "$UNO&&$NORMAL.checked" true
done

# --- 7. disable / enable
modo Super
gnome-extensions disable $UUID
espera "7: inactiva" "!($(activa_ext $UUID))"
eq "7: la fila queda como la original" "!$SEL&&$FILA.get_n_children()===state.n" true
comprueba "7 (deshabilitada no restaura)" performance false false
gnome-extensions enable $UUID
espera "7: activa" "$(activa_ext $UUID)"
eq "7: conserva el modo" "$SUPER.checked&&!$NORMAL.checked" true
igual "7: conserva el estado anterior" "$(guardado energia-previa)" "'balanced'"
modo Normal
comprueba 7 balanced true true

# --- 8. Sin servicio de energía y sin Hanabi
kill "$ENERGIA_PID"; wait "$ENERGIA_PID" 2>/dev/null
abre_app brave_brave
modo Super
muerta brave_brave && ok "8 sin energía: cierra las apps" || die "8: brave sigue"
igual "8 sin energía: avisos apagados" "$(avisos)" false
eq "8 sin energía: Hanabi apagada" "$HANABI_ON" false
modo Normal
igual "8 sin energía: avisos de vuelta" "$(avisos)" true
eq "8 sin energía: Hanabi de vuelta" "$HANABI_ON" true
grep -q "sin servicio de energía" "$LOG" && ok "8: el fallo de energía queda registrado" || die "8: sin registro"
DBUS_SYSTEM_BUS_ADDRESS=$(cat "$RUN/sysbus-address") python3 "$ROOT/tests/energia-falsa.py" balanced 2>>"$RUN/energia.log" &
sleep 1
act "quitar Hanabi" "(Main.extensionManager.unloadExtension(Main.extensionManager.lookup('$HANABI')),1)"
espera "8: Hanabi ausente" "!Main.extensionManager.lookup('$HANABI')"
modo Super
igual "8 sin Hanabi: energía" "$(perfil)" performance
igual "8 sin Hanabi: avisos" "$(avisos)" false
modo Normal
igual "8 sin Hanabi: energía de vuelta" "$(perfil)" balanced
igual "8 sin Hanabi: avisos de vuelta" "$(avisos)" true

! grep -q "JS ERROR" "$LOG" && ok "shell.log sin JS ERROR" || die "$(grep -m3 -A8 'JS ERROR' "$LOG")"

summary
[[ $FAIL == 0 ]]
