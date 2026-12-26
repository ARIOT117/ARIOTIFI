#!/usr/bin/env bash
# Pruebas de extremo a extremo en una sesión aislada de GNOME Shell. Uso: tests/e2e.sh
set -uo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
SESSION=$ROOT/tests/session.sh
UUID=mensajes-reloj@ariot117.github.io
WEATHER=weatheroclock@CleoMenezesJr.github.io
TIMEOUT_EXT=notification-timeout@chlumskyvaclav.gmail.com
CAPTURAS=$ROOT/tests/capturas
PASS=0; FAIL=0; SKIP=0; WINPID=
RESUMEN=()
REAL_SID=${XDG_SESSION_ID:-$(loginctl show-user "$(id -u)" -p Display --value 2>/dev/null)}  # solo lectura
locked_hint() { [[ -n "$REAL_SID" ]] && loginctl show-session "$REAL_SID" -p LockedHint --value; }
REAL_LOCKED=$(locked_hint)

cleanup() {
    [[ -n "$WINPID" ]] && kill "$WINPID" 2>/dev/null
    [[ -n "${CLIENTE_PID:-}" ]] && kill "$CLIENTE_PID" 2>/dev/null
    "$SESSION" stop
}
trap cleanup EXIT
mkdir -p "$CAPTURAS"

summary() {
    echo; echo "===== RESUMEN ====="
    printf '%s\n' "${RESUMEN[@]}"
    echo "PASS=$PASS FAIL=$FAIL SKIP=$SKIP"
}
die() { echo "FAIL  $*" >&2; RESUMEN+=("FAIL  $*"); FAIL=$((FAIL+1)); summary; exit 1; }
ok() { echo "PASS  $1"; RESUMEN+=("PASS  $1"); PASS=$((PASS+1)); }
skip() { echo "SKIP  $1"; RESUMEN+=("SKIP  $1"); SKIP=$((SKIP+1)); }

# ev <expresión JS>: evalúa en el shell de prueba e imprime el resultado en JSON.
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
# espera <descripción> <expresión que devuelve true> [segundos]
espera() {
    local n=$((${3:-8} * 10)) got
    for _ in $(seq "$n"); do
        got=$(ev "$2" 2>&1); [[ "$got" == true ]] && { ok "$1"; return; }
        sleep 0.1
    done
    die "$1 (tiempo agotado; último valor: $got)"
}
shot() {
    gdbus call --session --dest org.mensajes.TestHelper --object-path /org/mensajes/TestHelper \
        --method org.mensajes.TestHelper.Screenshot "'$CAPTURAS/$1'" >/dev/null || die "captura $1"
    [[ -s "$CAPTURAS/$1" ]] || die "captura $1 vacía"
    ok "captura tests/capturas/$1"
}

# orden <json>: la manda al cliente D-Bus persistente y deja la respuesta en ID.
orden() {
    echo "$1" >&"${CLIENTE[1]}"
    read -r -t 8 ID <&"${CLIENTE[0]}" || die "el cliente no respondió a $1"
    [[ "$ID" != ERROR* ]] || die "D-Bus: $ID"
}
# notifica <app> <título> <cuerpo> [extra JSON, p. ej. '"acciones":["a","A"]']
notifica() {
    local entrada=
    [[ $1 == Firefox ]] && entrada=firefox_firefox
    orden "$(python3 -I -c 'import json,sys; a,t,c,e,x=sys.argv[1:]; o={"app":a,"titulo":t,"cuerpo":c,"entrada":e}; o.update(json.loads("{"+x+"}")); print(json.dumps(o))' "$1" "$2" "$3" "$entrada" "${4:-}")"
}

