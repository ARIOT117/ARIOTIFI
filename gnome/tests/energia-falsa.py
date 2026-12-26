"""net.hadess.PowerProfiles falso para el bus del sistema DE PRUEBA. Uso: energia-falsa.py <perfil inicial>"""
import os
import sys

from gi.repository import Gio, GLib

if 'mensajes-test' not in os.environ.get('XDG_SESSION_ID', ''):
    sys.exit('GUARDA: fuera de la sesión de prueba')

XML = """<node><interface name="net.hadess.PowerProfiles">
  <property name="ActiveProfile" type="s" access="readwrite"/>
</interface></node>"""
perfil = sys.argv[1]


def leer(*_):
    return GLib.Variant('s', perfil)


def escribir(_c, _s, _p, _i, _n, valor):
    global perfil
    perfil = valor.unpack()
    return True


bus = Gio.bus_get_sync(Gio.BusType.SYSTEM)
bus.register_object('/net/hadess/PowerProfiles', Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], None, leer, escribir)
Gio.bus_own_name_on_connection(bus, 'net.hadess.PowerProfiles', Gio.BusNameOwnerFlags.NONE, None, None)
GLib.MainLoop().run()
