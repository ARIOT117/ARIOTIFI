"""Emisor de notificaciones que sigue vivo (si el emisor desaparece, GNOME destruye su fuente).

Lee una orden JSON por línea, responde con una línea y apunta las señales en el archivo dado.
"""
import json
import sys

from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
log = open(sys.argv[1], 'a', buffering=1)

FDO = ('org.freedesktop.Notifications', '/org/freedesktop/Notifications', 'org.freedesktop.Notifications')
GTK = ('org.gtk.Notifications', '/org/gtk/Notifications', 'org.gtk.Notifications')


def llamar(destino, metodo, firma, args):
    r = bus.call_sync(*destino, metodo, GLib.Variant(firma, args), None, Gio.DBusCallFlags.NONE, 5000, None)
    return r.unpack()


bus.signal_subscribe(None, FDO[2], None, FDO[1], None, Gio.DBusSignalFlags.NONE,
                     lambda *a: print(a[4], *a[5].unpack(), file=log))


def orden(fuente, _cond):
    linea = fuente.readline()
    if not linea:
        bucle.quit()
        return False
    o = json.loads(linea)
    try:
        if 'cerrar' in o:
            llamar(FDO, 'CloseNotification', '(u)', (o['cerrar'],))
            print(o['cerrar'], flush=True)
        elif 'gtk' in o:
            llamar(GTK, 'AddNotification', '(ssa{sv})', (o['gtk'], o['id'], {
                'title': GLib.Variant('s', o['titulo']), 'body': GLib.Variant('s', o['cuerpo'])}))
            print(o['id'], flush=True)
        else:
            hints = {'desktop-entry': GLib.Variant('s', o['entrada'])} if o.get('entrada') else {}
            if o.get('transient'):
                hints['transient'] = GLib.Variant('b', True)
            print(llamar(FDO, 'Notify', '(susssasa{sv}i)', (
                o['app'], o.get('reemplaza', 0), '', o['titulo'], o['cuerpo'], o.get('acciones', ['default', 'Abrir']), hints, -1))[0],
                flush=True)
    except GLib.Error as e:
        print(f'ERROR {e.message}', flush=True)
    return True


bucle = GLib.MainLoop()
GLib.io_add_watch(sys.stdin, GLib.IO_IN | GLib.IO_HUP, orden)
bucle.run()