BOTON='Main.panel.statusArea.dateMenu'
CAJA='state.caja'
MSG='find("mensajes-reloj")'
TEXTO="(()=>{const m=$MSG;return m?m.get_children().slice(1).map(l=>l.text).join(\" | \"):null})()"
# Visible del todo: actor presente, opaco, sin desplazar, y el reloj fuera y transparente.
EN_BARRA="(()=>{const m=$MSG;return !!m&&m.mapped&&m.opacity===255&&m.translation_y===0&&$CAJA.opacity===0&&$CAJA.translation_y<0})()"
RELOJ="(!$MSG&&$CAJA.opacity===255&&$CAJA.translation_y===0)"
BANNER='(Main.messageTray._banner?.notification.title??null)'
EN_PANEL() { echo "Main.messageTray.getSources().flatMap(s=>s.notifications).some(n=>n.title==='$1')"; }
limpia() {
    act "limpiar notificaciones" "Main.messageTray.getSources().forEach(s=>s.destroy())"
    espera "${1:-limpieza}: barra con la hora y sin globo" "$RELOJ&&Main.messageTray._banner===null"
}
CLICK_REAL() {
    act "click real" "(()=>{const b=$1;const [x,y]=b.get_transformed_position();const [w,h]=b.get_transformed_size();const v=state.ptr??=global.stage.context.get_backend().get_default_seat().create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);v.notify_absolute_motion(Clutter.CURRENT_TIME,x+w/2,y+h/2);v.notify_button(Clutter.CURRENT_TIME,Clutter.BUTTON_PRIMARY,Clutter.ButtonState.PRESSED);v.notify_button(Clutter.CURRENT_TIME,Clutter.BUTTON_PRIMARY,Clutter.ButtonState.RELEASED);return 1})()"
}
# La caja original es la que tiene la clase clock-display-box, esté envuelta o no.
recuerda_caja() { act "recordar la caja original" "(state.caja=(a=>a.style_class==='clock-display-box'?a:a.get_first_child())($BOTON.get_first_child()),1)"; }

"$SESSION" start || die "no arrancó la sesión de prueba"
eval "$("$SESSION" env)"
[[ "$HOME" == "$ROOT/.test-run/home" && "$DBUS_SESSION_BUS_ADDRESS" == "$(cat "$ROOT/.test-run/bus-address")" ]] || die "el entorno no es el de prueba"
LOG=$ROOT/.test-run/shell.log
SENALES=$ROOT/.test-run/senales.log
coproc CLIENTE { python3 -u "$ROOT/tests/cliente.py" "$SENALES"; }
sleep 3
act "cerrar overview" "Main.overview.hide()"
espera "arranque: overview cerrado" "!Main.overview.visible"
espera "arranque: extensión activa" "Main.extensionManager.lookup('$UUID').state===1"
recuerda_caja
eq "arranque: la caja del reloj quedó envuelta" "$BOTON.get_first_child()!==$CAJA&&$CAJA.get_parent()===$BOTON.get_first_child()" true
ANCHO=$(ev "$BOTON.width")
eq "arranque: animaciones del shell activas" "St.Settings.get().enable_animations" true
shot reloj.png

# --- 1. Firefox
notifica Firefox "Ana López" "¿Comemos a las dos?"
espera "1: mensaje de Firefox en la barra, reloj oculto" "$EN_BARRA"
T0=$(date +%s.%N)
eq "1: texto" "$TEXTO" '"Ana López | ¿Comemos a las dos?"'
eq "1: la fuente es la app de Firefox" "Main.messageTray.getSources().find(s=>s.notifications.some(n=>n.title==='Ana López')).policy.id" '"firefox_firefox"'
eq "1: sin globo nativo" "Main.messageTray._banner===null" true
eq "1: el calendario sigue cerrado" "$BOTON.menu.isOpen" false
shot mensaje.png
espera "1: vuelve la hora" "$RELOJ" 8
DUR=$(python3 -I -c 'import sys; print(round(float(sys.argv[2])-float(sys.argv[1]),2))' "$T0" "$(date +%s.%N)")
python3 -I -c 'import sys; sys.exit(not 4.0 < float(sys.argv[1]) < 6.5)' "$DUR" && ok "1: duró unos 5 s ($DUR s)" || die "1: duró $DUR s"
eq "1: la notificación sigue en su fuente" "$(EN_PANEL 'Ana López')" true
eq "1: el botón recupera su ancho" "$BOTON.width" "$ANCHO"
limpia 1

# Media animación, con las animaciones frenadas.
act "frenar animaciones" "(St.Settings.get().slow_down_factor=12,1)"
notifica Firefox "Ana López" "A media animación"
sleep 0.7
eq "media animación: mensaje y reloj en movimiento" "$MSG.translation_y>0&&$CAJA.translation_y<0" true
shot animacion.png
act "velocidad normal" "(St.Settings.get().slow_down_factor=1,1)"
limpia animación

# --- 2. Discord, Otra, ZapZap
notifica Discord "Servidor" "hola desde Discord"
espera "2: mensaje de Discord en la barra" "$EN_BARRA&&Main.messageTray._banner===null"
espera "2: vuelve la hora" "$RELOJ" 8
eq "2: queda en el panel" "$(EN_PANEL Servidor)" true
limpia 2
for app in Otra ZapZap; do
    notifica "$app" "De $app" "globo normal"
    espera "2: $app usa el globo nativo" "$BANNER==='De $app'"
    eq "2: $app no toca la barra" "$RELOJ" true
    limpia "2 ($app)"
