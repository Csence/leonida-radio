"""Where things are, whether running from source or as the built exe.

  bundle   read-only files that ship with the player: web/ (the built Angular app) and content/
           (station names, podcast list, rules, logo index). From source: the repository folder.
           In the exe: the folder PyInstaller unpacks it into (sys._MEIPASS).
  home     the folder the player lives in: next to the exe, or the repository folder from source.
           Holds library/ (the extracted audio) and radio.config.json (settings).
"""
import os
import sys

FROZEN = getattr(sys, 'frozen', False)

if FROZEN:
    BUNDLE = getattr(sys, '_MEIPASS', os.path.dirname(sys.executable))
    HOME = os.path.dirname(os.path.abspath(sys.executable))
    WEB = os.path.join(BUNDLE, 'web')
else:
    REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    BUNDLE = REPO
    HOME = REPO
    WEB = os.path.join(REPO, 'build', 'web')   # written by: npm --prefix player run build

CONTENT = os.path.join(BUNDLE, 'content')
CONFIG = os.path.join(HOME, 'radio.config.json')
DEFAULT_LIBRARY = os.path.join(HOME, 'library')
EXTRACTOR_NAME = 'radio_extract.exe' if os.name == 'nt' else 'radio_extract'


def extractor():
    """The extraction program (Rust, runtime/extract): unpacked with the exe, or the cargo build from source."""
    if FROZEN:
        options = [os.path.join(BUNDLE, EXTRACTOR_NAME), os.path.join(HOME, EXTRACTOR_NAME)]
    else:
        options = [os.path.join(REPO, 'runtime', 'target', 'release', EXTRACTOR_NAME)]
    return next((p for p in options if os.path.isfile(p)), options[0])


def worker_command(*args):
    """Command line that runs the extraction in a child process."""
    return [extractor(), *args]
