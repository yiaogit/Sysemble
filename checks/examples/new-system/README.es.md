# Ejemplo: un sistema hecho desde cero, revisado antes de arrancar

[English](README.md) · [简体中文](README.zh.md)

Las herramientas que buscan puntos débiles conocen las grandes distribuciones. Un sistema que construyes tú no tiene base de datos de paquetes ni una versión que ellas reconozcan, y casi todo lo que dicen de él es «no aplicable». Aquí quien lo construye escribe qué es el sistema, y todo lo que esté en el disco sin estar escrito es un hallazgo.

[build.sh](build.sh) construye el disco de *Fieldbox*, un sistema Linux muy pequeño: BusyBox, unos ajustes y una página web. [system.yaml](system.yaml) dice qué debe ser: sus partes y los archivos de cada una, sus cuentas, sus puertos y los programas que pueden dar más permisos. Nada del sistema se pone en marcha. Una máquina virtual aparte, sin red, abre una copia del disco en modo de solo lectura; por eso sirve antes del primer arranque y para cualquier procesador.

1. Copia este directorio en tu repositorio con la misma ruta. En [target.yaml](target.yaml), `arch` es el procesador para el que se hace el sistema.
2. Construye el disco en el puesto de trabajo:
   `sysemble env exec <puesto> -- sh /work/checks/examples/new-system/build.sh`
3. Revísalo cuantas veces quieras mientras lo construyes:
   `sysemble audit <puesto> out/fieldbox.raw --system checks/examples/new-system/system.yaml`
4. Para guardar las evidencias, pide un veredicto sellado:
   `sysemble verify <puesto> --file checks/examples/new-system/check.yaml --wait`

**Míralo encontrar algo.** `build.sh careless` hace `out/fieldbox-careless.raw` con ocho errores que nadie nota mientras el sistema arranca y funciona. Revisa ese disco con la misma orden:

| El error | La regla que lo encuentra |
| --- | --- |
| Una segunda cuenta con los permisos de root | `one-root-account` |
| root sin contraseña | `no-empty-password` |
| Cualquiera puede leer `/etc/shadow` | `account-files-protected` |
| Un programa escondido que convierte a cualquiera en root | `privileged-programs-accounted-for` |
| Un acceso por la red sin cifrar | `no-remote-shell-at-boot` |
| Cualquiera puede cambiar lo que se ejecuta al arrancar | `no-file-anyone-can-change` |
| Un programa al que le falta su biblioteca | `programs-can-start` |
| Una clave privada que comparten todas las copias del sistema | `no-secrets-on-disk` |

**Para tu propio sistema.** `sysemble audit <puesto> <disco> --draft system.yaml` escribe un primer borrador a partir de lo que hay en el disco. Léelo línea por línea y quita lo que no debería estar: una declaración que solo repite el disco no encuentra nada. Lo que hayas revisado y decidas conservar va en `accept`, con el motivo; sigue apareciendo en las evidencias. `sysemble audit --rules` muestra todas las reglas.

**Cuándo vale un «aprobado».** Antes de que cuente, la regla tiene que descubrir un error puesto a propósito para ella en otra copia de este mismo disco. Si no lo descubre, lo dice, y la comprobación queda sin conclusión.

**Lo que no demuestra.** Es el disco, no el sistema en marcha: los puertos abiertos, los ajustes activos del núcleo y los archivos que se crean al arrancar no están ahí. Para los puertos del sistema en marcha está `assert: {probe: {tcp_only: [8080]}}`: ningún otro puerto TCP puede estar abierto. No encontrar nada significa que las reglas de la lista no han encontrado nada. No significa que el sistema sea seguro ni que cumpla una norma; los números de requisitos públicos junto a una regla dicen con qué tiene que ver, no qué se cumple.

Diseño: [0038](../../../docs/design/0038-audit.md) (en chino).
