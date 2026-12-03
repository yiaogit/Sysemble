#!/usr/bin/env python3
"""Build the README figures.

Three figures, each in English, Spanish and Chinese, each in a light and a
dark variant: 18 SVG files written next to this script. Standard library only.

    python3 docs/assets/readme/build.py            # write the SVG files
    python3 docs/assets/readme/build.py --check DIR  # also write copies that
                                                     # carry data-maxw hints

A figure states only what the repository implements. Anything planned is
labelled as planned. When the wording in a README changes,
change the strings here and rebuild; do not edit the SVG files by hand.
"""

from __future__ import annotations

import sys
from pathlib import Path
from xml.sax.saxutils import escape

HERE = Path(__file__).resolve().parent
W = 960

THEMES = {
    "light": {
        "panel": "#f6f7f9",
        "panel_line": "#e3e6ea",
        "surface": "#ffffff",
        "sunken": "#eceff3",
        "line": "#d5dae1",
        "text": "#1b1f24",
        "muted": "#5c6570",
        "faint": "#8a93a0",
        "accent": "#2050c0",
        "accent_soft": "#e9effc",
        "accent_line": "#b7c8f1",
        "on_accent": "#ffffff",
        "ok": "#1a7f4b",
        "err": "#c0362c",
    },
    "dark": {
        "panel": "#15181c",
        "panel_line": "#2c323a",
        "surface": "#1d2126",
        "sunken": "#1a1d22",
        "line": "#39414c",
        "text": "#e8eaed",
        "muted": "#a3acb6",
        "faint": "#7b8591",
        "accent": "#8fb0ff",
        "accent_soft": "#1a2540",
        "accent_line": "#36508c",
        "on_accent": "#0d1524",
        "ok": "#5fd093",
        "err": "#ff8a80",
    },
}

SANS = {
    "en": "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif",
    "es": "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif",
    "zh": "-apple-system, BlinkMacSystemFont, 'PingFang SC', 'Microsoft YaHei', 'Noto Sans CJK SC', sans-serif",
}
MONO = "ui-monospace, SFMono-Regular, 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace"


def estimate(text: str, size: float) -> float:
    """Rough rendered width, on the generous side. Used only to lay out chips."""
    width = 0.0
    mono = False
    for ch in text:
        if ch == "`":
            mono = not mono
        elif mono:
            width += 0.62
        elif ord(ch) > 0x2E80:
            width += 1.0
        elif ch == " ":
            width += 0.30
        elif ch.isupper():
            width += 0.70
        else:
            width += 0.57
    return width * size


