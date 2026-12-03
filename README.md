# L-EFCS

Editor nativo para Linux del pedal **M-VAVE MK-300**, escrito en Rust con `egui`.
Es un reemplazo libre de la app Windows **M-EFCS** (Flutter), enfocado en el MK-300.

![Interfaz de L-EFCS](assets/screenshot.png)

## Estado

Funcional (MVP):

- Conexión al MK-300 por USB-MIDI (ALSA sequencer vía `midir`).
- Pantalla de entrada como la de M-EFCS: detecta el MK-300, muestra su firmware
  (`v76`) y un botón **Conectar**; si no hay pedal, lo busca cada 1,5 s.
- Sin pedal no hay presets: la lista de 160 slots se llena desde el banco real
  del MK-300 al conectar (lectura, sin escribir flash).
- Lectura/edición del *edit buffer*: nombre, volumen, BPM, pan. El nombre se
  envía al pedal mientras escribís (con un pequeño retardo), igual que M-EFCS;
  admite espacios (p. ej. «Eres Fiel») y **Guardar** lo fija en el slot.
- Cadena de 11 bloques (WAH · FX · GATE · DS · AMP · CAB · EQ · MOD · DLY · REV · VOL)
  dibujada como pedales, amplificador y caja; arrastrá un pedal para reordenar la señal.
- Catálogo de 359 modelos con nombres de perillas y defaults.
- Cambio de modelo por bloque, on/off y edición de perillas (escribe al buffer en vivo).
- La app **sigue al pedal**: si cambiás de preset con el footswitch, en ~1 s se
  actualizan nombre, cadena y perillas (polling del bloque de estado, byte 0,
  igual que M-EFCS). Los cambios sin guardar se descartan, como en el pedal.
- El **on/off de los bloques** también se sigue: si activás o desactivás un bloque
  con el footswitch de la pedalera, L-EFCS relee los 11 bytes de estado
  (`0x2B`) en cada polling y actualiza la cadena en ~1 s.
- Guardado en cualquier slot (write bank + COMMIT + verificación de lectura).
- **Importación de capturas NAM A2 en slots AMP (1–120)** y de **IRs WAV en
  slots CAB (1–100)**, con audición y guardado en flash. Acepta `.nam` de
  TONE3000 (A2 `SlimmableContainer`, submodelo A2-Lite de 1871 pesos) y WAV
  PCM 16/24/32-bit o float 32/64-bit, mono o estéreo; el IR se remuestrea a
  44.1 kHz con la misma ventana Kaiser que M-EFCS. Página **Importar** con
  pestañas DS / AMP / IR, selector nativo de archivos (portal XDG), arrastrar y
  soltar, nombre de 13 caracteres, selección de slot y CAB Level. También por
  CLI (`--import-nam`, `--import-cab`, `--dry-run`).
- Respaldo de los 160 presets en un clic (solo lectura) a
  `~/.local/share/l-efcs/backups`, con manifiesto JSON de nombres.
- Interfaz oscura estilo *tone3000*: cadena dibujada como pedales, amplificador y
  caja reales, cables entre etapas, perillas arrastrables y un bloque por color.

Pendiente (roadmap):

- Afinador y looper (CC 21–36).
- Drum machine.
- Actualización de firmware.
- Sincronización masiva de nombres de los 160 slots en segundo plano.
- Importación de los formatos nativos `.am3data` / `.am4data` (AM3/AM4) y de
  capturas A2-Full: el MK-300 corre A2-Lite, que es lo que acepta el protocolo
  de subida documentado.

## Uso

```sh
cargo run --release          # abre la GUI
cargo run --release -- --check   # diagnóstico (catálogo, banco, puertos MIDI)
```

El pedal debe estar conectado por USB y **la app M-EFCS original cerrada** (no
comparten el puerto MIDI). En Linux el puerto suele aparecer como
`MK300 ... MIDI 1` o `USB Composite Device`.

```sh
l-efcs --backup            # respaldo de solo lectura de los 160 slots
l-efcs --states            # on/off de los 11 bloques del buffer
l-efcs --rename "MI CRUNCH" # renombra el preset actual en el buffer (sin guardar)
l-efcs --chain             # muestra el orden de la cadena del buffer
l-efcs --chain --test      # ida y vuelta reversible del reordenamiento
l-efcs --probe             # escribe y restaura una perilla (diagnóstico)
l-efcs --import-nam "captura.nam" --slot 120 --name "MI AMP"   # NAM A2 → AMP
l-efcs --import-cab "cab.wav" --slot 100 --name "MI CAB" --level 50  # IR → CAB
l-efcs --import-nam "captura.nam" --slot 120 --dry-run  # muestra el blob sin tocar el pedal
l-efcs --import-nam "captura.nam" --audition-only       # suena sin guardar en flash
l-efcs --import-nam "captura.nam" --dump-frames         # imprime los frames SysEx sin enviar
```

