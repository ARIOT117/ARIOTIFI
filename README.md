<div align="center">

# Spoty

**Reproductor de Spotify para GNOME, con letras que siguen la música y widget para el panel**

![Rust](https://img.shields.io/badge/Rust-000000?style=flat&logo=rust&logoColor=white)
![GTK 4.14 o más nuevo](https://img.shields.io/badge/GTK-4.14+-4A86CF?style=flat&logo=gtk&logoColor=white)
![GNOME 50 y 51](https://img.shields.io/badge/GNOME-50_%2F_51-4A86CF?style=flat&logo=gnome&logoColor=white)
![Fedora](https://img.shields.io/badge/Fedora-51A2DA?style=flat&logo=fedora&logoColor=white)
![Ubuntu](https://img.shields.io/badge/Ubuntu-E95420?style=flat&logo=ubuntu&logoColor=white)
![Licencia MIT](https://img.shields.io/badge/licencia-MIT-2ea44f?style=flat)

[Instalar](#instalar-y-quitar) · [Teclas](#teclas) · [Widget](#widget-del-panel) · [Reportar un error](https://github.com/ARIOT117/ARIOTIFI/issues)

</div>

---

![Sala con la letra encendida: la línea que suena va en blanco](docs/capturas/sala.png)

## Qué es

Un reproductor de Spotify hecho en Rust y GTK4. La ventana toma el color de la portada, la letra sigue la música y el panel tiene su propio widget. El audio lo pone Soloist, el reproductor oficial de Spotify, que corre como proceso aparte.

## Funciones

| Función | Qué hace |
| --- | --- |
| **Color de la portada** | El fondo y la luz de la ventana salen de los colores del disco que suena |
| **Letra sincronizada** | Sigue la canción línea por línea. Si no hay letra, el panel se cierra solo |
| **Colección** | Tus discos, listas y canciones guardadas en una repisa |
| **Buscar** | Con `/` desde cualquier pantalla; Enter reproduce |
| **Foco** | Portada y letra a pantalla completa |
| **Widget del panel** | Portada, pausa y siguiente en la barra de GNOME |
| **Poco consumo** | 142.4 MiB y 6.7 % de un núcleo sonando ([mediciones](#mediciones)) |

## Capturas

| | |
| --- | --- |
| ![Sala sin letra: la portada al centro y su luz en el fondo](docs/capturas/portada.png) | ![Colección: la repisa de discos](docs/capturas/coleccion.png) |
| **Sala.** La luz del fondo sale de los colores de la portada. | **Colección.** Tus discos y listas, con lo que suena arriba. |
| ![Buscar: resultados sobre la ventana oscurecida](docs/capturas/buscar.png) | ![Foco: portada y letra a pantalla completa](docs/capturas/foco.png) |
| **Buscar.** Con `/` desde cualquier lado; Enter reproduce. | **Foco.** Pantalla completa con `F11`. |

Son capturas de pantalla de la app corriendo en GNOME con la demostración (`cargo run -- --demo`): los discos, artistas y letras son inventados.

## Qué necesitas

- Linux con GNOME y una cuenta de Spotify Premium.
- Rust con `cargo` y los archivos de desarrollo de GTK 4.14 o más nuevo (`scripts/instalar.sh` avisa si falta algo):
  - Fedora: `sudo dnf install cargo gcc pkgconf-pkg-config gtk4-devel`
  - Ubuntu / Debian: `sudo apt install cargo gcc pkg-config libgtk-4-dev`
- Una clave de Soloist y una app personal en el panel de desarrolladores de Spotify; abajo se explica dónde va cada una.
- GNOME 50 o 51, solo para el widget del panel.

## Instalar y quitar

```sh
scripts/instalar-soloist.sh   # baja Soloist del sitio oficial de Spotify
scripts/instalar.sh           # compila e instala Spoty para tu usuario
scripts/instalar.sh --quitar  # quita Spoty; no toca tu sesión ni tu configuración
```

## Entrar a la cuenta

Son dos cosas distintas.

**Para que suene (Soloist).** Una sola vez, guarda tu clave de Soloist y abre Spoty:

```sh
~/.local/share/spoty/bin/soloist setup-api-key --data-dir ~/.local/share/spoty/soloist
```

Después, en la app de Spotify de tu teléfono, entra a la lista de dispositivos y elige «Spoty».

**Para ver tu música (biblioteca y búsqueda).** Registra una app personal en el panel de desarrolladores de Spotify con la dirección de regreso `http://127.0.0.1:8898/login`. Pon su identificador en `~/.config/spoty/settings.json`:

```json
{ "client_id": "tu-identificador" }
```

Luego abre Colección y pulsa «Entrar con Spotify». La sesión se guarda en el llavero del sistema.

## Widget del panel

Flower Music pone una píldora en el panel de GNOME con la portada, pausa y siguiente. Al pulsarla abre los controles completos; la portada o el título abren Spoty.

![Flower Music: píldora y controles](docs/capturas/widget.png)

```sh
widget/install.sh
```

Cierra sesión y vuelve a entrar para cargarlo. Más detalles en [`widget/README.md`](widget/README.md).

## Teclas

| Tecla | Qué hace |
| --- | --- |
| Espacio | Reproducir o pausar |
| `/` o `Ctrl+K` | Buscar; Enter reproduce, las flechas eligen |
| `L` | Mostrar u ocultar la letra (en la Sala y en Foco) |
| `↑` `↓` | Volumen (en la Sala; también la rueda sobre la portada) |
| `←` `→` `Inicio` `Fin` | Moverte por la canción, con la onda enfocada |
| `F11` | Foco, a pantalla completa |
| `Esc` | Cerrar Buscar, salir de Foco o volver a la repisa |
| `Alt+←` | Volver a la repisa |

Las teclas multimedia del teclado también funcionan. Cerrar la ventana detiene la música. Si la canción no tiene letra o es instrumental, el panel y el botón se cierran solos y vuelven con la siguiente que sí tenga.

## Actualizar Soloist

Cada versión de Soloist caduca a los 90 días. En la última semana Spoty lo avisa arriba, con un botón «Actualizar»; el cambio entra la siguiente vez que abras la app. Si ya caducó, el mismo botón lo actualiza y vuelve a arrancar. A mano: `scripts/instalar-soloist.sh`.

## Qué datos salen de tu equipo

- **Spotify:** la reproducción (Soloist), tu biblioteca, tus búsquedas, las portadas y la descarga de Soloist.
- **LRCLIB:** solo con la letra visible, el título, artista, álbum y duración de la canción. Si no la encuentra, pregunta sin el álbum; si así tampoco sale, o solo hay texto sin tiempos, busca por título y primer artista, y si hace falta y el título lleva un añadido al final (como "- En Vivo"), busca una vez más sin él. La letra empieza apagada.

## Mediciones

`scripts/medir.sh [segundos]` suma memoria (PSS) y CPU de Spoty y su Soloist; 60 segundos si no dices otra cosa. No toca ni manda nada.

Metas: menos de 250 MiB de PSS y nada de animación en pausa, minimizada u oculta.

| Fecha | Condición | PSS | CPU (de un núcleo) |
| --- | --- | --- | --- |
| 2026-12-26 | Sonando, sesión real, antes de los últimos ajustes | 217.6 MiB | 9.3 % |
| 2026-12-27 | En pausa, sesión real, 30 segundos | 140.2 MiB | 0.5 % |
| 2026-12-27 | Sonando, sesión real, letra encendida | 142.4 MiB | 6.7 % |
| 2026-12-27 | Sonando y minimizada, sesión real | 150.9 MiB | 1.3 % |

## Hecho con

| Tecnología | Para qué |
| --- | --- |
| Rust | Toda la app: sesión, biblioteca, letras y reproducción |
| GTK4 | La ventana y el dibujo de la luz, la onda y la flor |
| Soloist | El audio. Es el reproductor oficial de Spotify y corre aparte |
| LRCLIB | Las letras |
| GJS | El widget del panel |

```
src/          app: sesión, biblioteca, letras, colores y MPRIS
src/ui/       pantallas: Sala, Colección, Buscar y Foco
widget/       Flower Music, la extensión de GNOME
scripts/      instalar, actualizar Soloist y medir consumo
docs/         diseño y capturas
```

## Licencias y avisos

- Código bajo [licencia MIT](LICENSE), de Diego Esparza (ARIOT117).
- Proyecto personal, sin afiliación con Spotify. Spotify y su logotipo son marcas de Spotify AB.
- Soloist es de Spotify, tiene sus propios términos y no se redistribuye: se descarga del sitio oficial.
- Letras: [LRCLIB](https://lrclib.net).
- Avisos de terceros en [`NOTICE.md`](NOTICE.md). Las bibliotecas de Rust conservan sus licencias (ver `Cargo.lock`).

---

<div align="center">

<sub>Hecho por <a href="https://github.com/ARIOT117">Diego Esparza (ARIOT117)</a> · Chihuahua, México · <a href="https://ariot117.vercel.app">Portafolio</a></sub>

</div>
