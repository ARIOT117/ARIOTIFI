# Spoty

Reproductor personal de Spotify para GNOME, hecho en Rust y GTK4. El audio lo pone Soloist, el reproductor oficial de Spotify, que corre como proceso aparte. Necesita cuenta Premium.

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

Las teclas multimedia del teclado también funcionan. Cerrar la ventana detiene la música.

## Actualizar Soloist

Cada versión de Soloist caduca a los 90 días. En la última semana Spoty lo avisa arriba, con un botón «Actualizar»; el cambio entra la siguiente vez que abras la app. Si ya caducó, el mismo botón lo actualiza y vuelve a arrancar. A mano: `scripts/instalar-soloist.sh`.

## Qué datos salen de tu equipo

- **Spotify:** la reproducción (Soloist), tu biblioteca, tus búsquedas, las portadas y la descarga de Soloist.
- **LRCLIB:** solo con la letra visible, el título, artista, álbum y duración de la canción. Si no la encuentra, pregunta sin el álbum y luego busca por título y primer artista. La letra empieza apagada.

## Mediciones

`scripts/medir.sh [segundos]` suma memoria (PSS) y CPU de Spoty y su Soloist; 60 segundos si no dices otra cosa. No toca ni manda nada.

Metas: menos de 250 MiB de PSS y nada de animación en pausa, minimizada u oculta.

| Fecha | Condición | PSS | CPU (de un núcleo) |
| --- | --- | --- | --- |
| 2026-12-26 | Sonando, demostración sin Soloist, compositor sin pantalla (mediana de 6) | 126 MiB | 5.2 % (de 4.5 a 8.6) |
| 2026-12-26 | En pausa, mismas condiciones | 126 MiB | de 0.2 a 0.5 % |
| 2026-12-25 | Soloist en reposo, con sesión | 26.1 MiB | sin medir |
| 2026-12-25 | Sonando, sesión real, antes de afinar la onda | sin dato | 5.2 % (solo Spoty) |
| pendiente | Con música, con Soloist, versión actual | | |
| pendiente | Minimizada | | |

## Licencias y avisos

- Proyecto personal, sin publicar. No está afiliado a Spotify. Spotify y su logotipo son marcas de Spotify AB.
- Soloist es de Spotify, tiene sus propios términos y no se redistribuye: se descarga del sitio oficial.
- Letras: [LRCLIB](https://lrclib.net).
- Avisos de terceros en [`NOTICE.md`](NOTICE.md). Las bibliotecas de Rust conservan sus licencias (ver `Cargo.lock`).
