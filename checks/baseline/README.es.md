# Comprobaciones de seguridad básicas

[English](README.md) · [中文](README.zh.md)

Seis comprobaciones listas para usar en una máquina Linux reforzada. Cada una
trae su propio defecto plantado: un pequeño script que rompe exactamente la
propiedad que se comprueba. Si pasa en tu máquina y falla en una copia con el
defecto, la comprobación ha demostrado que sabe darse cuenta.

**Una base es un punto de partida, no una certificación.** Se cumplen seis
propiedades, hasta donde mira cada comprobación. De ahí no se deduce nada
sobre el resto de la máquina, ni se afirma el cumplimiento de ninguna norma
publicada.

| Comprobación | Pasa cuando | Su defecto |
| --- | --- | --- |
| [packet-filter-power-cut](packet-filter-power-cut/README.md) | las reglas del filtro de paquetes son las mismas después de un corte de corriente que antes | las reglas se pierden tras un apagado incorrecto |
| [declared-tcp-ports](declared-tcp-ports/README.md) | solo responden los puertos TCP declarados | algo escucha en el puerto 47021 |
| [ssh-keys-only](ssh-keys-only/README.md) | SSH acepta claves y nada más | se vuelven a aceptar contraseñas |
| [privileged-programs](privileged-programs/README.md) | no hay programas setuid o setgid ni capacidades de archivo fuera de la lista declarada | un programa setuid sin declarar |
| [services-after-reboot](services-after-reboot/README.md) | tras un reinicio, todos los servicios declarados están activos y ninguna unidad ha fallado | una unidad que falla en cada arranque |
| [audit-disk-full](audit-disk-full/README.md) | se siguen escribiendo registros de auditoría con el disco lleno | el registro está en el disco que se llena |

La página de cada comprobación (en inglés) dice qué demuestra, qué no, sus
parámetros y qué necesita en la máquina.

## Empezar

1. Copia `checks/baseline/` en tu repositorio con la misma ruta. Los archivos
   de comprobación nombran sus scripts por ella.
2. Describe tu máquina en `target.yaml`: su imagen y una clave SSH. El usuario
   debe ser root o poder usar `sudo` sin contraseña. La máquina debería ofrecer
   el inicio de sesión solo cuando su servidor SSH ya responde; una
   comprobación que llega demasiado pronto acaba sin conclusión, no en fallo.
3. Pon los valores de tu entorno en cada `params.conf`: puertos, programas con
   privilegios, servicios. Lee los valores por defecto antes de aceptarlos.
4. Escribe los nuevos resúmenes en los archivos de comprobación:
   `sh checks/baseline/pin.sh`.

## Ejecutar

| Método | Qué dice |
| --- | --- |
| `check.run`: `sysemble check run <entorno> --file checks/baseline/ssh-keys-only/check.yaml --wait` | una prueba propia mientras se trabaja; sin evidencia |
| `verify.run`: `sysemble verify <entorno> --file … --wait` | un veredicto sellado con evidencia |
| `verify.compare` | la misma comprobación en el estado anterior y posterior al trabajo: ¿se debe el resultado al trabajo? |
| `verify.probe`, con el `defect.sh` de la comprobación | la comprobación en una copia sellada con el defecto, donde tiene que fallar |

