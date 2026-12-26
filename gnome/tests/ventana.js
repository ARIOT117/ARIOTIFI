// Ventana de prueba para el caso de pantalla completa.
import Gtk from 'gi://Gtk?version=4.0';

const app = new Gtk.Application({application_id: 'org.mensajes.Ventana'});
app.connect('activate', () => {
    const win = new Gtk.ApplicationWindow({application: app, title: 'mensajes · prueba'});
    win.present();
});
app.run([]);
