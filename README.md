# ARIOTIFI

Proyecto de **Diego Esparza (ARIOT117)** · [Licencia MIT](LICENSE) · Actualizado el 26 de diciembre de 2026

Personalización de **Spotify Desktop** y del panel de **GNOME 50** en Linux. Son cuatro piezas independientes: puedes instalar solo la que te interese.

| Pieza | Qué hace | Necesita | Instalación |
| --- | --- | --- | --- |
| **VideoGlass** | Tema de Spotify con vista inmersiva, letras y visualizador de audio | Spotify Desktop y Spicetify | [Guía](docs/INSTALACION.md) |
| **Flower Music** | Controles de música en el panel, con portada floral | GNOME 50 y un reproductor MPRIS | [Guía](widget/README.md) |
| **Mensajes en el reloj** | Muestra los avisos de Firefox y Discord en el lugar de la hora | GNOME 50 | [Guía](gnome/README.md#mensajes-en-el-reloj) |
| **Súper esfuerzo** | Libera el equipo con un clic para jugar o exportar video | GNOME 50 | [Guía](gnome/README.md#súper-esfuerzo) |

![Vista inmersiva con portada, letras y controles](docs/capturas/premium/immersive-final.png)

## Estado de cada pieza

| Pieza | Última revisión | Situación |
| --- | --- | --- |
| VideoGlass | 19 de octubre de 2026 | Sin cambios desde entonces. Las metas de RAM y CPU quedaron pendientes. |
| Flower Music | 26 de diciembre de 2026, versión 2 | Prioridad para Spoty; la portada y el título abren el reproductor. |
| Mensajes en el reloj | 26 de diciembre de 2026 | Nueva. Probada en una sesión aislada; falta uso diario. |
| Súper esfuerzo | 26 de diciembre de 2026 | Nueva. Probada con programas simulados; falta uso diario. |

## VideoGlass para Spotify

- Inicio oscuro con transparencias y dock flotante de reproducción.
- Vista inmersiva dentro de la ventana; pantalla completa opcional desde el menú.
- Portada floral con transición y componentes propios FlowerButton y WavyProgress.
- Fondo difuminado de la portada y acentos que cambian con la canción.
- Visualizador de 72 barras alimentado por la salida de audio del equipo mediante GStreamer. No usa el micrófono, pero puede reaccionar al sonido de otras aplicaciones.
- Letras de LRCLIB: seguimiento de la línea actual, salto al pulsar un verso y estados de carga, instrumental o sin letra.
- Reproducción, posición, volumen, aleatorio y repetición mediante MPRIS/D-Bus; temporizador, modo compacto y ajustes visuales.
- Adaptación a ventanas pequeñas y respeto de la preferencia de movimiento reducido.

![Biblioteca con barra flotante](docs/capturas/premium/home-final.png)

Las imágenes de VideoGlass son capturas reales guardadas durante el desarrollo, principalmente del 17 y 18 de octubre de 2026. Los controles y el fondo recibieron ajustes posteriores que están en el código. [Galería con más fotos](docs/GALERIA.md).

### Instalar VideoGlass

Entorno probado: **Spotify 1.2.95.453.g0eeebbed**, **Spicetify 2.45.3**, Ubuntu/GNOME, systemd de usuario y salida de audio compatible con PulseAudio. Otras versiones pueden requerir adaptar los selectores CSS o las APIs de Spotify.

1. Sigue [la preparación del cliente y dependencias](docs/INSTALACION.md). Si usas Snap, prepara una copia escribible; el Snap es de solo lectura.
2. Desde esta carpeta, con Spotify cerrado y desde una terminal de tu sesión gráfica:

```bash
./install.sh --check
./install.sh
```

El instalador usa tu carpeta personal, conserva la sección `[Backup]` y otras extensiones de Spicetify, respalda los archivos que reemplaza y registra la aplicación **ARIOTIFI**. No necesita sudo ni descarga dependencias. Si usas otras rutas:

```bash
./install.sh --spotify-path "$HOME/ruta/al/cliente" --prefs-path "$HOME/.config/spotify/prefs"
```

Abre **ARIOTIFI** desde el menú o ejecuta `~/.local/bin/spotify-personalizado`. Pulsa **Inmersiva**, la portada del dock o **Ctrl + Alt + V**. **Esc** vuelve a la biblioteca; **Espacio** pausa o reproduce. Cierra antes otras instancias de Spotify para evitar que el cliente reutilice la sesión equivocada.

- [Instalación manual completa](docs/INSTALACION.md#instalacion-manual)
- [Instalación con ayuda de un CLI de IA: prompt listo para copiar](docs/CON-IA.md)
- [Diagnóstico y restauración](docs/INSTALACION.md#diagnostico-y-restauracion)

## Flower Music para el panel

Una píldora en el panel y un desplegable compacto con portada, artista, progreso ondulado y controles.

- Funciona con reproductores MPRIS. Si hay varios, prefiere Spoty (reproductor propio que no forma parte de este repositorio), después Spotify y luego el que esté sonando.
- Pulsar la portada o el título abre la ventana del reproductor, si este lo permite.
- Los botones que el reproductor no admite se ven atenuados.

![Flower Music: píldora y desplegable](docs/capturas/widget/captura-aportada.png)

La captura es de la versión anterior; el diseño general es el mismo.

```bash
./widget/install.sh --check
./widget/install.sh
```

Cierra sesión y vuelve a entrar para cargarla. [Configuración, instalación manual y restauración](widget/README.md).

## Mensajes en el reloj

Cuando llega un aviso de Firefox o Discord, sube desde abajo, ocupa cinco segundos el lugar de la fecha y la hora, y la hora vuelve.

- Un clic abre el mensaje. Si no lo tocas, queda en el panel del calendario.
- No aparece con No molestar ni en pantalla completa.
- Los avisos de Discord con botones, como una llamada, usan el globo normal de GNOME.

## Súper esfuerzo

Un selector `Normal | Súper esfuerzo` junto a "Limpiar", en el panel del reloj.

- **Súper esfuerzo** pone la energía en Rendimiento, apaga el fondo animado Hanabi, silencia los avisos y pide cerrar Firefox, Brave, Spoty y ZapFast. Nunca los cierra a la fuerza.
- **Normal** devuelve la energía, el fondo y los avisos a como estaban. No vuelve a abrir los programas.
- La lista de programas está en `extension.js`; ajústala a los tuyos. Vuelve a Normal antes de desinstalarla.

![Selector Normal / Súper esfuerzo](docs/capturas/gnome/super-esfuerzo.png)

Captura de la sesión de prueba, con el tema de Ubuntu. [Instalación y pruebas de las dos extensiones](gnome/README.md).

## Qué contiene

| Ruta | Contenido |
| --- | --- |
| `Extensions/` | VideoGlass y los componentes FlowerButton y WavyProgress; VideoGlass ya incorpora ambos. |
| `VideoGlass/` | CSS y paleta del tema. |
| `visualizer.py` | Servicio local de audio, letras y controles MPRIS, en `127.0.0.1:43891`. |
| `widget/` | Flower Music: código, instalación y restauración. |
| `gnome/` | Mensajes en el reloj y Súper esfuerzo: código, instalación y pruebas en una sesión aislada. |
| `config/` | Configuración de ejemplo sin estado de respaldo, servicio y lanzador. |
| `install.sh`, `apply.sh`, `revert.sh`, `scripts/` | Instalación, actualización y restauración de VideoGlass para el usuario actual. |
| `docs/` | Guías, galería, procedencia, rendimiento, capturas e historial. |
| `archive/` | Diseños anteriores, fotogramas de referencia y fuentes de otras etapas. |
| `tests/`, `measurements/` | Herramientas y evidencia de desarrollo de VideoGlass; varias pruebas históricas requieren una sesión preparada. |

## Verificación

Sin abrir Spotify ni tocar tu sesión:

```bash
python3 -m unittest discover -s tests -p 'test_*.py'
python3 scripts/verify.py
gnome/tests/e2e.sh
gnome/tests/e2e-super-esfuerzo.sh
```

Las dos últimas necesitan GNOME Shell 50 y se ejecutan una después de la otra. `verify.py` comprueba los hashes de VideoGlass y Flower Music, la sintaxis y los enlaces; el origen de los archivos se explica en [PROVENIENCIA.md](docs/PROVENIENCIA.md).

Otras pruebas de `tests/` usan el puerto de depuración 9222, cambian la reproducción o archivos instalados y algunas conservan rutas del equipo original. Consulta [tests/README.md](tests/README.md) antes de ejecutarlas.

## Límites y consumo

- La [auditoría de VideoGlass](AUDITORIA-FINAL.md) dejó pendientes las metas globales de RAM y CPU. No se promete un ahorro de memoria.
- Las [mediciones con Pulso](docs/RENDIMIENTO.md) son de octubre y de la versión anterior de Flower Music. No aíslan el coste del widget ni comparan Spotify original con VideoGlass.
- No se ha medido cuánto mejora un juego o una exportación con Súper esfuerzo.
- Las extensiones del panel solo declaran compatibilidad con GNOME 50.

## Privacidad

El repositorio no incluye el cliente de Spotify, contraseñas, cookies, tokens, preferencias privadas ni cachés de canciones. Las funciones de la cuenta dependen de Spotify. VideoGlass consulta las letras en LRCLIB, así que necesita conexión y le envía los datos de la canción.

## Créditos

Proyecto de **Diego Esparza (ARIOT117)**. Herramientas y servicios: [Spicetify CLI](https://github.com/spicetify/cli), [LRCLIB](https://lrclib.net), GStreamer, GNOME y MPRIS. La documentación histórica describe las referencias visuales de @shred0s y los componentes aportados durante el trabajo. Las portadas, marcas, letras y referencias visuales pertenecen a sus titulares.

## Licencia

El código original de ARIOTIFI se publica bajo la [licencia MIT](LICENSE). **Copyright (c) 2026 Diego Esparza (ARIOT117).**

Puedes usarlo, copiarlo, modificarlo, distribuirlo y venderlo, incluso en proyectos comerciales, si conservas el aviso de copyright y el texto de la licencia en las copias o partes sustanciales. La licencia cubre solo las aportaciones originales del autor; el material de terceros conserva sus propios derechos y condiciones: consulta [los avisos y créditos](NOTICE.md).
