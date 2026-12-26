# Spoty: diseño

Fecha: 2026-12-25. Dueño y único usuario: Diego. Estado: dirección aprobada en el chat; las decisiones marcadas **(mía)** las tomó Claude y Diego puede cambiarlas.

## Qué es y por qué

Reproductor de Spotify para el escritorio de Diego, hecho en Rust. Tiene que abrir rápido, gastar poca memoria y sentirse como la casa de un músico famoso: pocas cosas, muy bien puestas, sin ruido.

Spotify con el tema actual usa de 919 a 987 MiB en este equipo (`ARIOTIFI/docs/sonora-at/PERFORMANCE.md`, configuración E). En CPU ya es bajo (2 a 4 % de un núcleo), así que la mejora esperada es de memoria, arranque y calma visual.

## Metas

- Menos de 250 MiB de PSS sumando la ventana y Soloist, reproduciendo.
- CPU quieta: en pausa, minimizada u oculta, ninguna animación ni temporizador visual.
- Oír, pausar, buscar y elegir un disco sin tocar la app oficial.

## Fuera de alcance

Podcasts, social, descargas, ecualizador, visualizador, edición de playlists, otros sistemas operativos, varios usuarios y publicación. Si algún día se publica, hay que cambiar el nombre y revisar los términos de Spotify.

**Sería un fracaso si** termina viéndose como Spotify con otros colores, o si pide mantenimiento cada semana.

## Los cuatro cuartos

**Sala** (al abrir). Una pantalla de app con composición propia: la portada grande al centro es la protagonista; debajo, título, artista, onda de avance y controles. Toda la ventana toma el color de la portada, oscurecido para que el texto se lea, y cambia suave con cada canción. Si no suena nada, muestra lo último que sonó y el botón de reproducir.

```
 Sala   Colección                                   Buscar  /

                    ┌──────────────────┐
                    │                  │
                    │     portada      │
                    │                  │
                    └──────────────────┘
                        Gimme More
                      Britney Spears
              3:18 ∿∿∿∿∿∿∿∿∿∿∿∿∿∿────── 4:11
                   ⤨    ⏮   ✿⏸   ⏭    ↻
```

**Letra** (en la Sala y en Foco). Un botón, o la tecla `L`, la muestra u oculta, y Spoty recuerda la elección. Al mostrarla, la portada y los controles se van a la izquierda y la letra ocupa la derecha. Sigue la música: la línea actual resalta y se mantiene al centro. En ventanas angostas, la letra toma el lugar de la portada.

```
 Sala   Colección                                   Buscar  /

      ┌──────────────┐        línea anterior
      │              │
      │   portada    │        LA LÍNEA QUE SUENA
      │              │
      └──────────────┘        línea siguiente
         Gimme More
       Britney Spears         otra más
   3:18 ∿∿∿∿∿∿∿∿──── 4:11
     ⤨  ⏮  ✿⏸  ⏭  ↻  ❝
```

Si solo hay letra sin tiempos, se muestra para leerla y desplazarla a mano. Si no hay, dice "No encontré la letra de esta canción".

**Colección.** Una repisa de portadas grandes: playlists, álbumes guardados y "Canciones que te gustan". Texto mínimo. Al abrir un disco se ve su portada y su lista de canciones.

**Buscar.** Se abre con `/` o `Ctrl+K` desde cualquier cuarto. Se escribe, Enter reproduce el primer resultado, las flechas eligen otro.

**Foco.** `F11`. Pantalla completa con portada, y con letra si está activada. `Esc` sale.

Cuando suena algo y no estás en la Sala ni en Foco, arriba queda una pastilla compacta: portada pequeña, título, pausa, siguiente y una línea fina de avance.

## Aspecto

