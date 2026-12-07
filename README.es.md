# Sysemble

[English](README.md) · **Español** · [简体中文](README.zh-CN.md)

Un banco de trabajo Linux para agentes de IA: máquinas virtuales reales que un agente puede arrancar en segundos, guardar en un punto de control, revertir y cederte a ti; y un banco de pruebas donde lo que el agente construye se arranca, se rompe a propósito y se juzga en una máquina en la que el agente no puede entrar.

> **Proyecto en fase inicial.** Esta página solo recoge lo que está implementado y respaldado por evidencias en este repositorio. Todo lo planificado se indica como tal.

## La idea

Un agente puede diseñar y construir un sistema Linux por su cuenta. Lo que le falta es un lugar seguro donde hacerlo: una máquina que pueda romper y rebobinar, una forma de arrancar lo que ha construido y ver el resultado, un juez al que no pueda convencer y un registro de lo ocurrido. Sysemble ofrece eso y deja la arquitectura en manos del agente.

## Cómo encajan las piezas

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/architecture.es.dark.svg">
  <img src="docs/assets/readme/architecture.es.light.svg" alt="Diagrama: el comando sysemble del agente y tu aplicación de escritorio llegan a un mismo entorno de ejecución alojado en la aplicación; el entorno arranca un proceso auxiliar por máquina virtual; el puesto de trabajo es una máquina virtual Linux donde el agente construye y arranca sus sistemas en máquinas de prueba; una máquina cerrada en la que el agente no puede entrar repite las mismas comprobaciones y guarda las evidencias.">
</picture>

El comando `sysemble` del agente y tu aplicación de escritorio llegan al mismo entorno de ejecución, de modo que ambos ven los mismos puestos, tareas y registro. Cada máquina virtual la sostiene su propio proceso auxiliar. En su puesto, el agente construye un sistema y lo arranca en una *máquina de prueba*; una máquina cerrada, en la que el agente no puede entrar, vuelve a ejecutar las mismas comprobaciones y guarda las evidencias de lo que vio.

## Qué funciona hoy

*Se ejecuta en macOS con Apple silicon, mediante Virtualization.framework.*

### Puestos de trabajo para agentes

Un puesto de trabajo es una máquina virtual Linux que el agente maneja con el comando `sysemble`.

| El agente puede | Con |
| --- | --- |
| Arrancar un puesto con un repositorio montado en `/work` | `sysemble env up` |
| Ejecutar un comando, o un script paso a paso | `sysemble env exec`, `sysemble env run` |
| Guardar un punto de control, volver a uno o volver al inicio | `sysemble env checkpoint`, `env restore`, `env reset` |
| Ver qué cambió desde un punto de control | `sysemble env diff` |
| Seguir y cancelar tareas en segundo plano | `sysemble job status`, `job logs`, `job wait`, `job cancel` |
| Consultar el registro de cada petición, salvo las de solo lectura, y comprobar que su cadena no está rota | `sysemble history`, `sysemble history verify` |
| Detener, eliminar y limpiar | `sysemble env down`, `env rm`, `env finish`, `sysemble gc` |

Medido en un Mac con Apple silicon ([registro de aceptación](docs/acceptance/M1.md)):

| Arrancar un puesto | Comando corto (mediana) | Punto de control (mediana) | Restaurar | Detener |
| --- | --- | --- | --- | --- |
| unos 7,8 s | unos 18 ms | unos 0,26–0,4 s | unos 7 s | unos 0,8 s |

El número de puestos en ejecución y su memoria están limitados por un presupuesto; una petición que lo supera se rechaza con `SYSEMBLE_BUDGET_EXCEEDED` en lugar de admitirse a la fuerza.

Un punto de control es un clon del disco del puesto (con copia en escritura en APFS), tomado mientras el sistema de archivos está congelado y la máquina queda en pausa un instante.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/checkpoints.es.dark.svg">
  <img src="docs/assets/readme/checkpoints.es.light.svg" alt="Diagrama: el disco de un puesto a lo largo del tiempo, con dos puntos de control, un fallo y una restauración; y los pasos para guardar un punto de control: congelar el sistema de archivos, pausar la máquina, clonar el disco.">
</picture>

Evidencias: [tools/e2e/runtime_real.sh](tools/e2e/runtime_real.sh) (batería de extremo a extremo sobre una máquina virtual real, ejecutada por el hook previo al push en una máquina con Apple silicon), [crates/sysemble-runtime/tests/](crates/sysemble-runtime/tests/), [docs/acceptance/M1.md](docs/acceptance/M1.md).

### Arrancar lo que el agente construyó

