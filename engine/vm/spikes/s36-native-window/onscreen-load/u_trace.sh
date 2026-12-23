#!/bin/bash
# u_trace.sh start | stop <trial>
# Records the guest kernel's virtio-gpu command trace events for one trial:
# every command queued to the device and every response from it, with times.
T=/sys/kernel/tracing
case "${1:-}" in
  start)
    sudo -n sh -c "echo 0 > $T/tracing_on; echo > $T/trace; echo 16384 > $T/buffer_size_kb; echo 1 > $T/events/virtio_gpu/enable; echo 1 > $T/tracing_on" 2>&1
    echo "trace=started enable=$(sudo -n cat $T/events/virtio_gpu/enable 2>&1)"
    echo "events=$(sudo -n ls $T/events/virtio_gpu 2>&1 | tr '\n' ' ')"
    ;;
  stop)
    sudo -n sh -c "echo 0 > $T/tracing_on; cat $T/trace > /tmp/u-trace.txt; chmod 644 /tmp/u-trace.txt; echo 0 > $T/events/virtio_gpu/enable; echo > $T/trace" 2>&1
    cp /tmp/u-trace.txt "/run/sysemble/out/trace-${2:-trial}.txt" 2>&1
    echo "trace=stopped lines=$(wc -l < /tmp/u-trace.txt)"
    ;;
  *) echo "usage: u_trace.sh start | stop <trial>" ;;
esac
