# LX12 的脚本与原始输出

- `remount.py`、`remount-auto.txt`：让客户机忘掉名字的两种办法，管不管用、要多久。`none` 是什么都不做，`remount` 是重新挂载 `/work`，`drop` 是往 `/proc/sys/vm/drop_caches` 写 2。时间在客户机里量，不含 `sudo` 与 SSH。
- `remount-never.txt`：同一个脚本，virtiofsd 换成 `--cache never --allow-mmap`（`STALE_CACHE`），只作比较。
- `syncfs.py`、`syncfs.txt`：重新挂载会不会让宿主把整个文件系统写到盘上。

两个脚本都借用 `engine/vm/linux/tests/control_test.py` 里起虚拟机的部分和那些环境变量，另外要 `STALE_TESTS`（那个文件所在的目录）。