Dentro de su puesto, el agente arranca la imagen de disco que ha construido en una **máquina de prueba**: una máquina x86_64 o arm64 emulada dentro del puesto y descrita por un `target.yaml` corto (la imagen, los discos adicionales, la memoria y cómo iniciar sesión).

| El agente puede | Con |
| --- | --- |
| Arrancarla, detenerla y ver hasta dónde ha llegado el arranque (firmware, cargador, kernel, init, inicio de sesión) | `sysemble target up`, `target down`, `target status`, `target wait` |
| Leer la consola serie y la pantalla (como texto o como imagen) | `sysemble target serial`, `target ui`, `target frame` |
| Escribir en ella, ejecutar comandos dentro y copiar archivos en ambos sentidos | `sysemble target input`, `target exec`, `target copy` |
| Guardar sus discos, devolverlos a un estado guardado y ver qué cambió | `sysemble target checkpoint`, `target restore`, `target diff` |

Leer la pantalla como texto tardó una mediana de 96 ms en modo texto y de 280 ms en modo gráfico ([aceptación de M2](docs/acceptance/M2-9-acceptance.md)).

### Comprobaciones, veredictos y evidencias

Una **comprobación** es un archivo YAML corto de pasos: arrancar, esperar a una etapa o a una línea de texto, afirmar sobre la salida de un comando, el registro serie o la pantalla, cortar la corriente. Siempre termina en uno de tres resultados: aprobada, suspendida o *sin conclusión*; este último cuando la herramienta no pudo averiguarlo, para que una comprobación nunca apruebe por casualidad.

- `sysemble check run` la ejecuta en el puesto, como una autoprueba que el agente puede observar.
- `sysemble verify` ejecuta el mismo archivo en una **máquina cerrada** en la que el agente no puede entrar: el anfitrión copia él mismo las entradas de la carpeta compartida y anota su resumen, arranca una máquina solo para esa tarea, ejecuta los pasos y la destruye. El agente solo ve el estado de la tarea y el resultado de los pasos terminados.
- Cada veredicto de `verify` deja un directorio de **evidencias** (las definiciones de la comprobación y de la máquina de prueba, el resumen de cada entrada, el resultado de cada paso, los registros serie y las capturas de pantalla) cuyo resumen se escribe en el registro de operaciones. `sysemble evidence verify` detecta cualquier cambio posterior. (Es una protección que detecta, no que impide; ver las limitaciones).
- `sysemble env tree` muestra sobre qué punto de control se emitió cada uno de estos veredictos.

Al cortar la corriente de una máquina de prueba mientras escribía y volver a arrancarla, se conservó cada escritura que había llevado al disco, 20 veces de 20; el coste fijo de un veredicto, además de la propia comprobación, es de unos 23 s ([aceptación de M2](docs/acceptance/M2-9-acceptance.md)).

### Escala y fallos

Una comprobación puede describir un sistema pequeño en vez de una sola máquina.

- **Varias máquinas de prueba** —hasta 8 en un puesto o en una máquina cerrada—, con nombre, en **redes con nombre** que no tienen salida al exterior. En una autoprueba, el propio puesto puede unirse a una red.
- **Fallos de enlace** en una interfaz de una máquina: retardo, variación y pérdida, en un sentido o en ambos; desenchufar el cable (el sistema ve caer el enlace) frente a perder todos los paquetes (no lo ve). En un Mac, un retardo de 100 ms añadió unos 100 ms al tiempo de ida y vuelta en un sentido y unos 200 ms en ambos; aplicarlo llevó unos 0,1 s.
- **Errores de escritura** en el disco de una máquina, **presión de memoria** mediante el balón y un **reloj** que avanza como uno con pila y se puede ajustar con la máquina apagada. Si un fallo no se pudo provocar, el paso queda *sin conclusión* en lugar de dejar que la comprobación apruebe.
- **Afirmaciones sobre puertos** (abiertos o cerrados) y **cortes de corriente** de una máquina mientras las demás siguen en marcha.
- **Una matriz**: una comprobación sobre combinaciones de ajustes de las máquinas (por ejemplo, memoria × firmware); con `verify` cada celda es un veredicto con sus propias evidencias (con `check run` las celdas son autopruebas), y una celda que no cabe en el presupuesto de memoria queda registrada como tal.
- **Bisección**: `sysemble bisect` toma un commit bueno y otro malo del repositorio, una orden de compilación y una comprobación, y recorre la línea de primeros padres entre ambos. Cada paso se extrae limpio y se compila en el puesto, y después se juzga en una máquina cerrada, con sus propias evidencias; el resultado nombra el primer commit malo o explica por qué no puede.
- **Historial**: las evidencias se pueden listar por puesto, imagen, comprobación, resultado, fecha y tarea; el índice que lo permite es derivado y se reconstruye a partir del registro cuando falta o está dañado.

