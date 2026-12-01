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
- Respaldo de los 160 presets en un clic (solo lectura) a
  `~/.local/share/l-efcs/backups`, con manifiesto JSON de nombres.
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

```sh
l-efcs --backup            # respaldo de solo lectura de los 160 slots
l-efcs --states            # on/off de los 11 bloques del buffer
l-efcs --rename "MI CRUNCH" # renombra el preset actual en el buffer (sin guardar)
l-efcs --chain             # muestra el orden de la cadena del buffer
l-efcs --chain --test      # ida y vuelta reversible del reordenamiento
l-efcs --probe             # escribe y restaura una perilla (diagnóstico)
```

El respaldo nunca envía escrituras ni `COMMIT`, así que no puede alterar los
presets guardados. El reordenamiento por arrastre escribe solo el *edit buffer*
volátil; para fijarlo hay que pulsar **Guardar**.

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

## Créditos y licencia

- Código de L-EFCS: MIT.
- Protocolo y catálogo derivados de `jpfaria/mvave` (MIT), a su vez
  reverse-engineered del editor M-EFCS de M-VAVE.
- Banco de presets de fábrica: extraído del paquete M-EFCS distribuido por M-VAVE.
- M-VAVE, MK-300 y M-EFCS son marcas de sus respectivos dueños. Este proyecto no
  está afiliado ni respaldado por M-VAVE.
- Aaron Salinas.
