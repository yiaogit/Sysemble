echo '== versions =='
qemu-system-x86_64 --version | head -1
qemu-system-aarch64 --version | head -1
qemu-img --version | head -1
echo '== firmware =='
for f in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd /usr/share/AAVMF/AAVMF_CODE.no-secboot.fd /usr/share/AAVMF/AAVMF_VARS.fd; do if [ -f "$f" ]; then echo "yes $f $(stat -c %s "$f")"; else echo "no $f"; fi; done
echo '== other versions =='
git --version
ssh -V 2>&1
echo -n 'packages '; dpkg-query -f '.\n' -W | wc -l
echo '== tools =='
for c in qemu-system-x86_64 qemu-system-aarch64 qemu-img qemu-nbd ssh scp sftp ssh-keygen socat setsid timeout nohup kill sha256sum cksum base64 xxd od mkfs.vfat mcopy mmd sgdisk truncate dd python3 sshpass genisoimage xorriso cloud-localds nc; do p=$(command -v "$c" 2>/dev/null || true); if [ -n "$p" ]; then echo "yes $c $p"; else echo "no $c"; fi; done