El escenario de aceptación de este hito: dos máquinas, un cliente que escribe sin parar y un servidor que se actualiza; el servidor pierde la corriente en mitad de la migración de sus datos mientras al cliente se le desenchufa el cable; ambos vuelven y la comprobación afirma la versión nueva y que sobrevivió cada escritura confirmada. Aprueba con la migración correcta y suspende con una rota; la bisección sobre ocho commits encuentra el que la rompió.

Evidencias: [docs/plan/M3-contract.md](docs/plan/M3-contract.md) (§N14, los criterios de aceptación), [docs/acceptance/A-m3-milestone.md](docs/acceptance/A-m3-milestone.md), [tools/e2e/lib/m3_segment.sh](tools/e2e/lib/m3_segment.sh) (las comprobaciones en máquina real).

### El control sigue siendo tuyo

Una aplicación de escritorio aloja el entorno de ejecución y muestra lo que requiere tu atención.

- **Pendiente** va primero: una tarea fallida, un puesto con un problema, un puesto que tienes tomado.
- Al **tomar el control** de un puesto, los cambios nuevos del agente se rechazan hasta que lo **devuelvas**; los comandos que ya estaban en marcha terminan.
- **Historial** muestra lo que hicisteis el agente y tú, una frase por petición registrada.
- Un menú en la barra de menús ofrece las mismas acciones de tomar y devolver el control sin abrir la ventana.
- En chino y en inglés, con tema claro y oscuro, siguiendo al sistema. La interfaz aún no está en español.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/control.es.dark.svg">
  <img src="docs/assets/readme/control.es.light.svg" alt="Diagrama: un puesto lo controla el agente o lo controlas tú, y tomar el control y devolverlo solo se hace desde la aplicación; cada petición, salvo las de solo lectura, es una línea de un registro cuyas líneas se encadenan por su resumen.">
</picture>

Evidencias: [docs/design/0007-app-interface.md](docs/design/0007-app-interface.md), [docs/acceptance/A-interface.md](docs/acceptance/A-interface.md). La lista de comprobación manual está en [docs/acceptance/M1.md](docs/acceptance/M1.md) §9.

### Compilaciones de referencia

*Se ejecutan en la CI de Linux (root, mmdebstrap, QEMU/OVMF).*

- `sysemble validate` y `sysemble plan` comprueban un `buildspec.yaml` y generan un plan determinista. Los planes admiten bases Debian y Ubuntu; cualquier otra base se notifica como no admitida.
- A partir de una especificación se construye una imagen de disco Debian x86_64 (GPT, ESP, GRUB, UEFI; qcow2 o raw) y se arranca en QEMU con aserciones. La CI cubre un sistema mínimo y un escritorio XFCE.
- Se construye una ISO live x86_64 y se arranca desde la unidad óptica con aserciones.
- Un instalador desatendido pasa de la ISO live a un disco vacío y arranca desde ese disco. El instalador en modo texto tiene una prueba de humo con una inestabilidad conocida en los tiempos de espera.

Evidencias: [.github/workflows/ci.yml](.github/workflows/ci.yml) (`boot-smoke`, `desktop-smoke`, `live-smoke`, `install-smoke`, `tui-install-smoke`), [docs/acceptance/](docs/acceptance/) (`P0*.md`).

## Pruébalo

Necesitas las herramientas de Rust y `jq` o `python3`. Este flujo local termina en una ejecución de prueba; las compilaciones reales y las comprobaciones de arranque se hacen en la CI.

```bash
cargo test --workspace
cargo run -q -p sysemble-cli -- validate examples/debian-kde-dev.yaml
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/sysemble-plan.json
bash builders/debian/build.sh --plan /tmp/sysemble-plan.json --out /tmp/sysemble-out --dry-run
```

Para arrancar un puesto de trabajo en un Mac con Apple silicon, sigue [examples/env-basic](examples/env-basic/README.md) (en inglés).

## Limitaciones conocidas

