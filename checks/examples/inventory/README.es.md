# Ejemplo: inventario del software de la copia sellada

[English](README.md) · [简体中文](README.zh.md)

[check.yaml](check.yaml) pregunta al sistema en ejecución qué paquetes están instalados, y espera que dos de ellos no lo estén y que uno sí. En un veredicto sellado la respuesta queda en la evidencia como `sbom.cdx.json`, en formato CycloneDX 1.5.

1. Copie este directorio en su repositorio con la misma ruta, y ponga en `target.yaml` su imagen y su forma de acceso.
2. Ejecútelo: `sysemble verify <puesto> --file checks/examples/inventory/check.yaml --wait`. Con una máquina `backend: peer` hace falta la imagen de la máquina de comprobación.
3. Léalo: `sysemble evidence show <id>` dice dónde está la evidencia. `sysemble evidence export <id> --out <dir>` se lleva también el inventario, y el informe lo describe.
4. Compare dos veredictos: `sysemble evidence sbom-diff <antes> <después>`, con `--json` para programas.

**Qué es el inventario.** Lo que informó el gestor de paquetes de la copia sellada en ejecución: dpkg, rpm, pacman o apk. **No incluye** los archivos copiados a mano, el contenido de los contenedores ni los paquetes de los gestores propios de cada lenguaje (pip, npm, cargo y similares). Si el gestor de paquetes del sistema miente, el inventario es erróneo. No dice nada de vulnerabilidades ni de licencias.

- Un nombre en `expect` es el nombre completo tal como lo escribe el gestor de paquetes. No admite patrones ni versiones.
- Si ningún gestor de paquetes conocido tiene una base de datos, o si uno no responde por completo, el paso queda sin conclusión y dice por qué. Nunca hay un inventario a medias.
- Los mismos paquetes dan el mismo archivo, byte por byte. No contiene ninguna fecha.
- La autoprueba (`sysemble check run`) también hace este paso, pero no guarda ningún archivo.

Diseño: [0036](../../../docs/design/0036-software-inventory.md) (en chino).
