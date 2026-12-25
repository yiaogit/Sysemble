#!/bin/bash
# suite.sh NAME VIRTIOFSD ARGUMENT...: runs in that machine.
name=$1; export SYSEMBLE_VM_VIRTIOFSD=$2; shift 2; [ -n "$SYSEMBLE_VM_VIRTIOFSD" ] || unset SYSEMBLE_VM_VIRTIOFSD
export E2E_CLI=$HOME/bin/sysemble E2E_TESTHOST=$HOME/bin/sysemble-testhost E2E_HELPER=$HOME/bin/sysemble-vm
export E2E_GUEST_TOOL=$HOME/sysemble/target/guest/x86_64/sysemble-guest SYSEMBLE_CHECKER_IMAGE_DIR=$HOME/sysemble/target/checker
export XDG_RUNTIME_DIR=/run/user/$(id -u)
# This machine has 8 GB: a workspace of 4 GB, a target of 2 and a checker are
# more than the runtime would allow itself here.
export SYSEMBLE_TEST_BUDGET_MEMORY_MB=${BUDGET:-6800}
cd ~/sysemble; mkdir -p ~/out
bash tools/e2e/runtime_real.sh --keep --tmp "${TMP_AT:-$HOME/e2e}/$name" "$@" > ~/out/$name.txt 2>&1; echo "END rc=$?" >> ~/out/$name.txt
