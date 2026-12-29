# Mapa de ruta — v0.0.13: números y servicios

> **Estado: abierta el 2026-12-24.** Rama `v0.0.13` en los 23 repositorios desde el
> 2026-12-25. Es un plan, no un registro: lo
> hecho, con su verificación, irá a `IMPL_V0013.md`; los hallazgos, a su origen (`ZyDDT/HALLAZGOS/`, el `HALLAZGOS.md`
> de cada aplicación), y lo que quede abierto, a `ZyDDT/PENDIENTES.md`.
>
> **Cómo se decide.** Como en la v0.0.12: el autor decide, cada decisión lleva un id `D-NN` correlativo en esta versión,
> y nada se construye sin ella (`zymbol-design/HOW_TO_CHANGE_ZYMBOL.md` § 1).

---

## Decisiones tomadas

El autor aprobó las recomendaciones el 2026-12-24 («Si a tus recomendaciones»). Las que surgieron
después, de D-08 en adelante, las tomó Claude por encargo suyo del 2026-12-25 («si tienes preguntas toma tu mejor
recomendación»), y el autor puede cambiar cualquiera. **Están construidas todas**, de D-01 a D-28 (2026-12-25). La cuenta de lo hecho está en `IMPL_V0013.md`.

| Id | La pregunta | Decisión | Descartado |
|---|---|---|---|
| D-01 | `10 / 3` da `3`: ¿qué da la división? | **`/` da siempre un Float**, también entre dos Int y también si es exacta: `10 / 3` es `3.3333333333333335`, y `6 / 2` es un Float que se escribe `3` | Int si es exacta y Float si no: el tipo dependería de los datos, y `a[n / 2]` funcionaría con 10 y fallaría con 11. Un tipo decimal exacto: fuera de esta versión |
| D-02 | ¿Cómo se escribe la división entera? | **`/!`**: `10 /! 3` es `3`. Trunca hacia cero, como hacía `/`, y `%` sigue siendo su resto | `##!(a / b)`: pasa por Float, y con 64 bits no es exacta. `//` es un comentario |
| D-03 | ¿Hasta dónde llega un Int? | **±(2⁶³ − 1)**, simétrico, para que `-x` no falle nunca. Salirse sigue siendo `##Range`. En el navegador, `Number` mientras quepa en ±(2⁵³ − 1) y `BigInt` fuera | `BigInt` siempre en el navegador: ×12 en un bucle de cuentas |
| D-04 | ¿Cómo publica Zymbol un servicio web? | **Un módulo, `std/web`**: `listen`, `next`, `reply`. El programa pide la siguiente petición con un límite de espera; el servidor se nombra, como en `std/db` y `std/proc` | Símbolos nuevos: es una operación con nombre sobre un recurso. Rutas con funciones manejadoras: `PROCESSES.md` § 2 excluye que el anfitrión llame al programa |
| D-05 | `std/net` no hace PUT ni DELETE, ni da el estado o las cabeceras de la respuesta | **`net::request`**, que devuelve los tres: estado, cabeceras y cuerpo | Una función por método |
| D-06 | ¿Cómo redondea `#.N`? | **Lo que se ve escrito**, con la mitad alejándose del cero: `#.2\|1.005\|` es `1.01` | El valor binario exacto, como Python: `1.0` para `1.005` y `2.67` para `2.675` |
| D-07 | Si `:>` falla cuando ya salía otro error, ¿cuál sale? | **El primero**, que es la causa | El segundo, como hoy en los cuatro motores |

El 2026-12-25 aprobó también los detalles que habían salido por el camino («Vamos continuemos adelanté con lo
recomendado»), y que lo que surja se resuelva con la recomendación:

