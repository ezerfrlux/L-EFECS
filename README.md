# L-EFCS

Editor nativo para Linux del pedal **M-VAVE MK-300**, escrito en Rust con `egui`.
Es un reemplazo libre de la app Windows **M-EFCS** (Flutter), enfocado en el MK-300.

![Interfaz de L-EFCS](assets/screenshot.png)

## Estado

Funcional (MVP):

- Conexión al MK-300 por USB-MIDI (ALSA sequencer vía `midir`).
- Lista de los 160 presets de fábrica y carga de presets del pedal.
- Lectura/edición del *edit buffer*: nombre, volumen, BPM, pan.
- Cadena de 11 bloques (WAH · FX · GATE · DS · AMP · CAB · EQ · MOD · DLY · REV · VOL).
- Catálogo de 359 modelos con nombres de perillas y defaults.
- Cambio de modelo por bloque, on/off y edición de perillas (escribe al buffer en vivo).
- Guardado en cualquier slot (write bank + COMMIT + verificación de lectura).
- Modo offline: navegación y edición sobre el banco de fábrica sin pedal conectado.
- Interfaz oscura estilo *tone3000*: cadena dibujada como pedales, amplificador y
  caja reales, cables entre etapas, perillas arrastrables y un bloque por color.

Pendiente (roadmap):

- Afinador y looper (CC 21–36).
- Drum machine.
- Actualización de firmware.
- Importación de NAM A2 / IR (el protocolo está documentado; falta UI).
- Sincronización masiva de nombres de los 160 slots en segundo plano.

## Uso

```sh
cargo run --release          # abre la GUI
cargo run --release -- --check   # diagnóstico (catálogo, banco, puertos MIDI)
```

El pedal debe estar conectado por USB y **la app M-EFCS original cerrada** (no
comparten el puerto MIDI). En Linux el puerto suele aparecer como
`MK300 ... MIDI 1` o `USB Composite Device`.

## Cómo funciona

El protocolo es el SysEx de M-EFCS, documentado públicamente en
[`jpfaria/mvave`](https://github.com/jpfaria/mvave) (`docs/protocol.md`, MIT) y
reproducido aquí con los mismos vectores de prueba (frames del editor real,
checksum, `pack7`/`unpack7`, `COMMIT`, save de 532 bytes).

- `src/protocol.rs`: framing, packing 7-bit, checksum.
- `src/preset.rs`: struct de 448 bytes y banco de 160 slots.
- `src/catalog.rs`: catálogo de modelos (JSON embebido).
- `src/midi.rs`: transporte y operaciones de alto nivel.
- `src/theme.rs`: paleta y estilos (negro/zinc + acentos RGB).
- `src/widgets.rs`: pedales, amplificador, caja, cables y perillas dibujados a mano.
- `src/app.rs`: interfaz egui.

## Créditos y licencia

- Código de L-EFCS: MIT.
- Protocolo y catálogo derivados de `jpfaria/mvave` (MIT), a su vez
  reverse-engineered del editor M-EFCS de M-VAVE.
- Banco de presets de fábrica: extraído del paquete M-EFCS distribuido por M-VAVE.
- M-VAVE, MK-300 y M-EFCS son marcas de sus respectivos dueños. Este proyecto no
  está afiliado ni respaldado por M-VAVE.
