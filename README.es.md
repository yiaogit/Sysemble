# Sysemble

[English](README.md) · **Español** · [简体中文](README.zh-CN.md)

**Tu agente dice que funciona. Sysemble lo verifica.**

Un banco de trabajo Linux para agentes de programación, en tu propio ordenador. Los sandboxes le dan al agente una caja donde ejecutar código; Sysemble le da un banco de trabajo: construir un sistema Linux, arrancarlo en máquinas separadas, cortar la corriente a mitad de una escritura, desenchufar el cable de red, rebobinar en segundos y, al final, recibir el veredicto de una máquina sellada en la que el agente no puede entrar, con una prueba que otra persona puede verificar sin instalarlo.

Para el desarrollo, las pruebas y la verificación que necesitan una máquina entera —con su propio kernel, sus discos y su red—, no solo un proceso. Por ahora, solo invitados Linux. Funciona en Macs con Apple silicon y en [ordenadores x86_64 con Linux y KVM](#en-un-ordenador-con-linux), una parte más reciente y menos probada.

![Licencia: MIT](https://img.shields.io/badge/license-MIT-blue) ![Funciona en Macs con Apple silicon y en Linux x86_64](https://img.shields.io/badge/runs%20on-Apple--silicon%20Macs%20%7C%20x86__64%20Linux-555) ![Local: sin cuenta, sin nube](https://img.shields.io/badge/local-no%20account%2C%20no%20cloud-555) ![Estado: proyecto en fase inicial](https://img.shields.io/badge/status-early%20project-orange)

> **Proyecto en fase inicial.** Esta página solo recoge lo que está implementado y respaldado por evidencias en este repositorio. Todo lo planificado se indica como tal.

## Por qué

Un agente de programación puede escribir por su cuenta un sistema Linux, un servicio o una migración de datos. Lo que le falta es un lugar donde averiguar si el resultado funciona de verdad: una máquina que pueda romper y rebobinar, una forma de arrancar lo que ha construido y romperlo a propósito, un juez al que no pueda convencer y un registro de lo ocurrido. Sysemble ofrece eso en tu propio ordenador y deja la arquitectura en manos del agente.

## Qué puede hacer un agente

| | El agente puede | Para empezar |
| --- | --- | --- |
| **Trabajar** | Tener su propia máquina virtual Linux en unos 8 s, con tu repositorio en `/work`; ejecutar órdenes y scripts, seguir tareas en segundo plano | `sysemble env up`, `env exec`, `job wait` |
| **Rebobinar** | Guardar un punto de control en menos de medio segundo, volver a él en unos 7 s y ver qué cambió desde entonces | `env checkpoint`, `env restore`, `env diff` |
| **Arrancar** | Arrancar la imagen de disco que ha construido —x86_64 o arm64—, seguir sus etapas de arranque, leer su consola serie y su pantalla, teclear en ella, ejecutar órdenes dentro y copiar archivos de ida y vuelta | `target up`, `target wait`, `target ui`, `target exec` |
| **Examinar** | Pasar 29 reglas al disco del sistema que ha construido, sin arrancarlo: cuentas abiertas, programas que no pueden arrancar, claves olvidadas, ajustes débiles; cada aprobado se demuestra en ese mismo disco | `audit`, `audit --draft` |
| **Romper** | Poner hasta 8 máquinas de prueba en redes sin salida; cortar la corriente de una, desenchufar su cable, añadir retardo y pérdida, hacer que su disco falle al escribir, apretarle la memoria, cambiarle la hora | `net create`, `target link`, `target fault`, comprobaciones |
| **Demostrar** | Escribir una comprobación, ejecutarla como autoprueba y después hacer que la juzgue una máquina sellada que deja evidencias en las que cualquier cambio posterior se detecta; ejecutarla sobre una matriz de ajustes o usarla para biseccionar commits | `check run`, `verify`, `evidence verify`, `bisect` |
| **Respaldarlo** | Mostrar que el cambio se debe al trabajo y que la comprobación podía haber fallado; dejar escrito qué afirma haber hecho; exportar un informe que otros puedan verificar | `verify compare`, `verify probe`, `claim add`, `evidence export` |
| **Ceder el control** | Esperar tu aprobación donde la hayas pedido, pedirte que revises un punto de control, detenerse cuando tomas el control | `job wait`, `review request` |

## Para qué sirve

Cada uso indica si se ha aceptado como escenario en una máquina real en este repositorio, o si la capacidad existe pero el escenario no se ha aceptado como tal.

| Uso | Estado |
| --- | --- |
| Comprobar que la migración de datos de un servidor sobrevive a un corte de corriente a mitad de una actualización, mientras se desenchufa el cable de un cliente | Aceptado ([M3](docs/acceptance/A-m3-milestone.md), punto 9) |
| Encontrar el commit que rompió un sistema: cada commit se compila en el puesto y se juzga en una máquina sellada | Aceptado ([M3](docs/acceptance/A-m3-milestone.md), punto 11) |
| Demostrar que un programa conserva lo que llevó al disco cuando se corta la corriente | Aceptado, 20 veces de 20 ([M2](docs/acceptance/M2-9-acceptance.md)) |
| Ver cómo se comportan dos máquinas con retardo, pérdida de paquetes y un cable desenchufado | Aceptado ([M3](docs/acceptance/A-m3-milestone.md), puntos 3–4) |
| Ver cómo se las arregla el software con errores de escritura en disco, presión de memoria y un reloj que salta | Aceptado ([M3](docs/acceptance/A-m3-milestone.md), puntos 5–7) |
| Ejecutar una comprobación sobre combinaciones de ajustes, como memoria × firmware | Aceptado ([M3](docs/acceptance/A-m3-milestone.md), punto 10) |
| Arrancar la imagen de nube de una distribución, seguirla hasta el inicio de sesión y leer su pantalla con exactitud | Aceptado ([M2](docs/acceptance/M2-9-acceptance.md)) |
| Comprobar un sistema construido contra una línea base mínima: inicio de sesión, puertos a la escucha, directorios con escritura para todos | Aceptado ([M4a](docs/acceptance/A-m4a-milestone.md), punto 9) |
| Probar un cambio arriesgado y rebobinar la máquina entera en segundos | Aceptado ([M1](docs/acceptance/M1.md)) |
| Pedir a una persona que revise un punto de control, con los dos veredictos y las últimas pantallas lado a lado | Aceptado ([M4a](docs/acceptance/A-m4a-milestone.md), puntos 6–7) |
| Arrancar una imagen de nube arm64 como máquina virtual junto al puesto y trabajar en ella por SSH | Aceptado en un solo Mac con una sola imagen de Debian ([MP](docs/plan/MP-contract.md)) |
| Saber si una máquina cumple un requisito gracias al cambio del agente o si ya lo cumplía antes | Aceptado en un solo Mac ([registro](docs/acceptance/MC-real-machine.md), R760–R771) |
| Comprobar un servidor reforzado frente a seis requisitos de seguridad, con comprobaciones que demuestran detectar su propio defecto | Aceptado en un solo Mac con una sola imagen de Debian ([registro](docs/acceptance/MC-real-machine.md), R790–R799 y R840–R846) |
| Trabajar sin red y repetir un veredicto a partir de sus evidencias exportadas | Aceptado en un solo Mac, en otro directorio personal y no en otro ordenador ([registro](docs/acceptance/MC-real-machine.md), R800–R809) |
| Mirar el disco de un sistema en construcción sin arrancarlo: cuentas, permisos, claves, qué arranca por sí solo, ajustes, cómo se compiló el núcleo | Aceptado en un Mac ([registro](docs/acceptance/AU-real-machine.md)) y en un ordenador con Linux ([registro](docs/acceptance/AU-linux-machine.md)); probado con las imágenes de 14 sistemas: ocho con los que se escribió y seis abiertos solo después, en los que a primera vista entre 7 y 27 de las 29 reglas dieron una respuesta demostrada. Lo que salió a la luz se ha corregido con la ayuda de otros cuatro sistemas, pero desde entonces no se ha mirado ninguno desconocido: [la prueba prevista](docs/plan/generality-test.md) está por hacer |
| Compilar un proyecto y pasar sus pruebas en una máquina Linux limpia y desechable | Posible, no aceptado como escenario |
| Arrancar y depurar kernels, sistemas init, cargadores de arranque o instaladores construidos por el agente | Posible, no aceptado como escenario |
| Reproducir un informe de error en una máquina nueva y entregar evidencias de lo ocurrido | Posible, no aceptado como escenario |

## Conecta tu agente

Los agentes manejan Sysemble con el comando `sysemble`; todas las órdenes que hablan con el entorno de ejecución aceptan `--json`, y también `validate`, `plan`, `version`, `skill`, `config` y `doctor`; `stages` y `help` no producen JSON. Habla inglés por defecto; `sysemble config set language zh` (o `--lang zh`, o `SYSEMBLE_LANG=zh`) cambia la guía, la ayuda y los mensajes al chino; las órdenes, los campos y los códigos no cambian. `sysemble skill` imprime una guía que corresponde a la versión instalada: qué órdenes usar en cada situación, cómo llamarlas con economía, y cada método con sus parámetros, resultados y códigos de error.

La aplicación de escritorio enlaza `sysemble` en `~/.local/bin` e instala una skill de entrada ([skills/sysemble/SKILL.md](skills/sysemble/SKILL.md)) para un agente cuya carpeta de ajustes encuentra. Para cualquier otro agente, añade estas líneas a sus instrucciones:

```text
Para el trabajo que necesita una máquina Linux entera y no solo un proceso
(construir o arrancar un sistema, probarlo con cortes de corriente, fallos de
red o errores de disco, volver atrás o emitir un veredicto con evidencias),
usa Sysemble. Antes de la primera orden de Sysemble en una tarea, ejecuta
`sysemble skill` y sigue lo que indique.
```

## Descárgalo

La [versión 0.1.0](https://github.com/yiaogit/Sysemble/releases/tag/v0.1.0) es la primera que se puede descargar. La imagen del puesto de trabajo, el entorno de ejecución, la línea de órdenes y las máquinas que juzgan y miran discos van dentro, así que después no hay que compilar ni bajar nada.

- **Un Mac con Apple silicon, macOS 14 o posterior.** Descomprime `Sysemble-0.1.0-macos-arm64.zip`, mueve `Sysemble.app` a *Aplicaciones* y ábrela. Apple no la ha certificado, así que macOS la rechaza la primera vez; permítela en *Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente*. Se ha usado en el único Mac en que se construyó, todavía no en otro.
- **Un ordenador Linux x86_64 con KVM.** `sudo apt install ./sysemble_0.1.0_amd64.deb` en Debian 13 y Ubuntu 26.04, `sudo pacman -U sysemble-0.1.0-1-x86_64.pkg.tar.zst` en Arch. Lo que necesita y lo que se ha probado allí está [más abajo](#en-un-ordenador-con-linux).

`SHA256SUMS`, en la misma página, tiene los resúmenes de lo que ya está. Ninguno de los paquetes está firmado.

## Pruébalo desde el código fuente

Necesitas las herramientas de Rust y `jq` o `python3`. Este flujo local termina en una ejecución de prueba; las compilaciones reales y las comprobaciones de arranque se hacen en la CI.

```bash
cargo test --workspace
cargo run -q -p sysemble-cli -- validate examples/debian-kde-dev.yaml
cargo run -q -p sysemble-cli -- plan examples/minimal-debian.yaml > /tmp/sysemble-plan.json
bash builders/debian/build.sh --plan /tmp/sysemble-plan.json --out /tmp/sysemble-out --dry-run
```

Para arrancar un puesto de trabajo en un Mac con Apple silicon, sigue [examples/env-basic](examples/env-basic/README.md) (en inglés).

## En un ordenador con Linux

Sysemble también funciona en un ordenador x86_64 con Linux y KVM. Es más reciente que la parte de Mac y se ha probado mucho menos, así que esta sección dice qué se ha probado y qué falta. No hay versión para ordenadores arm64 con Linux ni ninguna que funcione sin KVM.

**Qué necesita.** `/dev/kvm` accesible para tu usuario, QEMU, `virtiofsd` 1.13 o posterior, `passt`, el firmware OVMF y OpenSSH; el paquete declara esos programas como dependencias. El `.deb` es para Debian 13 o posterior y Ubuntu 26.04 o posterior; el `virtiofsd` de Ubuntu 24.04 es demasiado antiguo. Un sistema de archivos que pueda compartir bloques, como btrfs, hace que un punto de control sea rápido y pequeño; en ext4 cada uno es una copia completa de lo que contiene el disco.

**Instalación.** Descarga el paquete de [la versión publicada](https://github.com/yiaogit/Sysemble/releases/tag/v0.1.0). Para construirlo tú necesitas las herramientas de Rust, Docker (o podman con su orden `docker`), `zstd` y los archivos de desarrollo de GTK 3, WebKitGTK 4.1, librsvg y OpenSSL:

```bash
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
cargo fetch --locked
bash tools/build-guest.sh --arch x86_64
bash engine/vm/image/build-image.sh
bash engine/vm/bundle/build-bundle.sh
bash engine/vm/checker/build-checker.sh
bash engine/vm/reader/build-reader.sh
bash engine/vm/bundle/package-linux.sh --build --out target/linux/tree
bash engine/vm/bundle/pack-linux.sh arch target/linux/tree target/linux
sudo pacman -U target/linux/sysemble-*.pkg.tar.zst
```

En Debian y Ubuntu, escribe `deb` en lugar de `arch` e instala con `sudo apt install ./target/linux/sysemble_*_amd64.deb`. Después abre Sysemble desde el menú o ejecuta `sysemble env up`, que inicia la aplicación en segundo plano. El primer inicio desempaqueta la imagen de los puestos (15 s aquí). `sysemble doctor` dice qué falta. El paquete incluye también `sysemble-verify`, que comprueba evidencias exportadas y [funciona por sí solo](crates/sysemble-verify/README.md) (en inglés). La CI hace los dos paquetes en cada push, sin una imagen de puesto dentro; la imagen se construyó en el portátil de la tabla. La lista entera no se ha ejecutado de una vez en un ordenador recién instalado.

**Qué se ha probado.**

| Sistema | Qué se hizo |
| --- | --- |
| CachyOS (basado en Arch) en un portátil, btrfs, escritorio Hyprland sobre Wayland | La ejecución predeterminada completa de la batería en máquina real: 280 comprobaciones superadas, ninguna fallida, 22 omitidas ([registro](docs/acceptance/LX-real-machine.md)). El paquete instalado y usado en el escritorio: ventana, terminal, la ventana propia de una máquina, notificaciones, diálogo de contraseña ([registro](docs/experiments/2026-12-26-lx25-installed-on-a-desktop.md)) |
| Debian 13 y Arch, contenedores limpios | El paquete se instala, la aplicación arranca en una pantalla virtual y al desinstalarlo no queda nada; no se arrancó ningún puesto (CI, en cada push) |
| Debian 13, Ubuntu 26.04 y Arch, contenedores limpios en ese portátil | Los paquetes de la 0.1.0: instalados, un puesto arrancado, un disco construido en él y examinado, un veredicto sellado, y todo desinstalado sin que quedara nada del paquete ([registro](docs/experiments/2027-01-02-lx26-release-packages.md)) |
| Ubuntu 26.04, sistema mínimo limpio | Como en la fila de la CI, una vez ([registro](docs/experiments/2026-12-26-lx23-app-from-its-tree.md)) |
| Ubuntu 24.04 en una máquina virtual, ext4 | Funciona tras sustituir `virtiofsd` por la versión 1.13; los puntos de control tardaron 1,4 s y superaron el límite de 0,5 s de la batería ([registro](docs/experiments/2026-12-25-lx17-ubuntu.md)) |
| Sin probar | Cualquier otra distribución instalada en un ordenador, las que usan SELinux, como Fedora, los escritorios GNOME y KDE, dos pantallas, un método de entrada en la ventana de una máquina |

**Qué tiene el Mac y no tiene Linux.**

- **Credenciales.** No se puede registrar ninguna, así que tampoco asignarla a un puesto. Con la sesión iniciada, el lugar habitual para los secretos en un escritorio Linux se los da sin preguntar a cualquier programa tuyo, incluido un agente.
- **Suspender y reanudar.** La memoria de una máquina no se puede guardar; detén la máquina y arráncala desde su disco.
- **Sonido.** Las máquinas no tienen.
- **Leer texto en una imagen.** La consola de texto de una máquina emulada se lee con exactitud, como en un Mac. Una pantalla gráfica se puede ver y comparar, pero no leer: en una máquina `peer` se rechaza una comprobación que espere texto en la pantalla, y en una emulada la que necesita ese texto queda sin conclusión.
- **Máquinas arm64 junto al puesto.** Las máquinas `peer` y los discos de instalación tienen que ser x86_64, igual que en un Mac tienen que ser arm64. Una imagen de puesto hecha para uno no arranca en el otro.
- **Un icono en la barra de menús.** Al cerrar la ventana la aplicación sigue en marcha; al abrir Sysemble otra vez vuelve la ventana, y *Quit* está en el menú de la propia ventana.
- **Touch ID.** Las decisiones que te necesitan pasan por polkit, que pide tu contraseña de inicio de sesión en el diálogo de tu escritorio. Hacen falta el paquete instalado y un escritorio con un agente de polkit; sin ellos, esas decisiones se rechazan.

**Medido en ese portátil** (Core Ultra 5 135U, 15 GiB, btrfs; una ejecución):

| Arrancar un puesto | Orden corta (mediana) | Punto de control (mediana) | Restaurar | Detener |
| --- | --- | --- | --- | --- |
| 6,2 s | 30 ms | 0,31 s | 7,6 s | 0,9 s |

Cómo está hecho se explica en el [diseño 0037](docs/design/0037-linux-host.md).

## Cómo encajan las piezas

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/architecture.es.dark.svg">
  <img src="docs/assets/readme/architecture.es.light.svg" alt="Diagrama: el comando sysemble del agente y tu aplicación de escritorio llegan a un mismo entorno de ejecución alojado en la aplicación; el entorno arranca un proceso auxiliar por máquina virtual; el puesto de trabajo es una máquina virtual Linux donde el agente construye y arranca sus sistemas en máquinas de prueba; una máquina sellada en la que el agente no puede entrar repite las mismas comprobaciones y guarda las evidencias.">
</picture>

El comando `sysemble` del agente y tu aplicación de escritorio llegan al mismo entorno de ejecución, de modo que ambos ven los mismos puestos, tareas y registro. Cada máquina virtual la sostiene su propio proceso auxiliar. En su puesto, el agente construye un sistema y lo arranca en una *máquina de prueba*; una máquina sellada, en la que el agente no puede entrar, vuelve a ejecutar las mismas comprobaciones y guarda las evidencias de lo que vio.

## En detalle

*Se ejecuta en macOS con Apple silicon, mediante Virtualization.framework, y en Linux x86_64, mediante QEMU con KVM. El texto que sigue se escribió en un Mac y sus cifras se midieron allí; [En un ordenador con Linux](#en-un-ordenador-con-linux) enumera lo que Linux no tiene.*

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

**Máquinas de prueba `peer`.** Una máquina de prueba definida con `backend: peer` no es emulada: el proceso auxiliar la ejecuta como una máquina virtual arm64 junto al puesto y arranca una imagen de disco en bruto mediante EFI (por ejemplo, la imagen de nube arm64 de una distribución). Arrancarla y detenerla, seguir su arranque, su pantalla y su consola serie, el teclado y el puntero funcionan con las mismas órdenes. Con `network: ssh`, el valor por defecto, tiene una tarjeta de red por la que solo entra el SSH del entorno de ejecución: `target exec` y `target copy` funcionan con clave o con contraseña, y nada de lo que la máquina envía llega a ninguna parte; con `network: none` no tiene tarjeta. En un Mac, una imagen de nube de Debian 13 mostró el inicio de sesión unos 6 s después de `target up`, y 32 MiB entraron y salieron en 0,4 s en cada sentido ([contrato y notas de implementación](docs/plan/MP-contract.md)). Ahora una comprobación `check/v1` se puede autoprobar y recibir un veredicto sellado en ella ([contrato del segundo paquete](docs/plan/MP2-contract.md)); la máquina `peer` del veredicto no tiene tarjeta de red o, cuando la comprobación entra en ella (`copy`, `assert exec`, `assert file_sha256`), tiene una que solo lleva a una segunda máquina sellada con el cliente SSH ([contrato](docs/plan/MP2b-contract.md)).

### Comprobaciones, veredictos y evidencias

Una **comprobación** es un archivo YAML corto de pasos: arrancar, esperar a una etapa o a una línea de texto, afirmar sobre la salida de un comando, el registro serie o la pantalla, cortar la corriente. Siempre termina en uno de tres resultados: aprobada, suspendida o *sin conclusión*; este último cuando la herramienta no pudo averiguarlo, para que una comprobación nunca apruebe por casualidad.

- `sysemble check run` la ejecuta en el puesto, como una autoprueba que el agente puede observar.
- `sysemble verify` ejecuta el mismo archivo en una **máquina sellada** en la que el agente no puede entrar: el anfitrión copia él mismo las entradas de la carpeta compartida y anota su resumen, arranca una máquina solo para esa tarea, ejecuta los pasos y la destruye. El agente solo ve el estado de la tarea y el resultado de los pasos terminados.
- Cada veredicto de `verify` deja un directorio de **evidencias** (las definiciones de la comprobación y de la máquina de prueba, el resumen de cada entrada, el resultado de cada paso, los registros serie y las capturas de pantalla) cuyo resumen se escribe en el registro de operaciones. `sysemble evidence verify` detecta cualquier cambio posterior. (Es una protección que detecta, no que impide; ver las limitaciones).
- `sysemble env tree` muestra sobre qué punto de control se emitió cada uno de estos veredictos.

Un veredicto vale lo que vale su comprobación. Dos cosas impiden que una comprobación debilitada apruebe sin que se note: `--baseline minimal` añade comprobaciones que el agente no ha escrito (ver más abajo), y cuando el agente te pide revisar un punto de control, la comparación señala una comprobación que ha cambiado o que tiene menos afirmaciones que antes.

Al cortar la corriente de una máquina de prueba mientras escribía y volver a arrancarla, se conservó cada escritura que había llevado al disco, 20 veces de 20; el coste fijo de un veredicto, además de la propia comprobación, es de unos 23 s ([aceptación de M2](docs/acceptance/M2-9-acceptance.md)).

### Veredictos con un control

Que una comprobación apruebe dice poco si habría aprobado de todos modos. Estas cuatro cosas responden a lo que el aprobado deja abierto.

- **¿El cambio se debe al trabajo?** `sysemble verify compare` juzga la misma comprobación en el estado anterior al trabajo y en el posterior: `caused` (se logró), `already_true` (ya se cumplía), `regressed` (se estropeó) o `refuted` (no se logró). Funciona con las comprobaciones que juzgan el propio estado del puesto (`backend: workspace`): una copia del disco del punto de control arranca en una máquina sellada a la que solo llega el entorno de ejecución.
- **¿Podía haber fallado la comprobación?** `sysemble verify probe` provoca un defecto conocido en una copia sellada y repite la comprobación. Si sigue aprobando, no detecta ese defecto, y el resultado lo dice. Tu puesto no se toca.
- **¿Qué dice el agente que ha hecho?** `sysemble claim add` anota una afirmación y nombra la comprobación que puede demostrarla; `claim list` muestra qué dicen ahora las evidencias sobre cada una.
- **¿Ha leído alguien la comprobación?** Tú confirmas en la aplicación el texto exacto de una comprobación. Hasta entonces, la afirmación que respalda figura como `unconfirmed_check`, y cualquier edición anula la confirmación.

El repositorio trae seis **comprobaciones de seguridad** para empezar ([checks/baseline](checks/baseline/README.es.md)): el filtro de paquetes tras un corte de corriente, los puertos TCP declarados, SSH solo con clave, los programas con privilegios, los servicios fallidos tras un reinicio y el registro de auditoría con el disco lleno. Cada una trae el defecto que tiene que detectar. `assert probe` añade una mirada desde fuera, desde la máquina que comprueba, y `sbom` anota qué hay instalado en la máquina juzgada.

### Mirar desde fuera el disco de un sistema

`sysemble audit <disco>` lee el disco de un sistema sin arrancarlo, así que también sirve para uno a medio hacer y sin gestor de paquetes. Una máquina pequeña, sin tarjeta de red, monta una copia de solo lectura y recorre 29 reglas; no se ejecuta ningún programa del disco.

- **Las reglas se guían por lo que definen el núcleo y los formatos de archivo comunes**, no por qué distribución es: cuentas sin contraseña, programas que convierten en root a quien los llama, archivos que cualquiera puede cambiar, claves privadas, programas que no pueden arrancar, intérpretes de órdenes que se ofrecen al arrancar, los ajustes de SSH, cómo se compiló el núcleo y qué se le dice. `sysemble audit --rules` las enumera, con los números de los requisitos publicados con los que tienen que ver.
- **Un aprobado hay que ganárselo en este mismo disco.** Antes se plantan en una copia defectos del tipo de cada regla. La que no los nota todos, o no se ha examinado, no da respuesta. El informe dice qué se plantó y cuánto se notó.
- **Lo que no se puede saber se dice.** Una regla se cumple, no se cumple, no viene al caso o no tiene respuesta, y el informe nombra lo que no se miró.
- **Qué es intencionado lo dice quien hace el sistema.** Una declaración (`system.yaml`; `--draft` escribe una primera a partir del disco, para que la lea una persona) nombra las cuentas, los puertos y los programas con privilegios que debe haber. Lo que no figura en ella es un hallazgo; lo que alguien ha revisado se acepta en ella, con un motivo.
- Un paso `audit` en una comprobación lo hace parte de un veredicto sellado, con el informe en su evidencia.

Nunca dice que un sistema sea seguro ni que cumpla una norma. Qué puede mostrar el método y dónde termina se argumenta en el [diseño 0039](docs/design/0039-method.md); lo que hasta ahora ha hablado en su contra, y qué se cambió por ello, está en [el registro](docs/method/README.md).

### Evidencias que se pueden entregar

- `sysemble evidence export` escribe un informe que se abre en cualquier navegador (en inglés, español o chino), los registros originales, la parte del historial que cubre el veredicto y una lista de resúmenes; también JUnit y SARIF si los pides. `sysemble evidence sign` lo firma con tu propia clave SSH cuando lo apruebas en la aplicación.
- Quien lo recibe no necesita Sysemble. `shasum` y `ssh-keygen` pueden verificar el paquete, y `sysemble-verify`, un programa pequeño e independiente que se compila desde este repositorio, lo verifica entero y dice qué no coincide.
- `sysemble verify replay` repite un veredicto exportado en otra instalación, a partir de un punto de control o una imagen exportados, y compara los resultados.
- Con `sysemble config set offline true` se rechaza un puesto que pida red, y las imágenes entran como archivos (`sysemble image import`). En la prueba en máquina real, todo el entorno de ejecución estuvo en un sandbox de macOS que deniega las conexiones salientes: arrancó un puesto, dio un veredicto, lo exportó y lo repitió.

Evidencias: [docs/acceptance/MC-real-machine.md](docs/acceptance/MC-real-machine.md) (qué se ejecutó en una máquina real, qué falló al principio y qué no se ha probado), [docs/plan/MC-contract.md](docs/plan/MC-contract.md), diseños [0032](docs/design/0032-evidence-out.md)–[0036](docs/design/0036-software-inventory.md).

### Escala y fallos

Una comprobación puede describir un sistema pequeño en vez de una sola máquina.

- **Varias máquinas de prueba** —hasta 8 en un puesto o en una máquina sellada—, con nombre, en **redes con nombre** que no tienen salida al exterior. En una autoprueba, el propio puesto puede unirse a una red.
- **Fallos de enlace** en una interfaz de una máquina: retardo, variación y pérdida, en un sentido o en ambos; desenchufar el cable (el sistema ve caer el enlace) frente a perder todos los paquetes (no lo ve). En un Mac, un retardo de 100 ms añadió unos 100 ms al tiempo de ida y vuelta en un sentido y unos 200 ms en ambos; aplicarlo llevó unos 0,1 s.
- **Errores de escritura** en el disco de una máquina, **presión de memoria** mediante el balón y un **reloj** que avanza como uno con pila y se puede ajustar con la máquina apagada. Si un fallo no se pudo provocar, el paso queda *sin conclusión* en lugar de dejar que la comprobación apruebe.
- **Afirmaciones sobre puertos** (abiertos o cerrados) y **cortes de corriente** de una máquina mientras las demás siguen en marcha.
- **Una matriz**: una comprobación sobre combinaciones de ajustes de las máquinas (por ejemplo, memoria × firmware); con `verify` cada celda es un veredicto con sus propias evidencias (con `check run` las celdas son autopruebas), y una celda que no cabe en el presupuesto de memoria queda registrada como tal.
- **Bisección**: `sysemble bisect` toma un commit bueno y otro malo del repositorio, una orden de compilación y una comprobación, y recorre la línea de primeros padres entre ambos. Cada paso se extrae limpio y se compila en el puesto, y después se juzga en una máquina sellada, con sus propias evidencias; el resultado nombra el primer commit malo o explica por qué no puede.
- **Historial**: las evidencias se pueden listar por puesto, imagen, comprobación, resultado, fecha y tarea; el índice que lo permite es derivado y se reconstruye a partir del registro cuando falta o está dañado.

El escenario de aceptación de este hito: dos máquinas, un cliente que escribe sin parar y un servidor que se actualiza; el servidor pierde la corriente en mitad de la migración de sus datos mientras al cliente se le desenchufa el cable; ambos vuelven y la comprobación afirma la versión nueva y que sobrevivió cada escritura confirmada. Aprueba con la migración correcta y suspende con una rota; la bisección sobre ocho commits encuentra el que la rompió.

Evidencias: [docs/plan/M3-contract.md](docs/plan/M3-contract.md) (§N14, los criterios de aceptación), [docs/acceptance/A-m3-milestone.md](docs/acceptance/A-m3-milestone.md), [tools/e2e/lib/m3_segment.sh](tools/e2e/lib/m3_segment.sh) (las comprobaciones en máquina real).

### El control sigue siendo tuyo

Una aplicación de escritorio aloja el entorno de ejecución y muestra lo que requiere tu atención.

- **Pendiente** va primero: las peticiones que esperan tu aprobación, los puntos de control que el agente te pidió revisar y, después, una tarea fallida, un puesto con un problema, un puesto que tienes tomado.
- **Puntos de aprobación.** Eliminar un puesto, arrancar uno con acceso a la red, asignarle una credencial y abrir un puerto de tu Mac pueden configurarse para que esperen por ti (los dos últimos esperan por defecto). La petición queda en espera como una tarea hasta que la apruebes o la rechaces en la aplicación, con una nota si quieres, o hasta que caduque tras el plazo que fijes. Las reglas solo se cambian en la aplicación; si su archivo se modifica fuera de ella, todas las puertas que pueden desactivarse vuelven a activarse y Pendiente lo indica.
- **Revisión.** El agente puede pedirte que revises un punto de control. La comparación lo pone junto al último que confirmaste: lo que se hizo entre ambos, los dos veredictos, la última pantalla de cada uno y cuáles de las ocho reglas saltaron (por ejemplo, menos aserciones que antes o una comprobación cambiada). Lo confirmas o lo rechazas; la decisión aparece en `sysemble env tree` y en el resumen.
- **Credenciales.** Registras un token de acceso o una clave SSH en la aplicación; el valor se guarda en el llavero de macOS. Asignada a un puesto, la clave se ofrece a través de un agente SSH y el token a través de un asistente de credenciales de git, y ninguno se escribe en el disco del puesto. Una credencial nunca pasa por las peticiones ni las respuestas del agente ni entra en ningún registro que escriba la herramienta, y donde el valor de un token aparecería en lo que la herramienta entrega (una respuesta, un evento, el registro de una tarea, el historial, una evidencia) se sustituye por `[credential:<nombre>]`. Eso no significa que el agente no pueda obtenerla: el agente es root en su puesto, así que mientras la credencial está asignada puede usar la clave para firmar cualquier cosa y puede leer un token en el momento en que se usa. Por eso asignarla espera tu aprobación por defecto.
- **Líneas base.** `sysemble verify --baseline minimal` ejecuta, junto a las comprobaciones del agente, las que trae la aplicación: el aviso de inicio de sesión en menos de 300 s, nada escuchando fuera de la dirección de bucle local salvo SSH, ningún directorio con escritura para todos sin el bit sticky. Cada desviación se enumera y solo tú puedes eximirla, únicamente para ese veredicto.
- Al **tomar el control** de un puesto, los cambios nuevos del agente se rechazan hasta que lo **devuelvas**; los comandos que ya estaban en marcha terminan.
- **Usar la máquina tú mismo.** Tras tomar el control, puedes abrir el puesto o una máquina `peer` en una ventana nativa: el teclado y el ratón van a la máquina, la imagen se escala, hay pantalla completa y una opción del menú teclea en ella el texto de tu portapapeles (hasta 600 caracteres de un teclado estadounidense; si hay saltos de línea, pregunta antes). La ventana se cierra al devolver el control ([registro de aceptación](docs/acceptance/MV-on-screen.md)).
- **Abrir un puerto.** Un servidor de un puesto o de una máquina `peer` queda accesible en un puerto de `127.0.0.1` de tu Mac, y desde ningún otro sitio. Tú lo abres en la aplicación; el agente lo pide con `sysemble env forward`, que por defecto espera tu aprobación. Se cierra cuando la máquina se detiene, cuando devuelves el control y cuando termina el entorno de ejecución, y ninguno vuelve a abrirse solo ([registro en máquina real](docs/acceptance/NW-real-machine.md)). La primera vez, macOS pregunta si la aplicación puede buscar dispositivos en tu red local: esos dispositivos son sus propias máquinas virtuales.
- **Suspender y reanudar.** Aparta una máquina que has tomado, con su memoria: el Mac recupera esa memoria y más tarde los mismos programas siguen donde estaban. En nuestra prueba, un puesto tardó 1,5 s en guardarse y 2 s en volver; diez veces seguidas funcionó. Solo puedes hacerlo tú, en la aplicación, con un puesto con pantalla y con máquinas `peer`, y solo con la pantalla del Mac desbloqueada. Tras actualizar macOS o Sysemble ya no puede seguir: se descarta la memoria y se arranca desde el disco ([registro](docs/experiments/2026-12-25-s31-s37-suspend.md)).
- **Instalar un sistema desde un disco.** Indica en la aplicación una ISO de instalación tuya: una máquina arranca desde ella con un disco nuevo, instalas en su ventana y el resultado pasa a ser una imagen que las definiciones de máquinas de prueba nombran como `local:<nombre>`, también las del agente. Se pueden añadir discos e imágenes de memorias USB, y los discos se pueden ampliar. La máquina de instalación no tiene tarjeta de red, así que el disco debe ser un instalador completo para arm64; el agente no puede verla ni manejarla. Nuestra prueba automática instaló Debian 13 en un minuto aproximadamente ([registro](docs/experiments/2026-12-25-s39-install-from-disc.md)).
- **Salida a la red y sonido, solo si se piden.** Una máquina `peer` cuya definición dice `outbound: true` recibe una segunda tarjeta de red que llega a Internet; cada arranque te lo pregunta, también cuando la aprobación del acceso a la red está desactivada. Una máquina con pantalla puede tener salida de sonido, sin micrófono. La máquina que da un veredicto sellado no tiene ninguna de las dos cosas.
- **Máquinas** dedica una página a cada máquina: su imagen, quién la controla y su propia línea de tiempo. Lo que dice el agente y lo que muestra un veredicto sellado llevan marcas distintas en todas partes.
- **Registros** reúne los veredictos y las peticiones registradas de todas las máquinas en una lista que se puede filtrar; un veredicto se abre con sus pasos, capturas de pantalla y registro serie.
- Aprobar una exención, registrar una credencial y relajar las reglas piden antes a macOS que verifique al propietario del Mac (Touch ID o la contraseña de inicio de sesión).
- Notificaciones de peticiones nuevas y de tareas fallidas; la barra de menús muestra cuántas cosas esperan por ti y ofrece tomar y devolver el control sin abrir la ventana.
- En chino y en inglés, con tema claro y oscuro, siguiendo al sistema. La interfaz aún no está en español.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/control.es.dark.svg">
  <img src="docs/assets/readme/control.es.light.svg" alt="Diagrama: un puesto lo controla el agente o lo controlas tú, y tomar el control y devolverlo solo se hace desde la aplicación; cada petición, salvo las de solo lectura, es una línea de un registro cuyas líneas se encadenan por su resumen.">
</picture>

Evidencias: [docs/design/0007-app-interface.md](docs/design/0007-app-interface.md), [docs/plan/M4-contract.md](docs/plan/M4-contract.md) (Q15, los criterios de aceptación), [docs/acceptance/A-m4a-milestone.md](docs/acceptance/A-m4a-milestone.md), [tools/e2e/lib/m4_segment.sh](tools/e2e/lib/m4_segment.sh) (las comprobaciones en máquina real). Las listas de comprobación manual están en [docs/acceptance/M1.md](docs/acceptance/M1.md) §9 y en la tercera parte del registro de M4a.

### Compilaciones de referencia

*Se ejecutan en la CI de Linux (root, mmdebstrap, QEMU/OVMF).*

- `sysemble validate` y `sysemble plan` comprueban un `buildspec.yaml` y generan un plan determinista. Los planes admiten bases Debian y Ubuntu; cualquier otra base se notifica como no admitida.
- A partir de una especificación se construye una imagen de disco Debian x86_64 (GPT, ESP, GRUB, UEFI; qcow2 o raw) y se arranca en QEMU con aserciones. La CI cubre un sistema mínimo y un escritorio XFCE.
- Se construye una ISO live x86_64 y se arranca desde la unidad óptica con aserciones.
- Un instalador desatendido pasa de la ISO live a un disco vacío y arranca desde ese disco. El instalador en modo texto tiene una prueba de humo con una inestabilidad conocida en los tiempos de espera.

Evidencias: [.github/workflows/ci.yml](.github/workflows/ci.yml) (`boot-smoke`, `desktop-smoke`, `live-smoke`, `install-smoke`, `tui-install-smoke`), [docs/acceptance/](docs/acceptance/) (`P0*.md`).

## Cuándo encaja mejor otra cosa

Sysemble es una máquina virtual entera en un ordenador. Para cierto trabajo no tiene la forma adecuada:

- **El código solo necesita un proceso y un sistema de archivos**: una batería de pruebas, un linter, una aplicación web. Un contenedor o un sandbox en la nube arranca antes y necesita menos memoria.
- **Los agentes deben ejecutarse fuera de tu ordenador**, muchos a la vez o para otras personas. Usa un sandbox en la nube: Sysemble solo funciona en tu propio ordenador, y el número de sus puestos lo limita un presupuesto de memoria.
- **Necesitas invitados macOS, Windows o Android.** Los invitados de Sysemble son Linux; un gestor de máquinas virtuales general encaja mejor.

Sysemble es para el trabajo intermedio: lo que hace el agente es un sistema, o funciona sobre uno, y la pregunta es si sobrevive al arranque, a las caídas y a una mala red, con una respuesta respaldada por evidencias que puedes comprobar.

## Limitaciones conocidas

- **No es una frontera de seguridad.** Un puesto es una máquina virtual independiente, pero eso no garantiza el aislamiento frente a código malicioso. El repositorio se monta por defecto en lectura y escritura, así que lo que ocurra dentro del puesto puede modificarlo.
- **Una autoprueba no deja evidencias.** `check run` da su resultado solo en la tarea; las evidencias salen de `verify` y de las matrices y bisecciones que se apoyan en él.
- **Las evidencias muestran los cambios; no los impiden.** Las evidencias y el registro se encadenan por su resumen, así que un cambio se detecta, pero alguien con acceso a tu cuenta de usuario puede borrarlos o reescribirlos. Una protección más fuerte está planificada.
- **Un punto de control cubre el disco del puesto, no el repositorio montado.**
- **Las máquinas de prueba son emuladas, salvo las `peer`.** Una máquina de prueba es una máquina x86_64 o arm64 emulada por software dentro del puesto (o de la máquina sellada), así que es mucho más lenta que el anfitrión: la imagen de nube de las pruebas tardó unos 30 s en llegar al inicio de sesión ([aceptación de M2](docs/acceptance/M2-9-acceptance.md)).
- **Veredictos en máquinas `peer`.** Solo la arquitectura del anfitrión (arm64 en un Mac, x86_64 en Linux), arrancadas desde una imagen de disco en bruto con partición EFI; como mucho dos por puesto, dentro del mismo presupuesto de memoria. Una comprobación `check/v1` se puede autoprobar (`check run`) y recibir un veredicto sellado (`verify`, sin `baseline`). Todavía no: `check/v2`, matrices, bisección, líneas base ni `assert text`. Los pasos `copy`, `assert exec`, `assert file_sha256` y `assert probe` (la máquina que comprueba mira desde fuera un puerto TCP nombrado, o si SSH acepta contraseñas; no existe en una autoprueba) de un veredicto sellado necesitan la imagen de la máquina verificadora (la construye `engine/vm/checker/build-checker.sh`) y 512 MiB más ([registro en máquina real](docs/acceptance/MC-real-machine.md)). Limitaciones conocidas: el veredicto no tiene salida a ninguna red; la evidencia con `environment: virtualized` solo se reproduce en una máquina virtual `peer`, y el reconocimiento puede variar entre versiones del sistema anfitrión. Sin puntos de control; sin inyección de fallos salvo el `power_cut` de `check/v1`, y sin búfer de texto: la pantalla se lee por reconocimiento. Entrar por SSH exige que la imagen tome su dirección por DHCP y que el puesto esté en marcha, y su clave de anfitrión no se comprueba (igual que en las emuladas). Verificado en un solo Mac con una sola imagen de nube de Debian. En la máquina real, el coste fijo de un veredicto sellado, sin contar el arranque de la máquina de prueba ni los pasos de la comprobación, es de unos 0,2–0,5 s; llevar la imagen del veredicto de 3 GiB al almacén de artefactos tardó unos 6,0 s y crece con el tamaño de la imagen ([contrato MP2, §4](docs/plan/MP2-contract.md#4-先验证的事s35在这台-mac-上做第一包的真机套件就在这里跑过)).
- **Una comparación solo cubre el puesto.** Los discos de las máquinas de prueba no están en los puntos de control del puesto, así que las comprobaciones que las juzgan no tienen un antes y un después. `caused` significa que esa comprobación pasó de suspender a aprobar entre los dos estados; no dice quién ni qué lo causó.
- **La máquina juzgada responde con sus propios programas.** El sellado impide que el agente intervenga durante un veredicto. No puede saber si un disco preparado por el agente contiene programas que mienten.
- **Quien construye suele hacer también las preguntas.** La comprobación y la declaración las escribe casi siempre el mismo agente que construye el sistema. Un veredicto responde de cómo se ha mirado, no de si se ha preguntado lo suficiente: un hallazgo que la declaración acepta sigue en el informe, pero ya no impide el aprobado ([registro](docs/experiments/2027-01-02-who-writes-the-check.md)). Lee los dos archivos antes de fiarte de un aprobado.
- **La aplicación enseña la pantalla de la propia máquina.** Si un aparato tiene su interfaz en una página web, la aplicación no enseña esa página: con la máquina en marcha, abre el puerto desde su menú y mírala en un navegador. Mientras corre un veredicto sellado tampoco hay imagen.
- **Probado en poco todavía.** Estas comprobaciones se ejecutaron en un solo Mac y en un solo portátil con Linux, con una sola imagen de Debian en cada uno; los inventarios se tomaron allí de Debian, y de Fedora, Arch y Alpine solo en contenedores; ningún paquete se ha repetido en un segundo ordenador.
- **Mirar un disco solo ve lo que hay en el disco.** Sirve para encontrar lo que se olvidó o se configuró mal, no una puerta trasera que alguien esconde a propósito. No se buscan contraseñas ni tokens en archivos, ni programas con vulnerabilidades publicadas, y no se lee lo que hace el disco de memoria inicial. Un sistema que crea su raíz en el primer arranque, como Flatcar, no se puede leer, y el informe lo dice.
- **La instalación desde un disco se probó con un solo sistema.** Fue Debian 13 para arm64: una vez con las respuestas incluidas y sin nadie ante la ventana, y otra paso a paso en la ventana con el instalador de texto ([registro](docs/acceptance/MV-in-the-app.md)). Otros sistemas y los instaladores gráficos no se han probado. Un sistema muy pequeño puede no hacer caso del botón de encendido; la aplicación lo dice y deja la máquina en marcha.
- **La ventana no cambia la resolución del sistema invitado.** La imagen se escala y muestra como mucho unas 29 imágenes por segundo.
- **Detener un puesto corta la corriente de sus máquinas de prueba.** Ellas y sus redes siguen registradas y vuelven a arrancar con `sysemble target up`, pero lo que no habían escrito en disco se pierde.
- **La herramienta no configura las máquinas de prueba.** Las redes con nombre no tienen DHCP ni salida; el sistema bajo prueba se asigna sus propias direcciones.
- **La bisección solo sigue el primer padre**, con un máximo de 64 veredictos y 10 000 candidatos; las celdas de una matriz se ejecutan una tras otra.
- **Verificado solo en máquinas virtuales.** Las imágenes construidas arrancan en QEMU y los puestos funcionan bajo Virtualization.framework, o bajo KVM en Linux. Nada se ha verificado en hardware físico.
- **Sin firma formal.** La aplicación y su componente auxiliar llevan una firma ad hoc y no están notarizados; en otro Mac hay que retirar a mano la marca de cuarentena. Los paquetes de Linux no están firmados.
- **La verificación del propietario es la palabra de la aplicación.** El entorno de ejecución registra que la aplicación dijo haber verificado al propietario del Mac; no puede comprobarlo por sí mismo, porque ambos corren en el mismo proceso.
- **El enmascaramiento solo reconoce el valor exacto.** El valor de un token se sustituye donde aparece byte a byte (los campos que llevan base64 se decodifican antes). No se enmascaran los valores codificados, partidos o recortados, los que se ven en una pantalla, ni lo que los puestos y las máquinas de prueba escriben en sus propios discos. La lista de hosts de una credencial evita usarla en el sitio equivocado, no frena a un agente que quiera abusar de ella.
- **Un entorno de ejecución matado deja su agente de claves.** Tras un `kill -9`, el agente SSH de cada puesto sigue hasta que cierres la sesión (su socket está en un directorio privado y la siguiente asignación lo sustituye); los procesos de reenvío terminan unos 45 s después de que el puesto se detenga.
- **Las líneas base aún no están firmadas.** Cualquiera con acceso a tu cuenta de usuario puede modificar las líneas base que trae la aplicación.
- **La especificación dice más de lo que hace el constructor.** El constructor respeta la base (solo `debian`), la lista de paquetes, el nombre de host tomado de `meta.name` y el formato de salida. Usuarios, configuración regional, servicios, parámetros del kernel, ajustes de seguridad y otros campos todavía no se aplican. La arquitectura del resultado es la de la máquina que ejecuta el constructor (x86_64 en la CI).
- **La compilación de referencia aún necesita el árbol de fuentes.** La aplicación incluye su propio entorno de ejecución, imagen, herramienta de línea de comandos y componente auxiliar, pero la compilación de referencia recurre a `builders/` en el repositorio.
- **Grupo de los archivos en `/work`.** En macOS, un archivo creado en el puesto vuelve al anfitrión con el usuario del anfitrión como propietario y con el grupo de la carpeta del repositorio.
- **Un programa que ya está en marcha** en el puesto puede recibir `No such file` durante un segundo como mucho al abrir un archivo que se acaba de sustituir en el Mac, como hacen los editores al guardar. Una orden que empieza después del cambio ve el archivo nuevo ([medición](docs/experiments/2026-12-25-s42-shared-names.md)).
- **`ping` en el puesto necesita `sudo`.** El `ping` de la imagen del puesto no tiene la capacidad de abrir un socket en bruto.
- **Lo que la comprobación del registro no ve.** `sysemble history verify` encuentra una línea alterada o eliminada cuando las posteriores no se han tocado. No detecta un registro recortado ni uno reescrito desde cierta línea hasta el final (lo que incluye reescribir solo la última). Las peticiones de solo lectura no se registran.
- **`env diff` y marcas de tiempo idénticas.** Una reescritura con el mismo tamaño y la misma hora de modificación se detecta igualmente por la hora de cambio. Solo si esa tampoco varía la comparación por defecto la pasa por alto; en ese caso usa `env diff --full`.

## Planificado

Aún no implementado. El plan vigente está en [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md); las decisiones de arquitectura, en [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md).

- **Confianza.** Firma formal y notarización; una puerta de publicación que firma una declaración para un artefacto cuando sus comprobaciones y `minimal` pasan y tú lo apruebas; firmas sobre el registro; líneas base protegidas por la misma firma.
- **Más máquinas de prueba.** La compilación de referencia trasladada al puesto, los veredictos con varias máquinas `peer`, puntos de control e inyección de fallos, Android y perfiles de hardware virtual.
- **Una máquina virtual utilizable.** Crear una máquina desde un disco de instalación, añadir discos, y exportar e importar máquinas. El orden de trabajo está en [docs/plan/M-task-plan-v4.md](docs/plan/M-task-plan-v4.md); el primer diseño, en [docs/design/0027-usable-vm.md](docs/design/0027-usable-vm.md).
- **Evaluación** en escenarios complejos.

## Estructura del repositorio

| Directorio | Contenido |
| --- | --- |
| `docs/` | Decisiones de diseño, planes y registros de aceptación (en chino) |
| `spec/` | Esquemas JSON de las especificaciones de compilación, de los puestos y de la API |
| `examples/` | Ejemplos ejecutables |
| `checks/` | Comprobaciones de seguridad con sus defectos provocados y comprobaciones de ejemplo |
| `crates/` | Espacio de trabajo de Rust: herramienta de línea de comandos, modelo central, entorno de ejecución, herramienta del sistema invitado, verificador de evidencias independiente |
| `builders/` | Constructor de Debian y recursos del instalador |
| `engine/` | Imagen del motor, imagen de los puestos, scripts del sistema invitado, componentes auxiliares de macOS y de Linux |
| `apps/desktop/` | Aplicación de escritorio |
| `tools/` | Validación, comprobaciones de arranque e instalación, batería de extremo a extremo y sus materiales |
| `tests/` | Batería de aceptación de caja negra |
| `skills/` | La skill de entrada que la aplicación instala para un agente |

## Licencia

MIT. Consulta [LICENSE](LICENSE).