done

# --- 3. Clic real
: >"$SENALES"
notifica Firefox "Clic" "ábreme"; ID1=$ID
espera "3: mensaje visible" "$EN_BARRA"
CLICK_REAL "$MSG"
espera "3: el clic devuelve la hora" "$RELOJ" 2
sleep 0.5
grep -qx "ActionInvoked $ID1 default" "$SENALES" && ok "3: se emitió ActionInvoked default" || die "3: sin ActionInvoked default: $(cat "$SENALES")"
eq "3: el calendario sigue cerrado" "$BOTON.menu.isOpen" false
CLICK_REAL "$BOTON"
espera "3: clic en el reloj sin mensaje abre el calendario" "$BOTON.menu.isOpen" 3
act "cerrar calendario" "$BOTON.menu.close()"
limpia 3

# --- 4. Dos seguidos
notifica Firefox "Primero" "uno"
espera "4: primero visible" "$EN_BARRA"
sleep 3
notifica Discord "Segundo" "dos"
espera "4: queda solo el segundo" "$EN_BARRA&&$TEXTO==='Segundo | dos'&&$BOTON.get_first_child().get_n_children()===2"
sleep 3.2
eq "4: a los 6 s del primero el segundo sigue (cuenta desde el segundo)" "$EN_BARRA" true
espera "4: vuelve la hora" "$RELOJ" 5
eq "4: los dos quedan en el panel" "$(EN_PANEL Primero)&&$(EN_PANEL Segundo)" true
limpia 4

# Transitoria: al terminar el tiempo se destruye, igual que el globo nativo.
: >"$SENALES"
notifica Firefox "Pasajera" "se va" '"transient":true'; ID1=$ID
espera "transitoria: visible" "$EN_BARRA"
espera "transitoria: vuelve la hora" "$RELOJ" 8
eq "transitoria: ya no está en el panel" "$(EN_PANEL Pasajera)" false
sleep 0.3
grep -qx "NotificationClosed $ID1 1" "$SENALES" && ok "transitoria: se cerró como expirada" || die "transitoria: $(cat "$SENALES")"

# --- 5. No molestar y pantalla completa
gsettings set org.gnome.desktop.notifications show-banners false
sleep 0.5
notifica Firefox "Molesto" "no"
sleep 1
eq "5: con No molestar no aparece nada" "$RELOJ&&Main.messageTray._banner===null" true
eq "5: queda en el panel" "$(EN_PANEL Molesto)" true
gsettings set org.gnome.desktop.notifications show-banners true
limpia 5
gjs -m "$ROOT/tests/ventana.js" >"$ROOT/.test-run/ventana.log" 2>&1 &
WINPID=$!
WIN="global.get_window_actors().map(a=>a.meta_window).find(w=>w.title==='mensajes · prueba')"
espera "5: ventana de prueba" "!!($WIN)"
act "pantalla completa" "($WIN).make_fullscreen()"
espera "5: monitor en pantalla completa" "Main.layoutManager.primaryMonitor.inFullscreen"
notifica Firefox "En juego" "no"
sleep 1
eq "5: en pantalla completa no aparece" "$RELOJ&&Main.messageTray._banner===null" true
act "salir de pantalla completa" "($WIN).unmake_fullscreen()"
espera "5: fuera de pantalla completa" "!Main.layoutManager.primaryMonitor.inFullscreen"
sleep 1.5
eq "5: tampoco aparece al salir" "$RELOJ&&Main.messageTray._banner===null&&Main.messageTray.queueCount===0" true
eq "5: queda en el panel" "$(EN_PANEL 'En juego')" true
kill "$WINPID" 2>/dev/null; WINPID=
limpia 5

# --- 6. Botones
BOTONES='"acciones":["default","Abrir","responder","Responder"]'
notifica Discord "Llamada" "entrante" "$BOTONES"
espera "6: Discord con botones usa el globo nativo" "$BANNER==='Llamada'"
eq "6: la barra intacta" "$RELOJ" true
limpia 6
notifica Firefox "Web" "con botón" "$BOTONES"
espera "6: Firefox con botones va al reloj" "$EN_BARRA&&Main.messageTray._banner===null"
eq "6: el botón sigue en la notificación del panel" "Main.messageTray.getSources().flatMap(s=>s.notifications).find(n=>n.title==='Web').actions.length" 1
limpia 6