| Id | La pregunta | Decisión | Estado |
|---|---|---|---|
| D-08 | ¿Trunca `#!N` lo que se ve escrito, como D-06? | Sí: `#!2\|0.29\|` es `0.29`, y no `0.28` | hecho |
| D-09 | ¿Redondea `#^.N` como `#.N`? | Sí: `#^.1\|1.25\|` es `1.3e0` | hecho |
| D-10 | ¿Qué hace un `@!` o un `@>` dentro de un `:>`? (GLB-164) | Si no salía nada, cuenta. Si salía un error, un retorno o un salto, sigue saliendo ése: un `:>` nunca sustituye lo que ya salía | hecho |
| D-11 | `7.5 /! 2`: ¿`/!` acepta un Float? | No, `##Type`: para truncar un Float ya está `##!`. Así `/!` da siempre un Int exacto | hecho |
| D-12 | ¿Qué contesta el servidor sin que el programa se entere? | 400 (petición mal escrita), 413 (cuerpo demasiado grande) y 503 (sin memoria), como la regla R11-51 de ZEBOL | |
| D-13 | ¿Cómo se para un servidor? | `w::close(nombre)`, y siempre al acabar el programa, como en `std/proc` (P-7) | |
| D-14 | `/=` deja un Float (D-01): ¿cómo se escribe la compuesta entera? | `/!=`, como todos los operadores aritméticos, que tienen la suya. Está libre: «distinto» es `<>` | hecho |

Al construir D-03 salieron cuatro más, resueltas con la recomendación:

| Id | La pregunta | Decisión | Descartado |
|---|---|---|---|
| D-16 | ¿Cómo se compara un Int con un Float por encima de 2⁵³? | **Exacto**: `9007199254740993 == 9007199254740992.0` es `#0`. Operar entre los dos sí da un Float, el más cercano | Convertir el Int a Float: lo redondea, y dos valores distintos saldrían iguales |
| D-17 | `std/bits` con 64 bits | Palabras de 1 a **8** bytes y anchos de 1 a **63** bits. Leer 8 bytes con el primer bit a 1 es `##Range`: nombran un número que no cabe | Leerlos con signo: `signed` ya lo dice cuando se quiere |
| D-18 | ¿Crecen las fechas con el Int? | No: `std/time` conserva su límite, ±(2⁵³ − 1) ms, ±287 396 años | Años de nueve cifras, que ningún calendario usa |
| D-19 | `1250000000000003.25` tiene dos textos mínimos, `…3.2` y `…3.3`: ¿cuál? | El par, `…3.2`, como Python y JavaScript (GLB-165) | El mayor, como hacía Rust |

Y una al construir `std/proc`:

| Id | La pregunta | Decisión | Descartado |
|---|---|---|---|
| D-15 | Llamar a una función de `std/` con tipos equivocados era `##Type` en `std/math`, `std/text` y `std/bits`, y `##_` en las demás: ¿cuál? | **`##Type` en todas.** Y en `std/random`, un límite imposible (`entero(5, 1)`, `rango(0)`) es `##Range` y dice el valor | Dejarlo: un filtro `:! ##Type` atrapaba el mismo error o no según el módulo |

Y cinco al escribir `WEB_SERVICES.md`, que las razona:

| Id | La pregunta | Decisión | Descartado |
|---|---|---|---|
| D-20 | ¿Qué es una petición? | Un diccionario: `id`, `method`, `path` y `query` ya leídos, `headers` en minúsculas, `body`, `target` tal como vino y `client` | Un tipo nuevo; un Array de pares para las cabeceras |
| D-21 | ¿El cuerpo es texto o bytes? | **Texto**, y `body_bytes` y `reply_bytes` para los bytes, como `std/io`. Si no es UTF-8, un `##IO` en su lugar | Siempre bytes: funcionaría con `cliente` y fallaría con `café` sin decirlo |
| D-22 | ¿Qué límites tiene el servidor? | 16 MiB de cuerpo, 16 KiB de cabeceras, 100 000 conexiones, o las que permitan los descriptores del sistema (eran 256 hasta el 2026-12-28), 10 s para las cabeceras. El protocolo, escrito aquí; `mio` sólo dice qué conexión tiene algo | Una biblioteca que decida por su cuenta qué deja pasar |
| D-23 | ¿Qué es un error? | De fuera, `##Network` suave. Un cliente que se va no lo es. Una cabecera con un salto de línea, `##Range` | |
| D-24 | ¿Cuándo falla `net::request`? | Sólo si nadie contesta: un 404 es una respuesta, con su cuerpo | Que un 4xx sea un error, como en `get` |

`std/proc` ya estaba decidido el 2026-12-08 (D-32 de la v0.0.12, `zymbol-design/PROCESSES.md`).

## Orden de trabajo

### 1. Los fallos que encontró ZEBOL — HECHO el 2026-12-25

