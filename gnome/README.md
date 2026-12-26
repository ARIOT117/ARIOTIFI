# Extensiones para el panel de GNOME

Dos extensiones independientes para GNOME Shell 50: **Mensajes en el reloj** y **Súper esfuerzo**. No necesitan Spotify ni Flower Music. Los comandos se ejecutan desde esta carpeta (`cd gnome`).

![Selector Normal / Súper esfuerzo en el panel del reloj](../docs/capturas/gnome/super-esfuerzo.png)

## Mensajes en el reloj

Extensión de GNOME Shell 50. Cuando llega una notificación de Firefox o de Discord, sube desde abajo, ocupa 5 segundos el lugar de la fecha y la hora, y la hora vuelve.

- Un clic sobre el mensaje lo abre. Si no lo tocas, queda en el panel del calendario.
- El globo normal de esas dos apps ya no sale. Las demás (WhatsApp de escritorio incluido, por ahora) siguen igual.
- Con No molestar o pantalla completa no aparece.
- Una notificación de Discord con botones (una llamada) usa el globo normal. Las de Firefox van siempre al reloj; sus botones están en el panel.

### Instalar

```sh
cp -r mensajes-reloj@ariot117.github.io ~/.local/share/gnome-shell/extensions/
```

Cierra sesión y vuelve a entrar (en Wayland GNOME no ve extensiones nuevas hasta entonces) y actívala:

```sh
gnome-extensions enable mensajes-reloj@ariot117.github.io
```

### Desinstalar

```sh
gnome-extensions uninstall mensajes-reloj@ariot117.github.io
```

### Probar

```sh
tests/e2e.sh
```

Arranca un GNOME Shell aislado y sin pantalla, con su propio HOME y bus D-Bus; no toca tu sesión. Deja capturas en `tests/capturas/`.

## Súper esfuerzo

Extensión aparte. En el panel del reloj, a la derecha de "Limpiar", hay un selector `Normal | Súper esfuerzo`.

- Súper esfuerzo pone la energía en rendimiento, apaga Hanabi y los globos de aviso, y pide cerrar Firefox, Brave, Spoty y ZapFast (nunca a la fuerza).
- Normal devuelve energía, Hanabi y avisos a como estaban. Lo que hayas cambiado a mano se queda, y no reabre programas.
- Antes de desinstalarla o apagarla, vuelve a Normal: si no, nada se restaura.

### Instalar

Los esquemas tienen que ir compilados:

```sh
cp -r super-esfuerzo@ariot117.github.io ~/.local/share/gnome-shell/extensions/
glib-compile-schemas ~/.local/share/gnome-shell/extensions/super-esfuerzo@ariot117.github.io/schemas
```

Cierra sesión, vuelve a entrar y actívala con `gnome-extensions enable super-esfuerzo@ariot117.github.io`.

### Probar

```sh
tests/e2e-super-esfuerzo.sh
```

Usa apps, Hanabi y servicio de energía falsos, con un bus del sistema privado.
