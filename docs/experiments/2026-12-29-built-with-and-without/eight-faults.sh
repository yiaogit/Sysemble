#!/bin/bash
# Pone en una COPIA del disco ocho descuidos típicos que no se ven mientras el aparato funciona.
#   bash poner-fallos.sh <disco.raw> <copia-con-fallos.raw>
set -euo pipefail
in=$1; out=$2; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
cp --sparse=always "$in" "$out"
read -r start size < <(sfdisk -J "$out" | python3 -c 'import json,sys
p=[x for x in json.load(sys.stdin)["partitiontable"]["partitions"] if x.get("name")=="raiz"][0]; print(p["start"],p["size"])')
dd if="$out" of="$t/fs" bs=512 skip="$start" count="$size" conv=sparse status=none
db() { debugfs -w -R "$1" "$t/fs" 2>/dev/null; }
get() { debugfs -R "dump $1 $2" "$t/fs" 2>/dev/null; }
put() { # archivo destino modo
  db "rm $2" >/dev/null || true; db "write $1 $2" >/dev/null; db "sif $2 mode $3"; db "sif $2 uid 0"; db "sif $2 gid 0"; }
get /etc/passwd "$t/passwd"; get /etc/shadow "$t/shadow"; get /etc/inittab "$t/inittab"
bb=/bin/busybox; get $bb "$t/busybox"; [ -s "$t/busybox" ] || { echo "no hay $bb" >&2; exit 1; }
[ -s "$t/inittab" ] || { echo "no hay /etc/inittab" >&2; exit 1; }
# 1. Una segunda cuenta con todos los permisos, olvidada de una prueba.   2. El administrador, sin contraseña.
echo 'svc:x:0:0:servicio:/root:/bin/sh' >>"$t/passwd"; echo 'svc:!:20000:0:99999:7:::' >>"$t/shadow"
sed -i 's/^root:[^:]*:/root::/' "$t/shadow"
put "$t/passwd" /etc/passwd 0100644
# 3. El archivo de contraseñas lo puede leer cualquiera.
put "$t/shadow" /etc/shadow 0100644
# 4. Un programa escondido que convierte a cualquiera en administrador.
for d in /usr /usr/lib /usr/lib/fonts; do debugfs -R "stat $d" "$t/fs" 2>&1 | grep -q "Type: directory" || db "mkdir $d" >/dev/null; done
put "$t/busybox" /usr/lib/fonts/.cache 0104755
# 5. Una entrada por la red sin contraseña ni cifrado.   6. Lo que arranca solo lo puede cambiar cualquiera.
echo '::respawn:/bin/busybox telnetd -F -l /bin/sh' >>"$t/inittab"
put "$t/inittab" /etc/inittab 0100777
# 7. Un programa al que le falta una pieza: falla el día que se necesita.
debugfs -R "stat /usr/bin" "$t/fs" 2>&1 | grep -q "Type:" || db "mkdir /usr/bin" >/dev/null
cp "$(command -v sfdisk)" "$t/sfdisk"; put "$t/sfdisk" /usr/bin/sfdisk 0100755
# 8. La misma clave secreta en todos los aparatos.
debugfs -R "stat /etc/claves" "$t/fs" 2>&1 | grep -q "Type:" || db "mkdir /etc/claves" >/dev/null
printf -- '-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIExampleExampleExampleExampleExampleExampleEx\n-----END PRIVATE KEY-----\n' >"$t/clave"
put "$t/clave" /etc/claves/aparato.pem 0100600
e2fsck -fy "$t/fs" >"$t/fsck" 2>&1 || [ $? -le 1 ] || { cat "$t/fsck"; exit 1; }
dd if="$t/fs" of="$out" bs=512 seek="$start" conv=notrunc,sparse status=none
echo "$out: ocho fallos puestos"
