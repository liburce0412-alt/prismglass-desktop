"""Report active Windows CCD targets and the desktop coordinates each one displays."""
import ctypes as ct
import json
import sys
from ctypes import wintypes as wt

u32 = ct.c_uint32
i32 = ct.c_int32


class Luid(ct.Structure):
    _fields_ = [('low', u32), ('high', i32)]


class Ratio(ct.Structure):
    _fields_ = [('numerator', u32), ('denominator', u32)]


class Size(ct.Structure):
    _fields_ = [('width', u32), ('height', u32)]


class Signal(ct.Structure):
    _fields_ = [('pixel_rate', ct.c_uint64), ('h_sync', Ratio), ('v_sync', Ratio),
                ('active', Size), ('total', Size), ('standard', u32), ('ordering', u32)]


class SourceMode(ct.Structure):
    _fields_ = [('width', u32), ('height', u32), ('format', u32), ('x', i32), ('y', i32)]


class ModeValue(ct.Union):
    _fields_ = [('source', SourceMode), ('target', Signal)]


class Mode(ct.Structure):
    _fields_ = [('kind', u32), ('id', u32), ('adapter', Luid), ('value', ModeValue)]


class Source(ct.Structure):
    _fields_ = [('adapter', Luid), ('id', u32), ('mode', u32), ('status', u32)]


class Target(ct.Structure):
    _fields_ = [('adapter', Luid), ('id', u32), ('mode', u32), ('output', u32), ('rotation', u32),
                ('scaling', u32), ('rate', Ratio), ('order', u32), ('available', i32), ('status', u32)]


class Path(ct.Structure):
    _fields_ = [('source', Source), ('target', Target), ('flags', u32)]


class Header(ct.Structure):
    _fields_ = [('kind', u32), ('size', u32), ('adapter', Luid), ('id', u32)]


class Device(ct.Structure):
    _fields_ = [('header', Header), ('device', wt.WCHAR * 32)]


class Name(ct.Structure):
    _fields_ = [('header', Header), ('flags', u32), ('output', u32), ('vendor', ct.c_uint16),
                ('product', ct.c_uint16), ('connector', u32), ('friendly', wt.WCHAR * 64), ('path', wt.WCHAR * 128)]


class AdvancedColor(ct.Structure):
    _fields_ = [('header', Header), ('flags', u32), ('encoding', u32), ('bits', u32), ('mode', u32)]


class WhiteLevel(ct.Structure):
    _fields_ = [('header', Header), ('value', u32)]


class Monitor(ct.Structure):
    _fields_ = [('size', u32), ('bounds', wt.RECT), ('work', wt.RECT), ('flags', u32), ('device', wt.WCHAR * 32)]


user = ct.WinDLL('user32', use_last_error=True)
assert (ct.sizeof(Path), ct.sizeof(Mode), ct.sizeof(Name)) == (72, 64, 420)


def check(code):
    if code:
        raise ct.WinError(code)


def snapshot():
    for _ in range(5):
        np, nm = u32(), u32()
        check(user.GetDisplayConfigBufferSizes(2, ct.byref(np), ct.byref(nm)))
        paths, modes = (Path * np.value)(), (Mode * nm.value)()
        code = user.QueryDisplayConfig(2, ct.byref(np), paths, ct.byref(nm), modes, None)
        if code == 122:
            continue
        check(code)
        return (Path * np.value)(*paths[:np.value]), (Mode * nm.value)(*modes[:nm.value])
    raise RuntimeError('Display topology kept changing')


def describe(paths, modes, hdr=False):
    user.SetThreadDpiAwarenessContext(ct.c_void_p(-4))
    screens = {}
    errors = []
    callback = ct.WINFUNCTYPE(wt.BOOL, wt.HANDLE, wt.HDC, ct.POINTER(wt.RECT), wt.LPARAM)

    @callback
    def visit(handle, _dc, _rect, _param):
        monitor = Monitor()
        monitor.size = ct.sizeof(Monitor)
        if not user.GetMonitorInfoW(wt.HANDLE(handle), ct.byref(monitor)):
            errors.append(ct.get_last_error())
            return False
        x, y = u32(), u32()
        result = ct.windll.shcore.GetDpiForMonitor(wt.HANDLE(handle), 0, ct.byref(x), ct.byref(y))
        r = monitor.bounds
        screens[monitor.device] = dict(bounds=[r.left, r.top, r.right, r.bottom], primary=bool(monitor.flags & 1),
                                       dpi=x.value if result == 0 else None)
        return True

    if not user.EnumDisplayMonitors(None, None, visit, 0):
        raise ct.WinError(errors[0] if errors else ct.get_last_error())
    targets = []
    technologies = {5: 'HDMI', 10: 'DisplayPort external', 11: 'DisplayPort embedded',
                    15: 'Miracast', 16: 'indirect wired', 17: 'indirect virtual', 0x80000000: 'internal'}
    for path in paths:
        source, target = path.source, path.target
        device = Device(Header(1, ct.sizeof(Device), source.adapter, source.id))
        name = Name(Header(2, ct.sizeof(Name), target.adapter, target.id))
        check(user.DisplayConfigGetDeviceInfo(ct.byref(device)))
        check(user.DisplayConfigGetDeviceInfo(ct.byref(name)))
        size = None
        if target.mode < len(modes) and modes[target.mode].kind == 2:
            signal = modes[target.mode].value.target.active
            size = [signal.width, signal.height]
        targets.append(dict(name=name.friendly, targetId=target.id, source=device.device,
                            output=technologies.get(target.output, str(target.output)), signal=size,
                            hz=round(target.rate.numerator / target.rate.denominator, 3) if target.rate.denominator else None,
                            desktop=screens.get(device.device)))
        if hdr:
            info = AdvancedColor(Header(15, ct.sizeof(AdvancedColor), target.adapter, target.id))
            white = WhiteLevel(Header(11, ct.sizeof(WhiteLevel), target.adapter, target.id))
            color_error = user.DisplayConfigGetDeviceInfo(ct.byref(info))
            white_error = user.DisplayConfigGetDeviceInfo(ct.byref(white))
            targets[-1]['color'] = dict(error=color_error, whiteLevelError=white_error)
            if not color_error:
                targets[-1]['color'].update(hdrSupported=bool(info.flags & 16), hdrUserEnabled=bool(info.flags & 32),
                                            activeMode={0: 'SDR', 1: 'WCG', 2: 'HDR'}.get(info.mode),
                                            bitsPerColorChannel=info.bits)
            if not white_error:
                targets[-1]['color']['sdrReferenceWhiteNits'] = round(80 * white.value / 1000, 2)
    return dict(logicalDesktops=len(screens), activeTargets=len(targets), targets=targets)


if __name__ == '__main__':
    print(json.dumps(describe(*snapshot(), hdr='--hdr' in sys.argv[1:]), ensure_ascii=False, indent=2))
