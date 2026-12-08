"""Python side of the Rust runtime audio layer (runtime/, built as radio_runtime.dll).

In "play from the game files" mode nothing is extracted: when the player asks for an audio file,
the server looks up where its audio is in audio.rpf (the "src" the manifest records for every file)
and has the Rust library build the Ogg Opus file in memory. The bytes are the same as the
extracted file's (runtime/check_against_library.py checks that).

  load()                   the library, or None; load_error() says why not
  Archive(audio_rpf)       an open audio.rpf: render(src), render_joined([src, ...]), samples(src)
  parse_src("0x1a2b")      -> (offset, -1);  parse_src("0x1a2b:7") -> (offset, 7)

Extract mode never needs any of this: the extraction (radio_extract, runtime/extract) links the same
Rust code in itself.
"""
import ctypes
import os
import sys
import threading

DLL_NAME = 'radio_runtime.dll' if os.name == 'nt' else ('libradio_runtime.dylib' if sys.platform == 'darwin'
                                                       else 'libradio_runtime.so')


class RuntimeError_(Exception):
    """The runtime layer couldn't build a file (or isn't available)."""


def candidates():
    """Where the library may be: next to the exe's unpacked files, or the cargo build from source."""
    here = os.path.dirname(os.path.abspath(__file__))
    if getattr(sys, 'frozen', False):
        yield os.path.join(getattr(sys, '_MEIPASS', os.path.dirname(sys.executable)), DLL_NAME)
        yield os.path.join(os.path.dirname(sys.executable), DLL_NAME)
    repo = os.path.dirname(here)
    yield os.path.join(repo, 'runtime', 'target', 'release', DLL_NAME)


_lock = threading.Lock()
_lib = None
_error = None
_tried = False


def load():
    """The loaded library, or None (load_error() then says why)."""
    global _lib, _error, _tried
    with _lock:
        if _tried:
            return _lib
        _tried = True
        tried = []
        for path in candidates():
            if not os.path.isfile(path):
                tried.append(path)
                continue
            try:
                lib = ctypes.CDLL(path)
            except OSError as e:
                _error = f'{path} could not be loaded: {e}'
                return None
            _declare(lib)
            _lib = lib
            return lib
        _error = ('The runtime audio layer (radio_runtime.dll) is missing. Build it with '
                  '"cargo build --release --manifest-path runtime/Cargo.toml". Looked in: ' + '; '.join(tried))
        return None


def load_error():
    load()
    return _error


def version():
    lib = load()
    return lib.rr_version().decode() if lib else None


def _declare(lib):
    """Exact C signatures, so 64-bit offsets, pointers and sizes aren't truncated."""
    P = ctypes.c_void_p
    u64, i64, size = ctypes.c_uint64, ctypes.c_int64, ctypes.c_size_t
    out = ctypes.POINTER(ctypes.POINTER(ctypes.c_uint8))
    lib.rr_version.argtypes, lib.rr_version.restype = [], ctypes.c_char_p
    lib.rr_last_error.argtypes, lib.rr_last_error.restype = [], ctypes.c_char_p
    lib.rr_open.argtypes, lib.rr_open.restype = [ctypes.c_char_p], P
    lib.rr_close.argtypes, lib.rr_close.restype = [P], None
    lib.rr_archive_size.argtypes, lib.rr_archive_size.restype = [P], u64
    lib.rr_render.argtypes = [P, u64, i64, out, ctypes.POINTER(size)]
    lib.rr_render.restype = ctypes.c_int32
    lib.rr_render_joined.argtypes = [P, ctypes.POINTER(u64), ctypes.POINTER(i64), size, out, ctypes.POINTER(size)]
    lib.rr_render_joined.restype = ctypes.c_int32
    lib.rr_samples.argtypes = [P, u64, i64, ctypes.POINTER(u64)]
    lib.rr_samples.restype = ctypes.c_int32
    lib.rr_free.argtypes, lib.rr_free.restype = [ctypes.POINTER(ctypes.c_uint8), size], None


def parse_src(src):
    """A manifest "src": "0x113d76000" (a streamed container) or "0x116a32000:12" (clip 12 of a bank)."""
    off, _, clip = str(src).partition(':')
    return int(off, 16), (int(clip) if clip else -1)


class Archive:
    """An open audio.rpf. Safe to use from several threads at once (the Rust side reads by offset)."""

    def __init__(self, audio_rpf):
        lib = load()
        if not lib:
            raise RuntimeError_(load_error())
        self.lib = lib
        self.path = audio_rpf
        self.handle = lib.rr_open(os.fsencode(audio_rpf) if os.name != 'nt' else audio_rpf.encode('utf-8'))
        if not self.handle:
            raise RuntimeError_(self._err())

    def _err(self):
        return (self.lib.rr_last_error() or b'unknown error').decode('utf-8', 'replace')

    def close(self):
        if self.handle:
            self.lib.rr_close(self.handle)
            self.handle = None

    def __del__(self):
        try:
            self.close()
        except Exception:  # noqa: BLE001 - interpreter shutdown
            pass

    @property
    def size(self):
        return self.lib.rr_archive_size(self.handle)

    def _take(self, code, ptr, n):
        if code != 0:
            raise RuntimeError_(self._err())
        try:
            return ctypes.string_at(ptr, n.value)
        finally:
            self.lib.rr_free(ptr, n)

    def render(self, src):
        """The Ogg Opus file for one manifest src."""
        off, clip = parse_src(src)
        ptr, n = ctypes.POINTER(ctypes.c_uint8)(), ctypes.c_size_t()
        code = self.lib.rr_render(self.handle, off, clip, ctypes.byref(ptr), ctypes.byref(n))
        return self._take(code, ptr, n)

    def render_joined(self, srcs):
        """Several srcs joined into one podcast episode file (as build_podcasts.py writes it)."""
        parsed = [parse_src(s) for s in srcs]
        offs = (ctypes.c_uint64 * len(parsed))(*[o for o, _ in parsed])
        clips = (ctypes.c_int64 * len(parsed))(*[c for _, c in parsed])
        ptr, n = ctypes.POINTER(ctypes.c_uint8)(), ctypes.c_size_t()
        code = self.lib.rr_render_joined(self.handle, offs, clips, len(parsed), ctypes.byref(ptr), ctypes.byref(n))
        return self._take(code, ptr, n)

    def samples(self, src):
        """48 kHz samples in the file render(src) builds."""
        off, clip = parse_src(src)
        out = ctypes.c_uint64()
        if self.lib.rr_samples(self.handle, off, clip, ctypes.byref(out)) != 0:
            raise RuntimeError_(self._err())
        return out.value