- **Referencia de estilo, no de composición (Diego, 2026-12-25):** su widget de GNOME Flower Music, `docs/referencia/flower-music.png`. Se toman el negro, el blanco, la flor, la onda, las esquinas y las proporciones de texto. Spoty es una app con ventana, no la tarjeta desplegable en grande. Las formas salen de `ARIOTIFI/widget/flower-music@ariot117/ui/paint.js` y `stylesheet.css`.
- Fondo con el color de la portada (pedido de Diego), oscurecido hasta que el blanco contraste 7 o más y el secundario 4.5 o más; sin portada, `#050506`. Texto y controles blancos; secundario blanco al 64 %. El color solo viene de la portada: fondo, barritas y botones activos.
- Firma visual: botón de reproducir en forma de flor blanca (10 pétalos) y onda de avance. Esquinas de 22 px en superficies y 16 px en portadas.
- Fuente del sistema (Adwaita Sans). Tres tamaños por pantalla como máximo.
- Sin bordes, etiquetas ni tarjetas que no hagan falta.
- Movimiento: cambios de canción o cuarto de 200 a 350 ms. La onda, la flor y las barritas se mueven a 30 cuadros por segundo como máximo, solo mientras suena y la ventana está visible; en pausa la onda se aplana y todo queda quieto. Respeta la preferencia de reducir movimiento.
- Todo se puede usar con teclado y con el foco visible.
- Regla de Spotify para apps que usan sus datos: portadas completas, sin recortar ni poner nada encima, con el logo de Spotify y un enlace al contenido. En Spoty: logo pequeño y discreto, y el título abre la canción en Spotify. Por eso la portada de la pastilla es cuadrada con esquinas suaves, no recortada en flor como en el widget.

## Cómo se construye

### Caminos considerados

| Camino | A favor | En contra |
| --- | --- | --- |
| Partir de Spotifast y cambiarle la cara | Suena desde el primer día; licencia MIT | 217 mil líneas, 44 mil de interfaz y un archivo de 50 mil; trae Winamp, MilkDrop, Cast y tres sistemas. Al cambiar la interfaz se vuelve difícil recibir sus arreglos |
| **App propia; Spotifast solo como referencia** (elegido) | Pequeña, con el diseño como centro; el audio lo pone Spotify | Hay que hacer la conexión y la biblioteca |
| Seguir con el tema de Spotify | Ya existe | No baja la memoria |

Elegido por Claude tras leer el código; Diego preguntó por Spotifast y pidió opinión **(mía)**.

### Piezas

- **Audio:** Soloist, el reproductor oficial de Spotify, como proceso aparte. Spoty lo arranca con `--ws 127.0.0.1:0` y lo controla por ese canal. Da canción, portada, posición, cola y controles.
- **Biblioteca y búsqueda:** Web API con una app personal registrada por Diego. Permisos mínimos de lectura y de control de reproducción.
- **Ventana:** GTK4 desde Rust, sin libadwaita **(mía)**. Texto, accesibilidad y Wayland vienen resueltos.
- **Teclas multimedia:** integración estándar del escritorio (MPRIS) **(mía)**. Sin ella no funcionarían las teclas de pausa y siguiente.
- **Secretos:** la sesión de la Web API va en el llavero del sistema. La clave de Soloist la guarda Soloist en su propia carpeta; Spoty nunca la lee.
- Si se copia código de Spotifast, se conserva su aviso MIT.

### Fallos que se muestran con palabras claras

Sin internet, sesión vencida, Soloist sin clave o sin vincular, Soloist caducado (código de salida 10, cada 90 días) y límite de consultas de Spotify. En cada caso: qué pasó y un botón para resolverlo. La música sigue si solo falla la biblioteca.

## Por comprobar primero

1. Que Soloist suene en este equipo y cuánta memoria usa.
2. Que "Canciones que te gustan" se pueda reproducir como lista.
3. Qué playlists se ven. Según la documentación de Spotifast, una app personal no puede leer las creadas por Spotify, como Discover Weekly.
4. Letras: Diego las pidió (2026-12-25). La Web API no las ofrece, así que vienen de LRCLIB. Spoty le manda título, artista, álbum y duración, solo con la letra activada; empieza desactivada. Lo encontrado se guarda en el equipo. Cumple D-P04, que la dejaba como opción explícita.
5. Los términos para desarrolladores vigentes desde el 7 de enero de 2027. No se han leído completos.

## Lo que decide quien construye

Nombres internos, bibliotecas pequeñas y orden de tareas, mientras se respeten las metas y el fuera de alcance.
