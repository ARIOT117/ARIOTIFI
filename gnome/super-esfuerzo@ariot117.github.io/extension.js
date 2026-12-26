import Atk from 'gi://Atk';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const HANABI = 'hanabi-extension@jeffshee.github.io';
const CERRAR = ['firefox_firefox.desktop', 'brave_brave.desktop', 'io.github.ariot117.Spoty.desktop'];
const ENERGIA = 'net.hadess.PowerProfiles';

function energia(metodo, ...valor) {
    return new Promise((resolve, reject) => {
        Gio.DBus.system.call(ENERGIA, '/net/hadess/PowerProfiles', 'org.freedesktop.DBus.Properties', metodo,
            new GLib.Variant(valor.length ? '(ssv)' : '(ss)', [ENERGIA, 'ActiveProfile', ...valor]),
            null, Gio.DBusCallFlags.NONE, 5000, null, (bus, resultado) => {
                try {
                    resolve(bus.call_finish(resultado).recursiveUnpack());
                } catch (e) {
                    reject(e);
                }
            });
    });
}

// Sin servicio de energía todo lo demás sigue: '' significa "no se sabe".
async function leerEnergia() {
    try {
        return (await energia('Get'))[0];
    } catch (e) {
        console.warn(`Súper esfuerzo: sin servicio de energía (${e.message})`);
        return '';
    }
}

async function ponerEnergia(perfil) {
    try {
        await energia('Set', new GLib.Variant('s', perfil));
    } catch (e) {
        console.warn(`Súper esfuerzo: no se pudo poner la energía en ${perfil} (${e.message})`);
    }
}

function ajustesDeAvisos() {
    return new Gio.Settings({schema_id: 'org.gnome.desktop.notifications'});
}

function buscarApp(id) {
    const app = Shell.AppSystem.get_default().lookup_app(id);
    if (!app)
        console.warn(`Súper esfuerzo: no está instalada ${id}`);
    return app;
}

// El estado anterior se guarda completo antes de cambiar nada.
async function activar(ajustes) {
    // Repetirlo guardaría como anterior lo que puso Súper esfuerzo.
    if (ajustes.get_boolean('super-esfuerzo'))
        return;
    const perfil = await leerEnergia();
    const hanabi = Main.extensionManager.lookup(HANABI);
    const teniaHanabi = !!hanabi?.enabled;
    const avisos = ajustesDeAvisos();
    ajustes.set_string('energia-previa', perfil);
    ajustes.set_boolean('hanabi-previa', teniaHanabi);
    ajustes.set_boolean('avisos-previos', avisos.get_boolean('show-banners'));
    ajustes.set_boolean('super-esfuerzo', true);

    avisos.set_boolean('show-banners', false);
    await ponerEnergia('performance');
    CERRAR.forEach(id => buscarApp(id)?.request_quit());
    // ZapFast sigue en segundo plano al cerrar su ventana.
    buscarApp('zapfast.desktop')?.launch_action('quit', global.get_current_time(), -1);
    // Al final: GNOME reinicia las extensiones cargadas después de Hanabi, quizá esta.
    if (teniaHanabi)
        Main.extensionManager.disableExtension(HANABI);
    else if (!hanabi)
        console.warn('Súper esfuerzo: Hanabi no está instalada');
}

// Cada valor vuelve solo si sigue como lo dejó Súper esfuerzo.
async function restaurar(ajustes) {
    if (!ajustes.get_boolean('super-esfuerzo'))
        return;
    const perfil = ajustes.get_string('energia-previa');
    if (perfil && await leerEnergia() === 'performance')
        await ponerEnergia(perfil);
    const avisos = ajustesDeAvisos();
    if (!avisos.get_boolean('show-banners'))
        avisos.set_boolean('show-banners', ajustes.get_boolean('avisos-previos'));
    if (ajustes.get_boolean('hanabi-previa') && !Main.extensionManager.lookup(HANABI)?.enabled)
        Main.extensionManager.enableExtension(HANABI);
    ajustes.set_boolean('super-esfuerzo', false);
}

export default class SuperEsfuerzo extends Extension {
    enable() {
        const ajustes = this.getSettings();
        this._ajustes = ajustes;
        this._selector = new St.BoxLayout({
            name: 'super-esfuerzo',
            style_class: 'super-esfuerzo',
            x_expand: true,
            x_align: Clutter.ActorAlign.END,
            y_align: Clutter.ActorAlign.CENTER,
        });
        const botones = [
            ['Normal', 'Modo normal', restaurar],
            ['Súper esfuerzo', 'Modo Súper esfuerzo', activar],
        ].map(([texto, nombre, cambio]) => {
            const boton = new St.Button({
                style_class: 'button',
                label: texto,
                accessible_name: nombre,
                accessible_role: Atk.Role.RADIO_BUTTON,
                can_focus: true,
            });
            // En fila: un clic a media operación espera a que termine la anterior.
            boton.connect('clicked', () => {
                this._cola = Promise.resolve(this._cola)
                    .then(() => cambio(ajustes))
                    .catch(e => console.error(e, 'Súper esfuerzo'));
            });
            this._selector.add_child(boton);
            return boton;
        });
        const marcar = () => botones.forEach((boton, i) => {
            boton.checked = ajustes.get_boolean('super-esfuerzo') === (i === 1);
            if (boton.checked)
                boton.add_accessible_state(Atk.StateType.CHECKED);
            else
                boton.remove_accessible_state(Atk.StateType.CHECKED);
        });
        ajustes.connectObject('changed::super-esfuerzo', marcar, this);
        marcar();

        // La fila de "Limpiar".
        Main.panel.statusArea.dateMenu._messageList._clearButton.get_parent().add_child(this._selector);
    }

    // Solo quita la interfaz: el modo vive en los ajustes (bloqueo de pantalla, Hanabi).
    disable() {
        this._ajustes.disconnectObject(this);
        this._ajustes = null;
        this._selector.destroy();
        this._selector = null;
    }
}