- **No es una frontera de seguridad.** Un puesto es una máquina virtual independiente, pero eso no garantiza el aislamiento frente a código malicioso. El repositorio se monta por defecto en lectura y escritura, así que lo que ocurra dentro del puesto puede modificarlo.
- **Una autoprueba no deja evidencias.** `check run` da su resultado solo en la tarea; las evidencias salen de `verify` y de las matrices y bisecciones que se apoyan en él.
- **Las evidencias muestran los cambios; no los impiden.** Las evidencias y el registro se encadenan por su resumen, así que un cambio se detecta, pero alguien con acceso a tu cuenta de usuario puede borrarlos o reescribirlos. Una protección más fuerte está planificada.
- **Un punto de control cubre el disco del puesto, no el repositorio montado.**
- **Las máquinas de prueba son emuladas.** Una máquina de prueba es una máquina x86_64 o arm64 emulada por software dentro del puesto (o de la máquina cerrada), así que es mucho más lenta que el anfitrión: la imagen de nube de las pruebas tardó unos 30 s en llegar al inicio de sesión ([aceptación de M2](docs/acceptance/M2-9-acceptance.md)).
- **Detener un puesto corta la corriente de sus máquinas de prueba.** Ellas y sus redes siguen registradas y vuelven a arrancar con `sysemble target up`, pero lo que no habían escrito en disco se pierde.
- **La herramienta no configura las máquinas de prueba.** Las redes con nombre no tienen DHCP ni salida; el sistema bajo prueba se asigna sus propias direcciones.
- **La bisección solo sigue el primer padre**, con un máximo de 64 veredictos y 10 000 candidatos; las celdas de una matriz se ejecutan una tras otra.
- **Verificado solo en máquinas virtuales.** Las imágenes construidas arrancan en QEMU y los puestos funcionan bajo Virtualization.framework. Nada se ha verificado en hardware físico.
- **Sin firma formal.** La aplicación y su componente auxiliar llevan una firma ad hoc y no están notarizados; en otro Mac hay que retirar a mano la marca de cuarentena.
- **La especificación dice más de lo que hace el constructor.** El constructor respeta la base (solo `debian`), la lista de paquetes, el nombre de host tomado de `meta.name` y el formato de salida. Usuarios, configuración regional, servicios, parámetros del kernel, ajustes de seguridad y otros campos todavía no se aplican. La arquitectura del resultado es la de la máquina que ejecuta el constructor (x86_64 en la CI).
- **La compilación de referencia aún necesita el árbol de fuentes.** La aplicación incluye su propio entorno de ejecución, imagen, herramienta de línea de comandos y componente auxiliar, pero la compilación de referencia recurre a `builders/` en el repositorio.
- **Grupo de los archivos en `/work`.** En macOS, un archivo creado en el puesto vuelve al anfitrión con el usuario del anfitrión como propietario y con el grupo de la carpeta del repositorio.
- **`ping` en el puesto necesita `sudo`.** El `ping` de la imagen del puesto no tiene la capacidad de abrir un socket en bruto.
- **Lo que la comprobación del registro no ve.** `sysemble history verify` encuentra una línea alterada o eliminada cuando las posteriores no se han tocado. No detecta un registro recortado ni uno reescrito desde cierta línea hasta el final (lo que incluye reescribir solo la última). Las peticiones de solo lectura no se registran.
- **`env diff` y marcas de tiempo idénticas.** Una reescritura con el mismo tamaño y la misma hora de modificación se detecta igualmente por la hora de cambio. Solo si esa tampoco varía la comparación por defecto la pasa por alto; en ese caso usa `env diff --full`.

## Planificado

Aún no implementado. El plan vigente está en [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md); las decisiones de arquitectura, en [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md).

- **Interfaz y confianza.** La interfaz completa (registros en directo, tareas, explorar las evidencias), firma formal y notarización, puntos de aprobación, credenciales que nunca pasan por el agente y una protección más fuerte de las evidencias.
- **Más máquinas de prueba.** La compilación de referencia trasladada al puesto, máquinas arm64 que funcionan junto al puesto en vez de emuladas dentro de él, Android, perfiles de hardware virtual y un anfitrión Linux.
- **Evaluación** en escenarios complejos.

## Estructura del repositorio

| Directorio | Contenido |
| --- | --- |
| `docs/` | Decisiones de diseño, planes y registros de aceptación (en chino) |
| `spec/` | Esquemas JSON de las especificaciones de compilación, de los puestos y de la API |
| `examples/` | Ejemplos ejecutables |
| `crates/` | Espacio de trabajo de Rust: herramienta de línea de comandos, modelo central, entorno de ejecución, herramienta del sistema invitado |
| `builders/` | Constructor de Debian y recursos del instalador |
| `engine/` | Imagen del motor, imagen de los puestos, scripts del sistema invitado, componente auxiliar de macOS |
| `apps/desktop/` | Aplicación de escritorio |
| `tools/` | Validación, comprobaciones de arranque e instalación, batería de extremo a extremo y sus materiales |
| `tests/` | Batería de aceptación de caja negra |

## Licencia

MIT. Consulta [LICENSE](LICENSE).