La importación **sobrescribe** el modelo de fábrica del slot elegido: el pedal
no tiene slots libres (AMP 1–120, CAB 1–100). `--dry-run` construye exactamente
el blob que se enviaría y lo imprime en hex, sin abrir el puerto MIDI.

El respaldo nunca envía escrituras ni `COMMIT`, así que no puede alterar los
presets guardados. El reordenamiento por arrastre escribe solo el *edit buffer*
volátil; para fijarlo hay que pulsar **Guardar**.

### Página **Importar** (GUI)

El botón **Importar** de la barra superior abre una página con tres pestañas,
igual que M-EFCS:

| Pestaña | Archivo | Destino en el pedal |
| --- | --- | --- |
| **DS** | `.am4data` / `.am3data` / `.nam` | *no disponible en el MK-300* |
| **AMP** | `.nam` A2-Lite | AMP 1–120 |
| **IR** | `.wav` (PCM 16/24/32 o float) | CAB 1–100 + `CAB Level` |

- El archivo se elige con el **selector nativo** (portal XDG, vía `rfd`) o
  arrastrándolo a la ventana; también se puede pegar la ruta a mano.
- **Analizar** valida el archivo sin enviar nada (cabecera NAM A2, formato WAV).
- **Importar** en AMP/IR envía el modelo y lo guarda en el slot elegido, siempre
  sobrescribiendo el modelo de fábrica de ese slot.
- **DS** se mantiene por paridad con M-EFCS, pero el MK-300 no expone la subida
  de modelos DS por USB (M-EFCS solo la habilita en AM4/AM5): la pestaña valida
  el archivo y explica el bloqueo, pero nunca escribe en el pedal.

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

## Notas de ingeniería inversa (firmware 76)

- El reordenamiento de la cadena **no** funciona escribiendo los 11 bytes de
  `0x20` uno por uno (el pedal acusa recibo y los ignora, aunque el firmware 73
  documentado por la referencia sí los aceptaba). L-EFCS escribe la **imagen
  completa de 448 bytes** del *edit buffer* (espacio 1), que es lo que hace
  M-EFCS al arrastrar un pedal.
- Se verificó con ida y vuelta en el pedal, restaurando la cadena original y
  comparando después los 160 presets del flash contra el respaldo: idénticos.
- Las escrituras de perillas, modelo y on/off sí se aplican por separado y se
  comprueban con un ACK; ninguna escritura se da por buena sin ACK.
- El **nombre** se escribe en el *edit buffer* con 20 `write_u8` consecutivos en
  `0x00` (lo mismo que hace M-EFCS al renombrar). Verificado en firmware 76 con
  ida y vuelta: el pedal acepta cada byte y el nombre releído coincide. Si una
  escritura byte a byte no releyera, L-EFCS cae al volcado de la imagen completa
  de 448 bytes. El nombre solo pasa a flash al pulsar **Guardar**, igual que en
  M-EFCS (`rename` y `save` son pasos separados).
- Al analizar `data/app.so` de M-EFCS (Dart AOT, snapshot `legacy-split`) se ven
  los símbolos `RenamePresetDialog`, `_applyRename`, `renamePreset` y
  `writeBytes`, y los frames capturados por la referencia coinciden con la
  escritura byte a byte descrita arriba.
- El guardado en flash verifica la relectura del slot y después lo **carga** (como
  M-EFCS), para que el buffer y el índice actual del pedal queden en el slot
  guardado. Probado con ida y vuelta de un slot (nombre incluido) y restauración
  del contenido original.
- El visor del pedal puede seguir mostrando el nombre anterior hasta apagarlo y
  encenderlo: el firmware relee los nombres de los slots al arrancar (limitación
  documentada en firmware V73); la app y el banco leído por USB ya muestran el
  nombre nuevo.