En los cuatro motores: ZYVM-035 (`$+`), GLB-161 (`>>`), GLB-162 (`#.N`), GLB-163 y GLB-164 (`:>`), en `ZyDDT/HALLAZGOS/`. La
tabla es lo medido antes de corregirlos. La puerta salió verde entera ese día: consenso, goldens, rechazos, ZyDDT y las
suites, más 1 213 pruebas de Rust.

Sus oráculos (`~/github/ZEBOL/pruebas/oraculos.py`) comparan los dos lenguajes. Vueltos a ejecutar aquí el 2026-12-24 con
el binario v0.0.12.

| Qué | Medido |
|---|---|
| En la VM, `t$+ "ab"` sobre un texto lo copia entero cada vez | 20 000 añadidos piden 1 203 MB; en el tree-walker, 1,5 MB. `--count` dice `copied=0` |
| Un `>>` sin `¶` seguido de una línea que empieza por `!?` no se analiza | `expected expression, found '!?'`, en los cuatro motores |
| `#.N` no sigue una regla (D-06) | `1.005` → `1`, `2.675` → `2.68`, `0.285` → `0.28`. Y divergen: `zymbol.js` da `2.67` para `2.675` |
| Un error en `:>` tapa la causa (D-07) | en los cuatro motores |

### 2. `/` y `/!` (D-01, D-02, D-11, D-14) — HECHO el 2026-12-25

En los cuatro motores, el verificador, el formateador, el editor, la web y el curso. Migrado leyendo: de las 1 241
divisiones escritas en los 23 repositorios, 373 pasaron a `/!`. Para no adivinar cuáles eran entre enteros se ejecutó todo con un tree-walker
de la versión anterior que anotaba cada una. Del corpus sólo cambiaron de salida los 8 programas cuyo tema es `/`.

Lo que sigue es lo que se midió antes de construirlo.


`/!` se deriva: `!` ya trunca en `##!` y en `#!N`. Está libre: hoy `a /! b` se lee `a / (!b)`, que siempre falla.

Lo que cambia, medido el 2026-12-24 con el tree-walker instrumentado, sobre el corpus y nueve suites de aplicaciones:

| | Archivos | Cambian |
|---|---|---|
| Corpus | 753 | 17 |
| Aplicaciones (sin ZyBank, que necesita `std/db`) | 70 | 22: 21 paran con un error y 1, de `serpiente`, cambia sin parar |

La medida sólo ve lo que las pruebas ejecutan. Por eso se migra leyendo cada `/` entre enteros, no sólo lo que falle:
hay unas 370 divisiones en el corpus, 690 en los ejemplos de la web, 115 en las aplicaciones y 26 en el curso.

- **El verificador** dice `/!` cuando un Float llega a una posición, un rango o una cuenta.
- **`/=`** sigue a `/`: `a /= 2` deja un Float.
- **Los paquetes**: un `.zyp` con `engine = ">=0.0.9"` arrancaría en la 0.0.13 y calcularía otra cosa. Los que dividen
  enteros se regeneran con `/!` y piden `>=0.0.13`.

### 3. Enteros de 64 bits (D-03, D-16 a D-19) — HECHO el 2026-12-25

En los cuatro motores y el verificador. 16 500 operaciones al azar salen iguales que en Python. En el navegador no cuesta
tiempo: ×0,97 en `zymbol_vm.js` y ×0,99 en `zymbol.js`. Lo que sigue es lo que se dijo antes de construirlo.

Va después de `/!`, porque sin división entera propia no hay forma exacta de dividir por encima de 2⁵³.

- La regla vive en `zymbol_common::num` y en sus copias de `zymbol.js` y `zymbol_vm.js`.
- **`std/json`**: `1234567890123456789` se lee hoy `1234567890123456800`, sin aviso. Pasa a ser exacto.
- **`std/db`**: un `BIGINT` grande llega hoy como String. Pasa a ser Int.
- **Comparar un Int con un Float** por encima de 2⁵³ tiene que ser exacto: convertir el Int a Float lo redondea.
- En el navegador, medido en un bucle aislado y no en el motor: `Number` con salida a `BigInt` no fue más lento que hoy
  con números pequeños. Falta medirlo en `zymbol_vm.js`.

### 4. `std/proc`, fase 1 — HECHO el 2026-12-25

