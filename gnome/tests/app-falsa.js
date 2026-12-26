// Ventana que se hace pasar por una app: gjs -m app-falsa.js <app_id> [archivo-de-salida]
// Con archivo de salida imita a ZapFast: cerrar la ventana solo la oculta.
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';
import System from 'system';

const [id, salir] = System.programArgs;
GLib.set_prgname(id);
Gtk.init();
const bucle = new GLib.MainLoop(null, false);
const ventana = new Gtk.Window({title: id});
ventana.connect('close-request', () => {
    print(`cierre ${id}`);
    if (salir)
        ventana.set_visible(false);
    else
        bucle.quit();
    return !!salir;
});
if (salir) {
    GLib.timeout_add(GLib.PRIORITY_DEFAULT, 100, () => {
        if (GLib.file_test(salir, GLib.FileTest.EXISTS))
            bucle.quit();
        return GLib.SOURCE_CONTINUE;
    });
}
ventana.present();
bucle.run();