- El cambio de preset desde la pedalera **no se anuncia**: el pedal solo cambia
  el byte 0 del bloque global/estado (`read 0,86,espacio 2`). M-EFCS tiene
  `_pollStatus`/`_startPolling` y consulta ese bloque una vez por segundo
  (`mvave listen` hace lo mismo). L-EFCS lo consulta cada 900 ms, y cuando el
  índice cambia relee el *edit buffer* (el pedal lo recarga solo) para refrescar
  toda la interfaz. Es solo lectura: nunca escribe ni hace `COMMIT`.
- El **on/off de los bloques tampoco viaja en el bloque de estado**: al tocar un
  footswitch cambian los bytes `0x2B..0x35` del *edit buffer*, pero la consulta
  `read 0,86,espacio 2` no cambia (verificado con ida y vuelta en firmware 76).
  En M-EFCS aparecen `synchronizeDeviceManagedEffectStates`, `syncFromDevice`,
  `_syncEffectState` y `_syncAll`; en las capturas de la referencia se ven
  lecturas periódicas del *edit buffer* completo (532 bytes) cuyos bytes de
  estado `0x2B` sí cambian. L-EFCS hace lo mismo pero más barato: en cada polling
  relee solo esos 11 bytes y actualiza la interfaz. Verificado en vivo con el AMP:
  al cambiarlo desde fuera de la app el botón pasó de «ACTIVO» a «BYPASS» en ~2 s
  y volvió al reactivarlo.

### Importación NAM / IR (ingeniería inversa)

El camino de subida de M-EFCS se reconstruyó desde la app Dart AOT
(`nam_a2_lite_exporter.dart`, `import_cab.dart`, `wave_utils.dart`) y está
documentado en `jpfaria/mvave` (`docs/protocol.md`, `mvave/upload.py`), con
capturas del editor real del 2026-09-29. L-EFCS reproduce ese camino:

- **Frames de subida**: clase `09`, CMD `0x41 + 8*len` con el bit 27
  (`FLAG_UPLOAD`) y checksum −1. El blob va al espacio 0 en trozos de 1015 bytes
  (campo = offset); cada frame espera su ACK. Ojo: el CMD se **suma**, no se
  aplica OR, así que un trozo parcial como 731 B genera acarreo en el dígito
  (`0x41 + 0x16D8 = 0x1719`, no `0x16D9`); con OR el pedal descarta el frame en
  silencio.
- **Audición**: `write_u8` (con flag) espacio `0xA`, campo 0 = 1 (NAM) / 2 (CAB).
- **NAM** (7836 B): `NAM\0` + nombre de 14 bytes + `64 96 50 28 00 00` + 9 floats
  `150 -20 20 425 -15 15 1800 -10 10`, los 1871 pesos del submodelo A2-Lite con
  cada matriz transpuesta a `[k][in][out]`, `BEND`, 12 ceros y 69 floats de
  *steady state* (punto fijo para entrada cero, con redondeo float32 tras cada
  tap). Guardar reenvía el blob con el nombre y escribe `slot-1` en el espacio
  `0xF`.
- **CAB** (20 B + 2048×3 B): `CAB\0` + nombre + `01` + CAB Level (50 por
  defecto), 2048 muestras int24 LE a 44.1 kHz. El remuestreo es sinc con ventana
  Kaiser (beta 8.6, ±24 taps, corte `min(1, 44100/src)`, normalizado por la suma
  de los pesos) y redondeo a int24. Guardar reenvía solo la cabecera de 20 bytes
  y escribe `0x100 + slot-1` en el espacio `0xF`.
- **Verificación**: L-EFCS comprueba que el nombre aparezca en la tabla del
  bloque (`0x8` CAB / `0x9` AMP) después de guardar. Los blobs de NAM y CAB se
  validaron byte a byte contra la implementación de referencia para los archivos
  de ejemplo del usuario.

No se implementó la caché `AM5` de M-EFCS: es un formato intermedio propio de la
app Windows, no hace falta para subir un `.nam` A2 y el pedal acepta el blob
`NAM\0` documentado.

## Créditos y licencia

- Código de L-EFCS: MIT.
- Protocolo y catálogo derivados de `jpfaria/mvave` (MIT), a su vez
  reverse-engineered del editor M-EFCS de M-VAVE.
- Banco de presets de fábrica: extraído del paquete M-EFCS distribuido por M-VAVE.
- M-VAVE, MK-300 y M-EFCS son marcas de sus respectivos dueños. Este proyecto no
  está afiliado ni respaldado por M-VAVE.
- Aaron Salinas.
