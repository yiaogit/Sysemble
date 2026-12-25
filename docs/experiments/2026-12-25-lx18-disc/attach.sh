#!/bin/bash
# attach.sh DIR HOW: start from the disc in DIR, attached one way or the other
# (sata, usb, usbdisk). DIR has install.iso, system.img and empty.img, as
# from_a_disc of engine/vm/linux/tests/target_test.py makes them.
dir=$1 how=$2; cd "$dir" || exit 1
cp /usr/share/edk2/x64/OVMF_VARS.4m.fd vars-$how.fd
case $how in
  usb) cd=(-device usb-bot,id=disc,bus=usb.0 -device scsi-cd,bus=disc.0,scsi-id=0,lun=0,drive=cd) ;;
  usbdisk) cd=(-device usb-storage,bus=usb.0,drive=cd) ;;
  sata) cd=(-device ide-cd,bus=ide.0,drive=cd) ;;
esac
rm -f mon-$how
timeout 40 qemu-system-x86_64 -nodefaults -no-user-config -machine q35,accel=kvm,smm=off -cpu host -smp 2 -m 1024 -display none \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/edk2/x64/OVMF_CODE.4m.fd -drive if=pflash,format=raw,file=vars-$how.fd \
  -device bochs-display -device qemu-xhci,id=usb -monitor unix:mon-$how,server=on,wait=off \
  -drive if=none,id=main,format=raw,file=empty.img,snapshot=on -device virtio-blk-pci,drive=main \
  -drive if=none,id=sys,format=raw,file=system.img,snapshot=on -device virtio-blk-pci,drive=sys \
  -blockdev driver=raw,node-name=cd,read-only=on,file.driver=file,file.filename=install.iso "${cd[@]}" \
  -device virtio-serial-pci -chardev file,id=c,path=serial-$how.log -device virtconsole,chardev=c &
sleep 14
python3 - "$how" <<'PY'
import socket, sys, time
s = socket.socket(socket.AF_UNIX); s.connect("mon-" + sys.argv[1]); time.sleep(.3)
s.sendall(("screendump shot-%s.png -f png\n" % sys.argv[1]).encode()); time.sleep(1.5); s.sendall(b"quit\n"); time.sleep(.5)
PY
wait
grep -a -o 'started=[a-z]*' serial-$how.log | head -1