class Figure:
    def __init__(self, height: int, theme: str, lang: str, title: str, desc: str, check: bool):
        self.h = height
        self.c = THEMES[theme]
        self.lang = lang
        self.check = check
        self.out: list[str] = []
        self.title = title
        self.desc = desc
        self.markers: dict[str, str] = {}

    # -- primitives -------------------------------------------------------
    def rect(self, x, y, w, h, fill="surface", stroke="line", rx=12, dash=None, sw=1.25):
        attrs = [
            f'x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}"',
            f'fill="{self.c.get(fill, fill)}"',
        ]
        if stroke:
            attrs.append(f'stroke="{self.c.get(stroke, stroke)}" stroke-width="{sw}"')
        if dash:
            attrs.append(f'stroke-dasharray="{dash}"')
        self.out.append(f"<rect {' '.join(attrs)}/>")

    def text(self, x, y, s, size=16, weight=400, fill="text", anchor="start", maxw=None, spacing=None):
        """Text with `backtick` spans set in the monospace face."""
        parts = s.split("`")
        body = []
        for index, part in enumerate(parts):
            if not part:
                continue
            if index % 2:
                body.append(
                    f'<tspan font-family="{MONO}" font-size="{round(size * 0.92, 2)}">{escape(part)}</tspan>'
                )
            else:
                body.append(escape(part))
        attrs = [f'x="{x}" y="{y}" font-size="{size}" fill="{self.c.get(fill, fill)}"']
        if weight != 400:
            attrs.append(f'font-weight="{weight}"')
        if anchor != "start":
            attrs.append(f'text-anchor="{anchor}"')
        if spacing:
            attrs.append(f'letter-spacing="{spacing}"')
        if self.check and maxw:
            attrs.append(f'data-maxw="{maxw}"')
        self.out.append(f"<text {' '.join(attrs)}>{''.join(body)}</text>")

    def marker(self, color: str) -> str:
        key = color
        if key not in self.markers:
            self.markers[key] = f"a{len(self.markers)}"
        return self.markers[key]

    def path(self, d, color="muted", sw=1.75, dash=None, head=True):
        stroke = self.c.get(color, color)
        attrs = [f'd="{d}" fill="none" stroke="{stroke}" stroke-width="{sw}" stroke-linecap="round" stroke-linejoin="round"']
        if dash:
            attrs.append(f'stroke-dasharray="{dash}"')
        if head:
            attrs.append(f'marker-end="url(#{self.marker(stroke)})"')
        self.out.append(f"<path {' '.join(attrs)}/>")

    def line(self, x1, y1, x2, y2, **kw):
        self.path(f"M{x1} {y1}L{x2} {y2}", **kw)

    def circle(self, cx, cy, r, fill="surface", stroke="text", sw=2):
        s = f' stroke="{self.c.get(stroke, stroke)}" stroke-width="{sw}"' if stroke else ""
        self.out.append(f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="{self.c.get(fill, fill)}"{s}/>')

    def tick(self, x, y, color="ok"):
        """A check mark whose box starts at (x, y), 14 px."""
        self.path(f"M{x + 2} {y + 7.5}l3.5 3.5l6.5 -7.5", color=color, sw=2, head=False)

    def cross(self, x, y, color="err"):
        self.path(f"M{x + 3} {y + 3}l8 8M{x + 11} {y + 3}l-8 8", color=color, sw=2, head=False)

    def dot(self, x, y, color="accent"):
        self.out.append(f'<circle cx="{x}" cy="{y}" r="3" fill="{self.c.get(color, color)}"/>')

    # -- output -----------------------------------------------------------
    def render(self) -> str:
        c = self.c
        defs = "".join(
            f'<marker id="{mid}" viewBox="0 0 10 10" refX="8.5" refY="5" markerWidth="7" markerHeight="7" '
            f'orient="auto-start-reverse"><path d="M1 1.5L9 5L1 8.5" fill="none" stroke="{color}" '
            f'stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></marker>'
            for color, mid in self.markers.items()
        )
        return (
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {self.h}" width="{W}" height="{self.h}" '
            f'role="img" aria-labelledby="t d" font-family="{SANS[self.lang]}">\n'
            f'<title id="t">{escape(self.title)}</title>\n<desc id="d">{escape(self.desc)}</desc>\n'
            f"<defs>{defs}</defs>\n"
            f'<rect x="0.5" y="0.5" width="{W - 1}" height="{self.h - 1}" rx="16" fill="{c["panel"]}" '
            f'stroke="{c["panel_line"]}"/>\n' + "\n".join(self.out) + "\n</svg>\n"
        )


# ---------------------------------------------------------------------------
# Figure 1: how the parts fit together
# ---------------------------------------------------------------------------

ARCH = {
    "en": {
        "title": "How Sysemble fits together",
        "desc": "The agent's sysemble command and your desktop app both reach one runtime hosted inside "
        "the app. The runtime starts one helper process per virtual machine. The workspace is a Linux "
        "virtual machine where the agent has root. A closed machine that the agent cannot enter "
        "computes env diff today; using it for verdicts on what the agent built is planned.",
        "agent": ("AI agent", "calls the `sysemble` command"),
        "you": ("You", "desktop app and menu bar"),
        "socket": ("local socket", "same user only"),
        "inproc": "inside the app",
        "runtime": ("Runtime", "hosted inside the desktop app"),
        "chips": ["Workspaces", "Jobs", "Control", "Operation record", "Budget", "Cleanup"],
        "helper": ("`sysemble-vm` helper", "one process per machine"),
        "ws": ("Workspace", "a Linux virtual machine"),
        "ws_points": ["the agent has root", "your repository at `/work`", "commands run over SSH", "its disk can be saved and rewound"],
        "closed": ("Closed machine", "created for one job, then destroyed"),
        "closed_points": ["closed to the agent", "no repository mounted", "computes `env diff` today"],
        "planned": ("Planned", "verdicts on what the agent built"),
    },
    "es": {
        "title": "Cómo encajan las piezas de Sysemble",
        "desc": "El comando sysemble del agente y tu aplicación de escritorio llegan al mismo entorno de "
        "ejecución, alojado dentro de la aplicación. El entorno arranca un proceso auxiliar por máquina "
        "virtual. El puesto de trabajo es una máquina virtual Linux donde el agente tiene root. Una "
        "máquina cerrada, en la que el agente no puede entrar, calcula hoy env diff; usarla para "
        "emitir veredictos sobre lo que construye el agente está previsto.",
        "agent": ("Agente de IA", "usa el comando `sysemble`"),
        "you": ("Tú", "aplicación de escritorio y barra de menús"),
        "socket": ("socket local", "solo el mismo usuario"),
        "inproc": "dentro de la aplicación",
        "runtime": ("Entorno de ejecución", "alojado dentro de la aplicación de escritorio"),
        "chips": ["Puestos", "Tareas", "Control", "Registro de operaciones", "Presupuesto", "Limpieza"],
        "helper": ("auxiliar `sysemble-vm`", "un proceso por máquina"),
        "ws": ("Puesto de trabajo", "una máquina virtual Linux"),
        "ws_points": ["el agente tiene root", "tu repositorio en `/work`", "los comandos van por SSH", "su disco se puede guardar y rebobinar"],
        "closed": ("Máquina cerrada", "se crea para una tarea y luego se destruye"),
        "closed_points": ["cerrada al agente", "sin repositorio montado", "hoy calcula `env diff`"],
        "planned": ("Previsto", "veredictos sobre lo construido"),
    },
    "zh": {
        "title": "Sysemble 的各个部件",
        "desc": "agent 调用的 sysemble 命令和你用的桌面 App 连到同一个运行时，运行时装在 App 进程里。"
        "运行时为每台虚拟机启动一个辅助进程。工位是一台 Linux 虚拟机，agent 在里面有 root 权限。"
        "封闭检验机是一台 agent 进不去的机器，现在用来算 env diff；用它对 agent 造出的系统下判定还在计划中。",
        "agent": ("AI agent", "调用 `sysemble` 命令"),
        "you": ("你", "桌面 App 与菜单栏"),
        "socket": ("本机套接字", "只接受同一用户"),
        "inproc": "在 App 进程内",
        "runtime": ("运行时", "装在桌面 App 的进程里"),
        "chips": ["工位", "任务", "控制权", "操作记录", "预算", "回收"],
        "helper": ("辅助进程 `sysemble-vm`", "每台虚拟机一个"),
        "ws": ("工位", "一台 Linux 虚拟机"),
        "ws_points": ["agent 有 root 权限", "你的仓库挂载在 `/work`", "命令经 SSH 执行", "磁盘可以存档和回退"],
        "closed": ("封闭检验机", "为一次任务创建，用完即销毁"),
        "closed_points": ["agent 进不去", "不挂载仓库", "现在用来算 `env diff`"],
        "planned": ("计划中", "对 agent 造出的系统下判定"),
    },
}


def architecture(theme: str, lang: str, check: bool) -> str:
    s = ARCH[lang]
    f = Figure(660, theme, lang, s["title"], s["desc"], check)

    # Who talks to Sysemble.
    for x, key in ((40, "agent"), (520, "you")):
        f.rect(x, 40, 400, 84)
        f.text(x + 24, 76, s[key][0], size=18, weight=600, maxw=352)
        f.text(x + 24, 102, s[key][1], size=15, fill="muted", maxw=352)

    f.line(240, 124, 240, 194)
    f.text(256, 156, s["socket"][0], size=14, fill="muted", maxw=230)
    f.text(256, 174, s["socket"][1], size=14, fill="faint", maxw=230)
    f.line(720, 124, 720, 194)
    f.text(736, 164, s["inproc"], size=14, fill="muted", maxw=180)

    # The runtime.
    f.rect(40, 196, 880, 140, fill="accent_soft", stroke="accent_line")
    f.text(64, 232, s["runtime"][0], size=18, weight=600, fill="accent", maxw=400)
    f.text(64, 256, s["runtime"][1], size=15, fill="muted", maxw=600)
    x = 64
    for chip in s["chips"]:
        w = round(estimate(chip, 15) + 28)
        f.rect(x, 280, w, 34, rx=17)
        f.text(x + w / 2, 302, chip, size=15, anchor="middle", maxw=w - 16)
        x += w + 12
    assert x - 12 <= 896, f"chips overflow in {lang}: {x}"

    # Down to the machines.
    f.line(240, 336, 240, 414)
    f.text(256, 370, s["helper"][0], size=14, fill="muted", maxw=230)
    f.text(256, 388, s["helper"][1], size=14, fill="faint", maxw=230)
    f.line(720, 336, 720, 414)

    f.rect(40, 416, 400, 204)
    f.text(64, 452, s["ws"][0], size=18, weight=600, maxw=352)
    f.text(64, 476, s["ws"][1], size=15, fill="muted", maxw=352)
    for i, point in enumerate(s["ws_points"]):
        y = 508 + i * 26
        f.dot(70, y - 5)
        f.text(86, y, point, size=15, maxw=330)

    # The closed machine exists and serves `env diff`; verdicts are planned.
    f.rect(520, 416, 400, 204)
    f.text(544, 452, s["closed"][0], size=18, weight=600, maxw=352)
    f.text(544, 476, s["closed"][1], size=15, fill="muted", maxw=352)
    for i, point in enumerate(s["closed_points"]):
        y = 508 + i * 26
        f.dot(550, y - 5)
        f.text(566, y, point, size=15, maxw=330)
    tag_w = round(estimate(s["planned"][0], 13.5) + 22)
    f.rect(544, 576, tag_w, 26, fill="panel", stroke="faint", rx=13, dash="4 3", sw=1)
    f.text(544 + tag_w / 2, 593.5, s["planned"][0], size=13.5, weight=600, fill="muted", anchor="middle", maxw=tag_w - 14)
    f.text(544 + tag_w + 10, 594, s["planned"][1], size=15, fill="muted", maxw=342 - tag_w)

    return f.render()


# ---------------------------------------------------------------------------
# Figure 2: checkpoints
# ---------------------------------------------------------------------------

CKPT = {
    "en": {
        "title": "Checkpoints: try, save, rewind",
        "desc": "A workspace disk over time: start, two checkpoints, a failure, a diff of what changed "
        "since the second checkpoint, and a restore back to it. Taking a checkpoint freezes the "
        "filesystem, pauses the machine, clones the disk, then resumes and thaws; about 0.26 to 0.4 s in "
        "total. Memory and the mounted repository are not part of a checkpoint.",
        "label": "THE WORKSPACE DISK OVER TIME",
        "start": "Start",
        "reset": "`env reset` returns the disk here",
        "cp": "Checkpoint {n}",
        "broke": "Something breaks",
        "diff": "`env diff` · what changed",
        "restore": "`env restore` · about 7 s",
        "how": "Taking a checkpoint",
        "frozen": "filesystem frozen",
        "paused": "machine paused",
        "cloned": "disk cloned · copy-on-write",
        "total": "about 0.26–0.4 s from start to finish (median of a run)",
        "notes": [
            "A checkpoint saves the disk, not memory: running processes do not survive a restore.",
            "The mounted repository lives outside the disk and is not included.",
        ],
    },
    "es": {
        "title": "Puntos de control: probar, guardar, rebobinar",
        "desc": "El disco de un puesto a lo largo del tiempo: inicio, dos puntos de control, un fallo, "
        "la comparación de lo que cambió desde el segundo punto de control y una restauración a ese "
        "punto. Guardar un punto de control congela el sistema "
        "de archivos, pausa la máquina, clona el disco y después reanuda y descongela; entre 0,26 y 0,4 s en "
        "total. La memoria y el repositorio montado no forman parte del punto de control.",
        "label": "EL DISCO DEL PUESTO A LO LARGO DEL TIEMPO",
        "start": "Inicio",
        "reset": "`env reset` devuelve el disco aquí",
        "cp": "Punto de control {n}",
        "broke": "Algo se rompe",
        "diff": "`env diff` · qué cambió",
        "restore": "`env restore` · unos 7 s",
        "how": "Cómo se guarda un punto de control",
        "frozen": "sistema de archivos congelado",
        "paused": "máquina en pausa",
        "cloned": "disco clonado · copia en escritura",
        "total": "unos 0,26–0,4 s de principio a fin (mediana de una ejecución)",
        "notes": [
            "Un punto de control guarda el disco, no la memoria: los procesos en marcha no sobreviven a una restauración.",
            "El repositorio montado está fuera del disco y no se incluye.",
        ],
    },
    "zh": {
        "title": "检查点：试、存、回退",
        "desc": "一台工位的磁盘随时间的变化：起点、两个检查点、一次故障、自第二个检查点以来改了什么的比较，以及恢复到第二个检查点。"
        "打检查点时先冻结文件系统、暂停虚拟机、克隆磁盘，再恢复运行并解冻，总共约 0.26 到 0.4 秒。"
        "内存和挂载进来的仓库不在检查点里。",
        "label": "工位磁盘随时间的变化",
        "start": "起点",
        "reset": "`env reset` 让磁盘回到这里",
        "cp": "检查点 {n}",
        "broke": "出了问题",
        "diff": "`env diff` · 改了什么",
        "restore": "`env restore` · 约 7 秒",
        "how": "打一个检查点",
        "frozen": "文件系统冻结",
        "paused": "虚拟机暂停",
        "cloned": "克隆磁盘 · 写时复制",
        "total": "从开始到结束约 0.26–0.4 秒（单次运行的中位数）",
        "notes": [
            "检查点保存的是磁盘，不含内存：恢复之后，原先运行的进程不会还在。",
            "挂载进来的仓库不在这块磁盘上，不包含在检查点里。",
        ],
    },
}


def checkpoints(theme: str, lang: str, check: bool) -> str:
    s = CKPT[lang]
    f = Figure(584, theme, lang, s["title"], s["desc"], check)
    spacing = None if lang == "zh" else "0.8"
    f.text(40, 46, s["label"], size=13.5, weight=600, fill="faint", spacing=spacing, maxw=600)

    y = 144
    xs = (100, 340, 580, 820)
    f.line(xs[0], y, xs[3] - 14, y, color="text", sw=2, head=False)

    # Labels above the line.
    f.text(xs[0], 92, s["start"], size=16, weight=600, anchor="middle", maxw=120)
    f.text(xs[0], 114, "`env up`", size=15, fill="muted", anchor="middle", maxw=120)
    for n, x in ((1, xs[1]), (2, xs[2])):
        f.text(x, 92, s["cp"].format(n=n), size=16, weight=600, anchor="middle", maxw=220)
        f.text(x, 114, "`env checkpoint`", size=15, fill="muted", anchor="middle", maxw=220)
    f.text(xs[3], 103, s["broke"], size=16, weight=600, fill="err", anchor="middle", maxw=200)

    # Below the line: reset, diff, restore.
    f.text(xs[0] - 12, 184, s["reset"], size=14, fill="muted", maxw=300)
    f.path(f"M{xs[2] + 16} {y + 16}v8H{xs[3] - 18}v-8", color="faint", sw=1.5, head=False)
    f.text((xs[2] + xs[3]) / 2 - 1, 194, s["diff"], size=14, fill="muted", anchor="middle", maxw=190)
    f.path(
        f"M{xs[3]} {y + 14}C{xs[3]} {y + 122} {xs[2]} {y + 122} {xs[2]} {y + 15}",
        color="accent",
        sw=2,
    )
    f.text((xs[2] + xs[3]) / 2, 266, s["restore"], size=14, weight=600, fill="accent", anchor="middle", maxw=230)

    # Nodes on top of the line.
    f.circle(xs[0], y, 8)
    f.circle(xs[1], y, 9, fill="accent", stroke="panel", sw=3)
    f.circle(xs[2], y, 9, fill="accent", stroke="panel", sw=3)
    f.circle(xs[3], y, 12, fill="panel", stroke="err")
    f.cross(xs[3] - 7, y - 7)

    # How a checkpoint is taken.
    o = 28
    f.text(40, 286 + o, s["how"], size=16, weight=600, maxw=600)
    f.rect(40, 302 + o, 880, 124, fill="sunken", stroke="line")
    f.text(60, 328 + o, s["frozen"], size=15, fill="muted", maxw=560)
    f.rect(170, 340 + o, 620, 74, fill="accent_soft", stroke="accent_line", rx=10)
    f.text(188, 364 + o, s["paused"], size=15, fill="muted", maxw=420)
    f.rect(310, 374 + o, 340, 30, fill="accent", stroke=None, rx=8)
    f.text(480, 394 + o, s["cloned"], size=15, weight=600, fill="on_accent", anchor="middle", maxw=310)
    f.line(40, 448 + o, 916, 448 + o, color="faint", sw=1.5)
    f.text(40, 470 + o, s["total"], size=14, fill="muted", maxw=700)

    for i, note in enumerate(s["notes"]):
        f.text(40, 508 + o + i * 22, note, size=14.5, fill="muted", maxw=880)
    return f.render()


# ---------------------------------------------------------------------------
# Figure 3: control and the record
# ---------------------------------------------------------------------------

CTRL = {
    "en": {
        "title": "Who is in control, and the record of what happened",
        "desc": "A workspace is controlled either by the agent or by you. Taking over and handing back "
        "happen only in the app; the agent cannot do either. While you hold a workspace, running "
        "commands finish, the agent can still read its state, and the agent's new changes are refused "
        "with SYSEMBLE_USER_IN_CONTROL. Every request except read-only ones is one line in a record; "
        "each line carries the digest of the previous one.",
        "agent": "The agent is in control",
        "agent_points": ["runs commands and jobs", "saves and restores checkpoints", "starts and stops workspaces"],
        "you": "You are in control",
        "you_points": ["commands already running finish", "the agent can still read the state"],
        "refused": "the agent's new changes are refused",
        "takeover": "Take over",
        "handback": "Hand back",
        "only": "only from the app",
        "record": "Every request, except read-only ones, becomes one line in the record",
        "notes": [
            "Each line carries the digest of the line before it, so a changed or removed line no longer fits the next one.",
            "`sysemble history verify` reports that. It cannot see a record cut short, or rewritten from some line to the end.",
        ],
    },
    "es": {
        "title": "Quién tiene el control y el registro de lo ocurrido",
        "desc": "Un puesto lo controla el agente o lo controlas tú. Tomar el control y devolverlo solo "
        "se hace desde la aplicación; el agente no puede hacer ninguna de las dos cosas. Mientras lo "
        "tienes tú, los comandos en marcha terminan, el agente aún puede leer el estado y sus cambios "
        "nuevos se rechazan con SYSEMBLE_USER_IN_CONTROL. Cada petición, salvo las de solo lectura, es una línea "
        "en un registro; cada línea lleva el resumen de la anterior.",
        "agent": "El agente tiene el control",
        "agent_points": ["ejecuta comandos y tareas", "guarda y restaura puntos de control", "arranca y detiene puestos"],
        "you": "Tú tienes el control",
        "you_points": ["los comandos en marcha terminan", "el agente aún puede leer el estado"],
        "refused": "sus cambios nuevos se rechazan",
        "takeover": "Tomar el control",
        "handback": "Devolver",
        "only": "solo desde la app",
        "record": "Cada petición, salvo las de solo lectura, es una línea en el registro",
        "notes": [
            "Cada línea lleva el hash de la anterior, así que una línea alterada o eliminada deja de encajar con la siguiente.",
            "`sysemble history verify` lo señala. No detecta un registro recortado ni uno reescrito desde cierta línea hasta el final.",
        ],
    },
    "zh": {
        "title": "谁在控制，以及发生过什么的记录",
        "desc": "一台工位要么由 agent 控制，要么由你控制。接管和交还只能在 App 里做，agent 两样都做不了。"
        "你控制期间，已经在跑的命令会跑完，agent 仍可以查看状态，它新发起的改动会以 "
        "SYSEMBLE_USER_IN_CONTROL 被拒绝。除只读请求外，每个请求在记录里占一行，每一行都带着上一行的摘要。",
        "agent": "agent 在控制",
        "agent_points": ["执行命令和任务", "打检查点、恢复", "启动和停止工位"],
        "you": "你在控制",
        "you_points": ["已经在跑的命令会跑完", "agent 仍可以查看状态"],
        "refused": "agent 新发起的改动被拒绝",
        "takeover": "接管",
        "handback": "交还",
        "only": "只能在 App 里操作",
        "record": "除只读请求外，每个请求在记录里占一行",
        "notes": [
            "每一行都带着上一行的摘要，所以被改动或删掉的行和下一行接不上。",
            "`sysemble history verify` 会报出来。记录被截短、或者从某一行起一直重写到末尾，它发现不了。",
        ],
    },
}

RECORD_LINES = (
    ("agent · env.exec", "9f2c…", "41ab…"),
    ("agent · env.checkpoint", "41ab…", "c07e…"),
    ("user · env.takeover", "c07e…", "5d19…"),
)


def control(theme: str, lang: str, check: bool) -> str:
    s = CTRL[lang]
    f = Figure(444, theme, lang, s["title"], s["desc"], check)

    # The two holders.
    f.rect(40, 40, 360, 176)
    f.text(64, 76, s["agent"], size=17, weight=600, maxw=312)
    for i, point in enumerate(s["agent_points"]):
        y = 110 + i * 26
        f.tick(64, y - 12)
        f.text(88, y, point, size=15, maxw=290)

    f.rect(560, 40, 360, 176, stroke="accent", sw=1.75)
    f.text(584, 76, s["you"], size=17, weight=600, fill="accent", maxw=312)
    for i, point in enumerate(s["you_points"]):
        y = 110 + i * 26
        f.tick(584, y - 12)
        f.text(608, y, point, size=15, maxw=290)
    f.cross(584, 150)
    f.text(608, 162, s["refused"], size=15, maxw=290)
    f.text(608, 186, "`SYSEMBLE_USER_IN_CONTROL`", size=14, fill="muted", maxw=290)

    f.text(480, 98, s["takeover"], size=15, weight=600, fill="accent", anchor="middle", maxw=140)
    f.line(412, 110, 548, 110, color="accent", sw=2)
    f.text(480, 144, s["handback"], size=15, weight=600, fill="accent", anchor="middle", maxw=140)
    f.line(548, 156, 412, 156, color="accent", sw=2)
    f.text(480, 186, s["only"], size=13.5, fill="muted", anchor="middle", maxw=144)

    # The record.
    f.text(40, 264, s["record"], size=16, weight=600, maxw=700)
    xs = (40, 350, 660)
    for index, (x, (what, prev, digest)) in enumerate(zip(xs, RECORD_LINES)):
        f.rect(x, 282, 260, 72, rx=10)
        f.text(x + 18, 310, f"`{what}`", size=15.5, maxw=228)
        f.text(x + 18, 336, f"`prev {prev}`", size=14, fill="muted", maxw=110)
        f.text(x + 242, 336, f"`hash {digest}`", size=14, fill="accent", anchor="end", maxw=110)
        if index:
            f.line(x - 46, 331, x - 4, 331, color="accent", sw=1.75)
    for i, note in enumerate(s["notes"]):
        f.text(40, 388 + i * 22, note, size=14.5, fill="muted", maxw=880)
    return f.render()


FIGURES = {"architecture": architecture, "checkpoints": checkpoints, "control": control}


def main() -> None:
    check_dir = None
    if len(sys.argv) == 3 and sys.argv[1] == "--check":
        check_dir = Path(sys.argv[2])
        check_dir.mkdir(parents=True, exist_ok=True)
    elif len(sys.argv) != 1:
        sys.exit(__doc__)
    for name, build in FIGURES.items():
        for lang in ("en", "es", "zh"):
            for theme in ("light", "dark"):
                file_name = f"{name}.{lang}.{theme}.svg"
                (HERE / file_name).write_text(build(theme, lang, False), encoding="utf-8")
                if check_dir:
                    (check_dir / file_name).write_text(build(theme, lang, True), encoding="utf-8")
    print(f"wrote {len(FIGURES) * 6} files to {HERE}")


if __name__ == "__main__":
    main()