# --- Actualizaciones (mismo replaces_id): se decide con los botones nuevos, no con los viejos.
notifica Discord "Cambia" "sin botón"; ID1=$ID
espera "A: visible sin botones" "$EN_BARRA"
notifica Discord "Cambia" "con botón" "\"reemplaza\":$ID1,$BOTONES"
espera "A: al ganar un botón pasa al globo nativo y vuelve la hora" "$BANNER==='Cambia'&&$RELOJ" 3
limpia A
notifica Discord "Colgada" "entrante" "$BOTONES"; ID1=$ID
espera "B: con botón, globo nativo" "$BANNER==='Colgada'"
act "B: ocultar el globo" "(Main.messageTray._notificationExpired=true,Main.messageTray._updateState(),1)"
espera "B: globo oculto" "Main.messageTray._banner===null"
notifica Discord "Colgada" "perdida" "\"reemplaza\":$ID1"
espera "B: al perder el botón va al reloj" "$EN_BARRA&&Main.messageTray._banner===null&&$TEXTO==='Colgada | perdida'" 3
limpia B
notifica Firefox "Hilo" "uno"; ID1=$ID
espera "C: visible" "$EN_BARRA"
sleep 3
notifica Firefox "Hilo" "dos" "\"reemplaza\":$ID1"
espera "C: texto nuevo" "$EN_BARRA&&$TEXTO==='Hilo | dos'"
sleep 0.5
eq "C: una sola vez" "$BOTON.get_first_child().get_n_children()===2&&Main.messageTray.queueCount===0&&Main.messageTray._banner===null" true
sleep 2.7
eq "C: a los 6 s del primero sigue (cuenta desde la actualización)" "$EN_BARRA" true
espera "C: vuelve la hora" "$RELOJ" 5
sleep 1
eq "C: no reaparece" "$RELOJ&&Main.messageTray._banner===null" true
limpia C

# --- 7. Texto
notifica Firefox "Marcado" $'a &amp; <b>b</b>\nc'
espera "7: visible" "$EN_BARRA"
eq "7: marcado convertido a una línea" "$TEXTO" '"Marcado | a & b c"'
limpia 7
notifica Firefox "Largo" "$(printf 'palabra %.0s' $(seq 63))"
espera "7: visible (500 caracteres)" "$EN_BARRA"
eq "7: no pasa de 480 px" "$MSG.width<=480&&$BOTON.width<=520" true
eq "7: el cuerpo se corta con puntos suspensivos y el título no" "(()=>{const [t,c]=$MSG.get_children().slice(1).map(l=>l.clutter_text.get_layout().is_ellipsized());return !t&&c})()" true
shot largo.png
limpia 7
notifica Firefox "Roto" "5 < 6 & ya"
espera "7: visible (marcado roto)" "$EN_BARRA"
eq "7: marcado roto literal" "$TEXTO" '"Roto | 5 < 6 & ya"'
limpia 7
# Camino del portal (org.gtk.Notifications): sin marcado, se muestra literal.
orden '{"gtk":"org.mensajes.firefox","id":"a","titulo":"Portal","cuerpo":"a &amp; <b>"}'
espera "7: portal (GTK) va al reloj" "$EN_BARRA&&Main.messageTray._banner===null"
eq "7: sin useBodyMarkup, literal" "$TEXTO" '"Portal | a &amp; <b>"'
limpia 7

# --- 8. CloseNotification
notifica Discord "Cerrada" "adiós"; ID1=$ID
espera "8: visible" "$EN_BARRA"
orden "{\"cerrar\":$ID1}"
espera "8: CloseNotification devuelve la hora" "$RELOJ" 2

# --- 9. disable / enable
DESACTIVADA="($BOTON.get_first_child()===$CAJA&&$BOTON.get_n_children()===1&&$CAJA.opacity===255&&$CAJA.translation_y===0&&!$MSG)"
activa() { gnome-extensions enable "$1" || die "enable $1"; espera "$2: $1 activa" "Main.extensionManager.lookup('$1').state===1"; }
apaga() { gnome-extensions disable "$1" || die "disable $1"; espera "$2: $1 inactiva" "Main.extensionManager.lookup('$1').state===2"; }
notifica Firefox "Apagado" "con mensaje visible"
espera "9: visible antes de desactivar" "$EN_BARRA"
apaga $UUID 9
eq "9: caja original de vuelta como primer hijo, sin mensaje" "$DESACTIVADA" true
activa $UUID 9
notifica Firefox "Otra vez" "tras enable"
espera "9: enable de nuevo funciona" "$EN_BARRA"
limpia 9