Según `PROCESSES.md`: con tuberías, sin terminal. `start`, `write`, `read`, `read_err`, `close_input`, `wait`, `stop`, en
los dos motores Rust; los del navegador rechazan el módulo. Una sola implementación, `zymbol_common::proc`.

- Lo que el documento no decía se resolvió al construir, y está en su § 7.
- Lo iniciado muere con el programa, comprobado en los dos motores: la última línea, un error, `--timeout`, SIGINT y
  SIGTERM (`cli_proc.rs`).
- De paso, D-15.
- **Windows, comprobado el 2026-12-26** en las máquinas de GitHub (`platforms.yml`): salieron GLB-173, 174 y 175, corregidos.
- Queda la fase 2, la terminal: `start_tty` y `resize`.

### 5. `std/web` y `net::request` (D-04, D-05) — HECHO el 2026-12-25

El diseño está en `zymbol-design/WEB_SERVICES.md`, con las cinco decisiones de abajo. `listen`, `next`, `reply`,
`reply_json`, `reply_bytes`, `body_bytes` y `close` en los dos motores Rust; `net::request` y `net::request_bytes`, en los
cuatro.

- Un servidor propio, sin dependencias, probado con un cliente de sockets (`cli_web.rs`): 400, 408, 413, 431, 501, 503 y
  505 los contesta él y el programa no se entera.
- Dos defectos de la v0.0.12 salieron al compartir el código de `std/net`: GLB-166 y GLB-167.
- **Windows y macOS, comprobados el 2026-12-26** (`platforms.yml`): en Windows se perdía la última respuesta (GLB-173), corregido.

### 6. Las cuatro ideas aplazadas de la v0.0.12 — HECHO el 2026-12-25

| Id | La idea | Decisión | Por qué |
|---|---|---|---|
| D-25 | IDEA-001: `std/ansi`, nombres para los colores | **No se hace.** La GUIDE lleva la tabla | Los cuatro juegos nombran el color por su papel y en su idioma (`BORDE`, `COMIDA`): unos nombres en inglés no los sustituyen. Los 16 primeros los pinta el tema de cada terminal, y `BRIGHT_GREEN` prometería un color que no se cumple |
| D-26 | IDEA-Z004: `<< :###2`, lectura con tipo y longitud | **Ya existía** desde la v0.0.7: `<< ###(2) "…" n`. El `+` de «positivo» no se añade | Es un límite entre muchos (1 a 6, potencia de 2…): cualquiera se dice con un `?` |
| D-27 | GAP-VMJS-001: `<<` dentro del comparador de `$^`, en el navegador | **Corregido.** La función corre en los marcos de la máquina y vuelve a la misma instrucción | También fallaba dentro de `$/` con `$>`, `$|` y `$<`, y mientras se ordenaba no se podía detener el programa. Cuesta hasta un 4 % al ordenar; los contadores siguen siendo los de Rust |
| D-28 | IDEA-TET-007: los símbolos de `#?` en una expresión | **Son texto**: `t == "##]"`, que ya funcionaba en los cuatro motores. Escrito sin comillas, el error ahora lo dice | Dos cierran un corchete o un paréntesis y dos los abren: como literales, `(t == ##))` sería ambiguo a la vista |

---

## Lo que queda para cerrar la versión

- **La premisa AGT-4: hecha** el 2026-12-26, con el sí del autor. Ya nombra `std/proc` y `std/web`.
- **Los manuales de la web** son un paso del lanzamiento, como en cada versión. Los 51 se adelantaron el 2026-12-26 y
  están en la rama: al cerrar hay que repasarlos contra lo que haya cambiado desde ese día y ponerles la fecha de salida.
- **`std/proc` y `std/web` en Windows y macOS: hecho** el 2026-12-26. Todas las pruebas de Rust corren allí en cada subida que
  toca los motores (`platforms.yml`).
- **`std/proc`, fase 2**: otro programa en un terminal (`zymbol-design/PROCESSES.md`). No está previsto en este plan.

---

## ZEBOL usa la v0.0.12

Sus oráculos leían `interpreter/target/release/zymbol`, que cambia con cada compilación de esta rama. Desde el 2026-12-24
usan una copia fija del binario v0.0.12, `ZEBOL/.trabajo/zymbol-0.0.12`.
