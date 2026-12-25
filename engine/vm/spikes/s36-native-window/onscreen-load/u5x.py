#!/usr/bin/env python3
import ctypes
import os
import sys
import time

PROG = "/run/sysemble/out/u5.progress.json"
W, H, BOX = 320, 240, 64


def write_progress(frames, t0):
    try:
        tmp = PROG + ".tmp"
        with open(tmp, "w") as f:
            f.write('{"frames": %d, "elapsed": %.6f}\n' % (frames, time.monotonic() - t0))
        os.replace(tmp, PROG)
    except OSError:
        pass


def main():
    x = ctypes.CDLL("libX11.so.6")
    vp, ul, ci, cu = ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_uint
    x.XOpenDisplay.restype = vp
    x.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x.XDefaultScreen.restype = ci
    x.XDefaultScreen.argtypes = [vp]
    x.XRootWindow.restype = ul
    x.XRootWindow.argtypes = [vp, ci]
    x.XBlackPixel.restype = ul
    x.XBlackPixel.argtypes = [vp, ci]
    x.XCreateSimpleWindow.restype = ul
    x.XCreateSimpleWindow.argtypes = [vp, ul, ci, ci, cu, cu, cu, ul, ul]
    x.XStoreName.argtypes = [vp, ul, ctypes.c_char_p]
    x.XMapRaised.argtypes = [vp, ul]
    x.XCreateGC.restype = vp
    x.XCreateGC.argtypes = [vp, ul, ul, vp]
    x.XSetForeground.argtypes = [vp, vp, ul]
    x.XFillRectangle.argtypes = [vp, ul, vp, ci, ci, cu, cu]
    x.XFlush.argtypes = [vp]
    x.XSync.argtypes = [vp, ci]

    dpy = x.XOpenDisplay(None)
    if not dpy:
        sys.stderr.write("u5x: cannot open the display\n")
        return 1
    scr = x.XDefaultScreen(dpy)
    black = x.XBlackPixel(dpy, scr)
    win = x.XCreateSimpleWindow(dpy, x.XRootWindow(dpy, scr), 40, 40, W, H, 0, black, black)
    x.XStoreName(dpy, win, b"s36 update rate probe")
    x.XMapRaised(dpy, win)
    gc = x.XCreateGC(dpy, win, 0, None)
    x.XSync(dpy, 0)
    time.sleep(1.0)

    green = 0x00FF00
    frames = 0
    last = 0
    t0 = time.monotonic()
    write_progress(0, t0)
    while frames < 12000:
        frames += 1
        px = (frames * 7) % (W - BOX)
        x.XSetForeground(dpy, gc, black)
        x.XFillRectangle(dpy, win, gc, last, 88, BOX, BOX)
        x.XSetForeground(dpy, gc, green)
        x.XFillRectangle(dpy, win, gc, px, 88, BOX, BOX)
        x.XFlush(dpy)
        last = px
        if frames % 30 == 0:
            write_progress(frames, t0)
        time.sleep(0.016)
    write_progress(frames, t0)
    return 0


if __name__ == "__main__":
    sys.exit(main())