if [[ -d "$XDG_DATA_HOME/gnome-shell/extensions/$WEATHER" ]]; then
    RELOJ_DENTRO="(a=>{for(;a;a=a.get_parent())if(a===$CAJA)return true;return false})($BOTON._clockDisplay)"
    for orden_apagado in "$WEATHER $UUID" "$UUID $WEATHER"; do
        read -r primero segundo <<<"$orden_apagado"
        P="9 Weather (apaga primero ${primero%@*})"
        activa $WEATHER "$P"
        sleep 1
        recuerda_caja
        notifica Firefox "Clima" "con Weather O'Clock"
        espera "$P: mensaje visible" "$EN_BARRA"
        eq "$P: el reloj de Weather está dentro de la caja" "$RELOJ_DENTRO&&$BOTON._clockDisplay.get_parent()!==$CAJA" true
        apaga "$primero" "$P"
        sleep 1
        apaga "$segundo" "$P"
        sleep 1
        eq "$P: barra original tras apagar ambas" "$DESACTIVADA&&$BOTON._clockDisplay.get_parent()===$CAJA" true
        activa $UUID "$P"
        recuerda_caja
        limpia "$P"
    done
    # Con las dos activas, mensaje completo y vuelta.
    activa $WEATHER "9 Weather"
    recuerda_caja
    notifica Discord "Clima" "ida y vuelta"
    espera "9 Weather: mensaje visible" "$EN_BARRA"
    espera "9 Weather: vuelve la hora" "$RELOJ" 8
    shot reloj-weather.png
    apaga $WEATHER "9 Weather"
    recuerda_caja
    limpia "9 Weather"
else
    skip "9: Weather O'Clock no está instalada"
fi

# --- 10. Notification Timeout
if [[ -d "$XDG_DATA_HOME/gnome-shell/extensions/$TIMEOUT_EXT" ]]; then
    activa $TIMEOUT_EXT 10
    notifica Firefox "Con timeout" "sigue igual"
    espera "10: mensaje en la barra, sin globo" "$EN_BARRA&&Main.messageTray._banner===null"
    sleep 3.5
    eq "10: sigue a los 3.5 s (no le afecta el tiempo de la otra)" "$EN_BARRA" true
    espera "10: vuelve la hora" "$RELOJ" 4
    eq "10: queda en el panel" "$(EN_PANEL 'Con timeout')" true
    apaga $TIMEOUT_EXT 10
    limpia 10
else
    skip "10: Notification Timeout no está instalada"
fi

# Bloqueo: GNOME desactiva la extensión con el mensaje en pantalla y la reactiva al desbloquear.
notifica Firefox "Bloqueo" "visible al bloquear"
espera "bloqueo: visible" "$EN_BARRA"
act "bloquear" "Main.screenShield.lock(false)"
espera "bloqueo: en unlock-dialog y extensión inactiva" "Main.sessionMode.currentMode==='unlock-dialog'&&Main.extensionManager.lookup('$UUID').state!==1" 10
eq "bloqueo: caja original de vuelta" "$DESACTIVADA" true
act "desbloquear" "Main.screenShield.deactivate(false)"
espera "bloqueo: reactivada al desbloquear" "Main.sessionMode.currentMode==='user'&&Main.extensionManager.lookup('$UUID').state===1" 10
recuerda_caja
limpia bloqueo

if [[ -n "$REAL_SID" ]]; then
    [[ "$(locked_hint)" == "$REAL_LOCKED" ]] && ok "LockedHint de la sesión real intacto ($REAL_LOCKED)" || die "la prueba alteró LockedHint de la sesión real"
else
    skip "no se pudo determinar la sesión real de logind"
fi

# --- 11. Registro
! grep -q "JS ERROR" "$LOG" && ok "11: shell.log sin JS ERROR" || die "11: $(grep -m3 -A8 'JS ERROR' "$LOG")"
! grep -qi "mensajes-reloj" "$LOG" && ok "11: shell.log no menciona la extensión" || die "11: $(grep -m5 -i mensajes-reloj "$LOG")"

summary
[[ $FAIL == 0 ]]
