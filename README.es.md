# Sysemble

[English](README.md) · **Español** · [简体中文](README.zh-CN.md)

Un banco de trabajo Linux para agentes de IA: máquinas virtuales reales que un agente puede arrancar en segundos, guardar en un punto de control, revertir y cederte a ti.

> **Proyecto en fase inicial.** Esta página solo recoge lo que está implementado y respaldado por evidencias en este repositorio. Todo lo planificado se indica como tal.

## La idea

Un agente puede diseñar y construir un sistema Linux por su cuenta. Lo que le falta es un lugar seguro donde hacerlo: una máquina que pueda romper y rebobinar, una forma de arrancar lo que ha construido y ver el resultado, y un registro de lo ocurrido. Sysemble pretende ofrecer exactamente eso y dejar la arquitectura en manos del agente.

## Qué funciona hoy

### Puestos de trabajo para agentes

*Se ejecuta en macOS con Apple silicon, mediante Virtualization.framework.*

Un puesto de trabajo es una máquina virtual Linux que el agente maneja con el comando `sysemble`.

| El agente puede | Con |
| --- | --- |
| Arrancar un puesto con un repositorio montado en `/work` | `sysemble env up` |
| Ejecutar un comando, o un script paso a paso | `sysemble env exec`, `sysemble env run` |
| Guardar un punto de control, volver a uno o volver al inicio | `sysemble env checkpoint`, `env restore`, `env reset` |
| Ver qué cambió entre dos puntos de control | `sysemble env diff` |
| Seguir y cancelar tareas en segundo plano | `sysemble job status`, `job logs`, `job wait`, `job cancel` |
| Consultar el registro de cada operación y comprobar que está íntegro | `sysemble history`, `sysemble history verify` |
| Detener, eliminar y limpiar | `sysemble env down`, `env rm`, `env finish`, `sysemble gc` |

Medido en un Mac con Apple silicon ([registro de aceptación](docs/acceptance/M1.md)):

| Arrancar un puesto | Comando corto (mediana) | Punto de control (mediana) | Restaurar | Detener |
| --- | --- | --- | --- | --- |
| unos 7,8 s | unos 18 ms | unos 260 ms | unos 7 s | unos 0,8 s |

El número de puestos en ejecución y su memoria están limitados por un presupuesto; una petición que lo supera se rechaza con `SYSEMBLE_BUDGET_EXCEEDED` en lugar de admitirse a la fuerza.

Evidencias: [tools/e2e/runtime_real.sh](tools/e2e/runtime_real.sh) (batería de extremo a extremo sobre una máquina virtual real, ejecutada por el hook previo al push en una máquina con Apple silicon), [crates/sysemble-runtime/tests/](crates/sysemble-runtime/tests/), [docs/acceptance/M1.md](docs/acceptance/M1.md).

### El control sigue siendo tuyo

Una aplicación de escritorio aloja el entorno de ejecución y muestra lo que requiere tu atención.

- **Pendiente** va primero: una tarea fallida, un puesto con un problema, un puesto que tienes tomado.
- Al **tomar el control** de un puesto, los cambios nuevos del agente se rechazan hasta que lo **devuelvas**; los comandos que ya estaban en marcha terminan.
- **Historial** muestra lo que hicisteis el agente y tú, una frase por operación.
- Un menú en la barra de menús ofrece las mismas acciones de tomar y devolver el control sin abrir la ventana.
- En chino y en inglés, con tema claro y oscuro, siguiendo al sistema. La interfaz aún no está en español.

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
- **Un punto de control cubre el disco del puesto, no el repositorio montado.**
- **Verificado solo en máquinas virtuales.** Las imágenes construidas arrancan en QEMU y los puestos funcionan bajo Virtualization.framework. Nada se ha verificado en hardware físico.
- **Sin firma formal.** La aplicación y su componente auxiliar llevan una firma ad hoc y no están notarizados; en otro Mac hay que retirar a mano la marca de cuarentena.
- **La especificación dice más de lo que hace el constructor.** El constructor respeta la base (solo `debian`), la lista de paquetes, el nombre de host tomado de `meta.name` y el formato de salida. Usuarios, configuración regional, servicios, parámetros del kernel, ajustes de seguridad y otros campos todavía no se aplican. La arquitectura del resultado es la de la máquina que ejecuta el constructor (x86_64 en la CI).
- **La compilación de referencia aún necesita el árbol de fuentes.** La aplicación incluye su propio entorno de ejecución, imagen, herramienta de línea de comandos y componente auxiliar, pero la compilación de referencia recurre a `builders/` en el repositorio.
- **Grupo de los archivos en `/work`.** En macOS, un archivo creado en el puesto vuelve al anfitrión con el usuario del anfitrión como propietario y con el grupo de la carpeta del repositorio.
- **`env diff` y marcas de tiempo idénticas.** Una reescritura con el mismo tamaño y la misma hora de modificación se detecta igualmente por la hora de cambio. Solo si esa tampoco varía la comparación por defecto la pasa por alto; en ese caso usa `env diff --full`.

## Planificado

Aún no implementado. El plan vigente está en [docs/plan/M-task-plan.md](docs/plan/M-task-plan.md); las decisiones de arquitectura, en [docs/design/0004-architecture-baseline.md](docs/design/0004-architecture-baseline.md).

- **Banco de pruebas.** Arrancar un sistema construido por el agente, comprobarlo y conservar las evidencias.
- **Escala e inyección de fallos.**

## Estructura del repositorio

| Directorio | Contenido |
| --- | --- |
| `docs/` | Decisiones de diseño, planes y registros de aceptación (en chino) |
| `spec/` | Esquemas JSON de las especificaciones de compilación y de los puestos |
| `examples/` | Ejemplos ejecutables |
| `crates/` | Espacio de trabajo de Rust: herramienta de línea de comandos, modelo central, entorno de ejecución |
| `builders/` | Constructor de Debian y recursos del instalador |
| `engine/` | Imagen del motor, imagen de los puestos, scripts del sistema invitado, componente auxiliar de macOS |
| `apps/desktop/` | Aplicación de escritorio |
| `tools/` | Validación, comprobaciones de arranque e instalación, batería de extremo a extremo |
| `tests/` | Batería de aceptación de caja negra |

## Licencia

MIT. Consulta [LICENSE](LICENSE).
