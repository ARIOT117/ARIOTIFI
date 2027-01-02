# Flower Music

Widget de música para el panel de GNOME 50 o 51: una píldora con portada, pausa y siguiente, y un desplegable con artista, progreso y controles.

Funciona con cualquier reproductor que use MPRIS. Si hay varios abiertos, prefiere Spoty, después Spotify y luego el que esté sonando.

## Instalar

Desde la raíz del repositorio:

```sh
widget/install.sh --check   # revisa la versión de GNOME sin cambiar nada
widget/install.sh
```

Cierra sesión y vuelve a entrar. Si no aparece:

```sh
gnome-extensions enable flower-music@ariot117
```

El instalador guarda la versión anterior y apaga la extensión Media Controls, si la tienes, para que no salgan dos controles.

## Volver atrás

```sh
widget/restore.sh ~/.local/state/spoty/widget-backups/FECHA   # la carpeta que indicó el instalador
gnome-extensions disable flower-music@ariot117                # solo apagarlo
```

## Consumo

Con el menú cerrado solo se mueve la portada de la píldora, unas 10 veces por segundo y nada más mientras suena. Abierto se dibuja a unos 30 cuadros por segundo; en pausa se detiene. Respeta la opción de GNOME para reducir animaciones y guarda como máximo 10 portadas.
