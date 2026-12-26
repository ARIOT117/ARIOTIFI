import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Pango from 'gi://Pango';
import St from 'gi://St';

import {Extension, InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as MessageTray from 'resource:///org/gnome/shell/ui/messageTray.js';

const DURACION = 5000;
const ANIMACION = {duration: 250, mode: Clutter.AnimationMode.EASE_OUT_QUAD};
const APPS = /discord|firefox/i;

function nombresDeApp({source}) {
    // El título cuenta: una app puede llegar sin .desktop asociado.
    return [source.policy.id, source.app?.get_id(), source.title].filter(s => APPS.test(s ?? ''));
}

// Los botones mandan al globo normal (llamadas), salvo en Firefox: siguen en el panel.
function vaAlReloj(notificacion) {
    return notificacion.actions.length === 0 ||
        nombresDeApp(notificacion).some(s => /firefox/i.test(s));
}

function unaLinea(texto) {
    return (texto ?? '').replace(/\s+/g, ' ').trim();
}

function textoPlano(cuerpo, conMarcado) {
    if (conMarcado) {
        try {
            return Pango.parse_markup(cuerpo ?? '', -1, '')[2];
        } catch {
            // Marcado roto: se muestra tal cual.
        }
    }
    return cuerpo;
}

export default class MensajesReloj extends Extension {
    enable() {
        const boton = Main.panel.statusArea.dateMenu;
        // ButtonBox solo asigna espacio a su primer hijo: se envuelve la caja entera.
        this._caja = boton.get_first_child();
        this._alineacion = this._caja.x_align;
        this._envoltura = new St.Widget({
            layout_manager: new Clutter.BinLayout(),
            clip_to_allocation: true,
        });
        boton.replace_child(this._caja, this._envoltura);
        this._envoltura.add_child(this._caja);
        // Sin esto el reloj queda pegado a la izquierda mientras el mensaje ensancha el botón.
        this._caja.x_align = Clutter.ActorAlign.CENTER;

        this._pendientes = new Set();
        // Las que ya se mandaron al globo normal, con el botón que tenían al decidirlo.
        this._nativas = new Map();

        const extension = this;
        this._inyecciones = new InjectionManager();
        this._inyecciones.overrideMethod(MessageTray.MessageTray.prototype, '_updateState',
            original => function () {
                if (!this._bannerBlocked && Main.layoutManager.primaryMonitor)
                    extension._apartar(this);
                original.call(this);
                // La marca solo vale mientras siga en la cola: una actualización se decide de nuevo.
                for (const n of extension._nativas.keys()) {
                    if (!this._notificationQueue.includes(n))
                        extension._nativas.delete(n);
                }
            });
    }

    // Al actualizar un aviso, GNOME llama aquí antes de poner los botones nuevos: se decide en un idle.
    _apartar(bandeja) {
        const apartadas = bandeja._notificationQueue.filter(n => !n.acknowledged &&
            !(this._nativas.has(n) && this._nativas.get(n) === n.actions[0]) &&
            nombresDeApp(n).length > 0);
        if (!apartadas.length)
            return;
        bandeja._notificationQueue = bandeja._notificationQueue.filter(n => !apartadas.includes(n));
        bandeja.emit('queue-changed');
        apartadas.forEach(n => this._pendientes.add(n));
        this._idle ||= GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._idle = 0;
            this._decidir();
            return GLib.SOURCE_REMOVE;
        });
    }

    _decidir() {
        const bandeja = Main.messageTray;
        const bloqueada = bandeja._bannerBlocked || !Main.layoutManager.primaryMonitor;
        const nativas = [];
        for (const n of this._pendientes) {
            // Destruida o ya vista mientras esperaba.
            if (n.acknowledged || !n.source.notifications.includes(n))
                continue;
            if (bloqueada) {
                nativas.push(n);
            } else if (!vaAlReloj(n)) {
                this._nativas.set(n, n.actions[0]);
                nativas.push(n);
                if (n === this._notificacion)
                    this._volver();
            } else if (!bandeja._busy && !Main.layoutManager.primaryMonitor.inFullscreen &&
                       Main.sessionMode.hasNotifications) {
                this._mostrar(n);
            }
        }
        this._pendientes.clear();
        this._devolver(nativas);
    }

    _devolver(notificaciones) {
        if (!notificaciones.length)
            return;
        const bandeja = Main.messageTray;
        bandeja._notificationQueue.push(...notificaciones);
        bandeja._notificationQueue.sort((a, b) => b.urgency - a.urgency);
        bandeja.emit('queue-changed');
        bandeja._updateState();
    }

    disable() {
        this._inyecciones.clear();
        this._inyecciones = null;
        if (this._idle)
            GLib.source_remove(this._idle);
        this._idle = 0;
        // Sin el override: lo que faltaba por decidir lo muestra GNOME.
        this._devolver([...this._pendientes].filter(n => n.source.notifications.includes(n)));
        this._pendientes = null;
        this._nativas = null;
        this._soltar();
        this._actor?.destroy();
        this._actor = null;

        this._caja.remove_all_transitions();
        this._caja.set({opacity: 255, translation_y: 0, x_align: this._alineacion});
        this._envoltura.remove_child(this._caja);
        this._envoltura.get_parent().replace_child(this._envoltura, this._caja);
        this._envoltura.destroy();
        this._envoltura = null;
        this._caja = null;
    }

    _mostrar(notificacion) {
        const anterior = this._soltar();
        const alto = this._envoltura.height;
        if (this._actor)
            this._sacar(this._actor, alto);
        if (anterior !== notificacion)
            this._expirar(anterior);

        this._actor = this._crearActor(notificacion);
        this._actor.translation_y = alto;
        this._actor.opacity = 0;
        this._envoltura.add_child(this._actor);
        this._actor.ease({translation_y: 0, opacity: 255, ...ANIMACION});
        this._caja.ease({translation_y: -alto, opacity: 0, ...ANIMACION});

        this._notificacion = notificacion;
        notificacion.connectObject('destroy', () => {
            this._notificacion = null;
            this._volver();
        }, this);
        this._temporizador = GLib.timeout_add(GLib.PRIORITY_DEFAULT, DURACION, () => {
            this._temporizador = 0;
            this._expirar(this._volver());
            return GLib.SOURCE_REMOVE;
        });

        notificacion.acknowledged = true;
        notificacion.playSound();
    }

    _crearActor(notificacion) {
        const {source} = notificacion;
        const icono = source.app?.get_icon() ?? source.icon ?? notificacion.gicon;
        const actor = new St.BoxLayout({
            name: 'mensajes-reloj',
            style_class: 'mensajes-reloj',
            reactive: true,
            x_align: Clutter.ActorAlign.CENTER,
        });
        actor.add_child(new St.Icon({
            gicon: typeof icono === 'string' && icono ? Gio.Icon.new_for_string(icono) : icono || null,
            fallback_icon_name: 'chat-message-new-symbolic',
            y_align: Clutter.ActorAlign.CENTER,
        }));
        const cuerpo = textoPlano(notificacion.body, notificacion.useBodyMarkup);
        for (const [clase, texto] of [['titulo', notificacion.title], ['cuerpo', cuerpo]]) {
            const etiqueta = new St.Label({
                style_class: `mensajes-reloj-${clase}`,
                text: unaLinea(texto),
                y_align: Clutter.ActorAlign.CENTER,
            });
            etiqueta.clutter_text.ellipsize = Pango.EllipsizeMode.END;
            actor.add_child(etiqueta);
        }

        // Al presionar, para ganarle al gesto del botón que abre el calendario.
        const clic = new Clutter.ClickGesture();
        clic.set_recognize_on_press(true);
        clic.connect('recognize', () => {
            // Un actor que ya va de salida no debe activar nada.
            if (actor === this._actor)
                this._volver()?.activate();
        });
        actor.add_action(clic);
        return actor;
    }

    // Deja de atender la notificación en pantalla y la devuelve.
    _soltar() {
        if (this._temporizador)
            GLib.source_remove(this._temporizador);
        this._temporizador = 0;
        const notificacion = this._notificacion;
        notificacion?.disconnectObject(this);
        this._notificacion = null;
        return notificacion;
    }

    _sacar(actor, alto) {
        actor.reactive = false;
        actor.ease({
            translation_y: -alto,
            opacity: 0,
            ...ANIMACION,
            onComplete: () => actor.destroy(),
        });
    }

    // El mensaje sale por arriba y la hora vuelve desde abajo.
    _volver() {
        const notificacion = this._soltar();
        const alto = this._envoltura.height;
        if (this._actor)
            this._sacar(this._actor, alto);
        this._actor = null;
        this._caja.remove_all_transitions();
        this._caja.set({translation_y: alto, opacity: 0});
        this._caja.ease({translation_y: 0, opacity: 255, ...ANIMACION});
        return notificacion;
    }

    _expirar(notificacion) {
        if (notificacion?.isTransient)
            notificacion.destroy(MessageTray.NotificationDestroyedReason.EXPIRED);
    }
}
