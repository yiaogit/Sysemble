# LX11 的脚本与原始输出

- `stale.py`：测量用的脚本。它借用 `engine/vm/linux/tests/control_test.py` 里起虚拟机的部分和那些环境变量，另外要 `STALE_TESTS`（那个文件所在的目录）；`STALE_CACHE` 指定 virtiofsd 的另一种缓存策略，经一个包装脚本加上，辅助进程本身没有这个开关。
- `auto.txt`：默认策略，也就是现在用的。
- `metadata.txt`、`never.txt`：另外两种策略。

每行 `READ` 是一次：前面是宿主改文件之前客户机读到的，后面是改完之后读到的内容和它第一次出现的时间（秒，从改完后的第一次读算起），一共看 3 秒。
