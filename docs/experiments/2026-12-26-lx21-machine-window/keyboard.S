.code16
.globl _start
_start:
  cli
  xor %ax,%ax
  mov %ax,%ds
  mov %ax,%ss
  mov $0x7c00,%sp
  mov $0x3f9,%dx
  xor %al,%al
  out %al,%dx
  mov $0x3fb,%dx
  mov $0x80,%al
  out %al,%dx
  mov $0x3f8,%dx
  mov $1,%al
  out %al,%dx
  mov $0x3f9,%dx
  xor %al,%al
  out %al,%dx
  mov $0x3fb,%dx
  mov $3,%al
  out %al,%dx
  mov $0x3fa,%dx
  mov $0xc7,%al
  out %al,%dx
  mov $0x3f8,%dx
  mov $0x55,%al
  out %al,%dx
1: in $0x64,%al
  test $1,%al
  jz 1b
  in $0x60,%al
  mov %al,%bl
2: mov $0x3fd,%dx
  in %dx,%al
  test $0x20,%al
  jz 2b
  mov $0x3f8,%dx
  mov %bl,%al
  out %al,%dx
  jmp 1b
.org 510
.word 0xaa55