`verify.compare` juzga el propio puesto de trabajo y usa el
`check.workspace.yaml` que está junto a cada comprobación: véase
[Comparar el antes y el después](#comparar-el-antes-y-el-después).
`verify.probe` acepta cualquiera de los dos archivos.

**Máquinas pares** (`backend: peer`): estas comprobaciones entran en la máquina
por SSH. Por eso un veredicto sellado arranca otra máquina, la comprobadora, y
necesita su imagen; sin ella el veredicto se rechaza e indica dónde se buscó.

Una prueba con defecto solo dice algo si la comprobación pasa sin él. La que
falla de todos modos «detecta» cualquier cosa.

## Qué hay en un directorio

| Archivo | |
| --- | --- |
| `check.yaml` | la comprobación. Lleva el SHA-256 de los dos archivos que copia, así que quien confirma este archivo confirma también su contenido |
| `guest.sh` | juzga dentro de la máquina; su respuesta empieza por `baseline: ok` o `baseline: FAIL` |
| `params.conf` | los valores del entorno, `KEY=value`. Se lee, nunca se ejecuta |
| `defect.sh` | el defecto plantado: la línea 2 es `# defect: <nombre>` y la 3 `# breaks: <una línea>`. **Solo para una copia sellada**; nada lo deshace |
| `meta.json` | la marca `security_baseline` y los nombres de los archivos anteriores |
| `check.outside.yaml` | lo tienen dos comprobaciones: la misma propiedad vista desde fuera, por la máquina comprobadora (`assert: {probe: …}`). No copia nada y solo se ejecuta en un veredicto sellado sobre una máquina par: `verify.run`, no `check.run` |

La marca está en el propio archivo de comprobación: la línea de primer nivel
`security_baseline: {id: …, title: …}` indica una comprobación de seguridad
básica, y un `results.sarif` exportado usa su `id` como regla. La ejecución no
la mira. El `meta.json` que está junto al archivo repite la marca para los
programas que solo listan esta biblioteca, y `"defect"` nombra su script de
defecto.

Tras cambiar un script o los parámetros hay que ejecutar `pin.sh` otra vez;
`pin.sh --verify` dice qué no coincide. El propio archivo de comprobación
cambia entonces de resumen y la confirmación anterior deja de valer. Es
intencionado: con otros parámetros es otra comprobación.

## Límites

- Las comprobaciones preguntan a programas de la propia máquina (`nft`, `ss`,
  `sshd`, `getcap`, `systemctl`): la máquina informa sobre sí misma, y una cuyas
  herramientas mienten puede pasar. Los dos archivos desde fuera cubren parte
  de ese hueco: la comprobadora mira ella misma los puertos nombrados y el
  servicio SSH.
- Cada comprobación mira un momento, no un periodo.
- Están escritas para sistemas de la familia Debian con systemd. Si falta una
  herramienta, el resultado es un fallo que lo dice, nunca un aprobado.
- Un fallo cita como mucho 200 caracteres de lo encontrado; la salida completa
  está en la evidencia.

## Comparar el antes y el después

El disco de una máquina par no está en ningún punto de control, así que su
estado anterior al trabajo se pierde. Si la máquina que endureces es el propio
puesto de trabajo, usa la segunda forma de cada comprobación,
`check.workspace.yaml`: el mismo script, los mismos parámetros, el mismo
`security_baseline`, y `target.workspace.yaml` en lugar de `target.yaml`. Se
juzga una copia sellada de un punto de control; el puesto no se toca y no hace
falta la máquina comprobadora.

1. Guarda el estado anterior al trabajo: `sysemble env checkpoint <puesto>`.
2. Deja que se haga el trabajo.
3. `sysemble verify compare <puesto> --check checks/baseline/packet-filter-power-cut/check.workspace.yaml --base <punto> --wait`
4. `sysemble verify probe <puesto> --check checks/baseline/packet-filter-power-cut/check.workspace.yaml --wait`
   (`meta.json` nombra el defecto).

`caused` significa que antes fallaba y ahora pasa. `already_true`, que no se
debe al trabajo.

Lo particular de un puesto de trabajo:

- En la copia sellada hay reglas del script de arranque de Sysemble. Los
  parámetros de `packet-filter-power-cut` excluyen sus dos tablas
  (`IGNORE_TABLE`); sin esas líneas pasaría una máquina sin filtro.
- Sysemble también configura el servidor SSH del puesto, solo con claves, en
  cada arranque. Por eso `ssh-keys-only` da `already_true`, salvo que algo lo
  haya deshecho. Pon el usuario del puesto en `USER`: root no puede entrar.
- En la copia no existe `/work` ni hay salida a la red. Un servicio que
  necesite una de las dos cosas falla en `services-after-reboot`, antes y
  después del trabajo.
- Un puesto tiene más programas privilegiados que un servidor pequeño, entre
  ellos los de su escritorio: la primera ejecución de `privileged-programs` los
  enumera.
- `check.run` y la bisección no aceptan estos archivos.
