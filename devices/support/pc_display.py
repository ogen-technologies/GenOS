"""Host presentation of the PC's GOP scanout. Guest rendering is independent."""
import ctypes
import os

GTK = 'gtk,zoom-to-fit=on,show-cursor=on'


def accelerated_gtk_available():
    """Probe the desktop session with an unmapped window and no guest or disk."""
    if not (os.environ.get('WAYLAND_DISPLAY') or os.environ.get('DISPLAY')):
        return False
    try:
        import gi
        gi.require_version('Gtk', '3.0')
        gi.require_version('Gdk', '3.0')
        from gi.repository import Gdk, GLib, Gtk
    except (ImportError, ValueError):
        return False
    if not Gtk.init_check(None)[0]:
        return False
    window = Gtk.Window()
    try:
        window.realize()
        context = window.get_window().create_gl_context()
        context.set_required_version(3, 2)
        if not context.realize():
            return False
        context.make_current()
        gl = ctypes.CDLL('libGL.so.1')
        gl.glGetString.argtypes = [ctypes.c_uint]
        gl.glGetString.restype = ctypes.c_char_p
        renderer = (gl.glGetString(0x1F01) or b'').lower()  # GL_RENDERER
        software = (b'llvmpipe', b'softpipe', b'swrast', b'software rasterizer')
        return bool(renderer) and not any(name in renderer for name in software)
    except (GLib.Error, OSError, AttributeError):
        return False
    finally:
        Gdk.GLContext.clear_current()
        window.destroy()


def select(requested, headless):
    if requested not in ('auto', 'gtk', 'gtk-gl'):
        raise ValueError('Unknown PC frontend')
    if headless:
        return 'none'
    if requested == 'auto':
        return 'gtk-gl' if accelerated_gtk_available() else 'gtk'
    return requested


def option(frontend):
    return {'none': 'none', 'gtk': GTK, 'gtk-gl': GTK + ',gl=on'}[frontend]
