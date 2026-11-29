# Reductor de sólidos

Reduce mallas 3D de minería (sólidos de plan y topografía de interior), las convierte a otros formatos y
archiva ficheros antiguos para ganar espacio. Un único `Reductor_solidos.exe` portable, sin instalar nada.

## Qué hay en el repositorio

| Parte | Qué es |
|---|---|
| `Reductor_solidos.exe` | **Versión 2.0**, reconstruida en Rust. Es la que hay que probar |
| `Reductor_solidos_8.exe` | Versión 1.5 original (C++). Se conserva como referencia: su código fuente se perdió |
| `motor/` | Motor en Rust: lectores, reducción, exportación, archivado, servidor local y ventana |
| `red/` | Página de la aplicación (recuperada del `.exe` original y ampliada) |
| `pruebas/` | Pruebas de extremo a extremo y generador de ficheros de ensayo |
| `REDUCTOR_SOLIDOS.md` | Resumen técnico de la v1.5 (formatos, algoritmo, historia) |

## Qué hace la versión 2.0

- **Lee** `.dxf` de Deswik (POLYFACE y 3DFACE con XDATA, en todos los núcleos), `.tridb` de Micromine y `.duf`
  de Deswik (eligiendo capas). Un `.dcf` se lee si por dentro tiene el formato de un `.duf`.
- **Reduce** con el algoritmo de la 1.5 (soldado + decimación cuádrica con control de distancia real).
  - Sólidos: cámaras y galerías por el atributo Actividad o, si no lo hay, por anchura.
  - Topografía: por zonas; se mide el ancho de cada hueco con rayos, se separan cámaras y galerías y cada parte
    se reduce con su desvío (deslizador «Límite de grosor»). Modo rápido o de máxima calidad.
- **Ficheros enormes**: si lo leído no cabe en el presupuesto de memoria (40 % de la RAM libre), se pre-reduce
  por niveles (sólidos 1–50 cm; trozos de topografía 2–20 cm sin tocar sus bordes; topografía reducida 5 cm–5 m).
- **Exporta** JSON del dashboard (`LOM_SOLIDOS` / `LOM_TOPO`), **`.duf` reducido**, DXF, OBJ, GLB y STL.
- **Archiva** ficheros antiguos (`.duf`, `.dsf`, `.dcf`, `.dxf`…) en una biblioteca sin partes repetidas y con
  compresión fuerte, y los restaura. Los originales no se tocan nunca.
- **Monitor** de procesador (núcleos P/E y frecuencia), memoria, disco, gráfica NVIDIA y temperatura.
- **Ficheros arrastrados** sobre el `.exe` (o «Abrir con») se añaden; si ya hay un Reductor abierto, se le pasan a él.

### Cambios respecto a la v1.5

- **JSON con paso de 1 mm** por defecto (antes 10 cm). El `origen` sigue siendo el real de la mina
  (esquina mínima en metros enteros): `coord = origen + v · paso`.
- **Sin sólidos duplicados**: si el mismo ID viene en dos ficheros de la misma mina, sale solo el del fichero
  añadido más tarde (antes se unían las dos geometrías).
- Pestaña **Archivar**.
- **Copia `.duf` comprobada**: antes de escribirla se comprueba que el original encaja con el formato esperado
  (objetos seguidos, hash xxHash64 de cada objeto y de sus atributos, campos de la caja); si no encaja, no se
  escribe y se explica por qué. Después se vuelve a abrir la copia y se comprueba entera.

`Reductor_solidos_8.exe` (la 1.5) ya no hace falta; se conserva como referencia.

### Sin probar en Windows

El `.exe` se compila en Linux y **no se ha podido ejecutar en Windows** (Wine no arranca en el entorno de
compilación). La lógica (lectores, reducción, exportación, archivado y la página) está probada con el mismo
código compilado para Linux. Lo propio de Windows —abrir la ventana, los diálogos de elegir ficheros y
carpetas, y el monitor— está sin probar. Si algo falla, el motivo queda en
`%LOCALAPPDATA%\Reductor_solidos\registro.txt`.

Para probar sin ventana, desde una consola (`cmd`):

```bash
Reductor_solidos.exe --servidor
```

escribe la dirección de la página; ábrela en el navegador. El programa sigue en marcha hasta que se cierre la consola.

El lector de `.duf` procede de MinePlanner, donde se comprobó con ficheros reales; aquí no se ha podido probar
con ninguno, y la copia `.duf` reducida solo se ha probado con ficheros sintéticos. **Abre la copia en Deswik
antes de borrar ningún original.** Si un `.duf` no se lee bien o su copia no se escribe:

```bash
Reductor_solidos.exe --info ruta\al\fichero.duf
```

deja al lado un `fichero.duf.info.txt` con su estructura (clases, capas, atributos, cabecera del índice y trailer,
sin geometría) y dice si encaja con lo que necesita la copia reducida.

## Compilar

Hace falta Python 3, Rust y MinGW-w64 (`g++-mingw-w64-x86-64-posix`).

```bash
./compilar.sh
```

Genera `Reductor_solidos.exe`. Para la versión de Linux (pruebas):

```bash
./compilar.sh linux
```

## Probar

```bash
python3 pruebas/prueba_motor.py motor/target/release/Reductor_solidos
```

Arranca el motor en modo `--servidor` y comprueba: sólidos DXF con ID, sustitución de repetidos, lectura en
paralelo de un DXF de varios bloques, `.tridb`, topografía en trozos (que siguen cosidos tras reducir), cámaras y
galerías en topografía, pre-reducción con la memoria llena, archivado con restauración idéntica y copia `.duf`
reducida (validada con un analizador independiente en `pruebas/valida_duf.py`). `cargo test` (en `motor/`) prueba
xxHash64, Snappy, el archivado y la medida del ancho del hueco.

La página sola (modo navegador, sin motor) se genera con `python3 red/build.py` y se abre con doble clic:
lee `.dxf` y `.tridb` y exporta solo JSON.

## Archivado: cómo funciona

1. Si el fichero es Snappy framed (los `.duf`), se descomprime para ver su contenido real.
2. El contenido se corta en trozos por su propio contenido (~128 KiB); cada trozo se identifica por su SHA-256.
3. Los trozos que ya están en la biblioteca no se vuelven a guardar; los nuevos se comprimen con Zstandard
   (nivel 19) en todos los núcleos.
4. Se verifica leyendo de la biblioteca y comparando el SHA-256.

Al restaurar, un fichero normal sale idéntico byte a byte. Un `.duf` sale con el mismo contenido pero vuelto a
comprimir con Snappy, así que sus bytes no son idénticos: **restaura uno y ábrelo en Deswik antes de borrar
originales**.
