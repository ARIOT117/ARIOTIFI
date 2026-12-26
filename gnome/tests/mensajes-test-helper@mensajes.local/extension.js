// SOLO PRUEBAS. Nunca va dentro de la extensión real.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Shell from 'gi://Shell';
import Meta from 'gi://Meta';
import St from 'gi://St';
import Clutter from 'gi://Clutter';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

Gio._promisify(Shell.Screenshot.prototype, 'screenshot');

const XML = `<node><interface name="org.mensajes.TestHelper">
  <method name="Eval"><arg type="s" direction="in" name="code"/><arg type="b" direction="out" name="ok"/><arg type="s" direction="out" name="result"/></method>
  <method name="Screenshot"><arg type="s" direction="in" name="path"/><arg type="b" direction="out" name="ok"/></method>
</interface></node>`;

export default class TestHelper extends Extension {
    enable() {
        const find = (name, root = global.stage) => {
            if (root.name === name)
                return root;
            for (const c of root.get_children()) {
                const r = find(name, c);
                if (r)
                    return r;
            }
            return null;
        };
        const scope = {Main, Meta, Gio, GLib, St, Clutter, Shell, find, state: {}};
        const impl = {
            Eval(code) {
                try {
                    const fn = new Function(...Object.keys(scope), `return (${code});`);
                    const r = fn(...Object.values(scope));
                    return [true, JSON.stringify(r) ?? 'null'];
                } catch (e) {
                    return [false, String(e)];
                }
            },
            async ScreenshotAsync([path], invocation) {
                try {
                    const stream = Gio.File.new_for_path(path).replace(null, false, Gio.FileCreateFlags.NONE, null);
                    await new Shell.Screenshot().screenshot(false, stream);
                    stream.close(null);
                    invocation.return_value(new GLib.Variant('(b)', [true]));
                } catch (e) {
                    console.error(`TestHelper screenshot: ${e}`);
                    invocation.return_value(new GLib.Variant('(b)', [false]));
                }
            },
        };
        this._dbus = Gio.DBusExportedObject.wrapJSObject(XML, impl);
        this._dbus.export(Gio.DBus.session, '/org/mensajes/TestHelper');
        this._owner = Gio.DBus.session.own_name('org.mensajes.TestHelper', Gio.BusNameOwnerFlags.NONE, null, null);
    }

    disable() {
        Gio.bus_unown_name(this._owner);
        this._dbus.unexport();
    }
}
