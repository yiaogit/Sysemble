# 示例：从封闭副本里取软件清单

[English](README.md) · [Español](README.es.md)

[check.yaml](check.yaml) 问正在运行的系统装着哪些软件包，并且期望其中两个没有装、一个装着。封闭判定时，回答写进证据，文件是 `sbom.cdx.json`，格式是 CycloneDX 1.5。

1. 把这个目录按同样的路径放进你的仓库，在 `target.yaml` 里写上你的镜像和登录方式。
2. 运行：`sysemble verify <工位> --file checks/examples/inventory/check.yaml --wait`。平级被测机（`backend: peer`）需要检验机的镜像。
3. 看结果：`sysemble evidence show <编号>` 写着证据在哪里；`sysemble evidence export <编号> --out <目录>` 会带上清单，报告里有它的说明。
4. 比较两次判定：`sysemble evidence sbom-diff <之前> <之后>`，给程序读加 `--json`。

**这份清单是什么。** 封闭副本运行时，它的包管理器（dpkg、rpm、pacman 或 apk）报告的内容。**不在里面的：** 手工拷进去的文件、容器里的内容、各语言自己的包管理器（pip、npm、cargo 等）装的包。包管理器说谎的系统，清单就是错的。它不说明有没有漏洞，也不说明许可。

- `expect` 里的名字是包管理器写的完整名字，没有通配，也不能写版本。
- 没有认识的包管理器，或者它没有答完整，这一步就没有结论，并写明原因；从不给半份清单。
- 同样的软件包得到逐字节相同的文件，里面没有日期。
- 自测（`sysemble check run`）也做这一步，但不留文件。

设计见 [0036](../../../docs/design/0036-software-inventory.md)。
