"""Radio Player: start the local server and open the player in the browser.

  RadioPlayer.exe [--port 8770] [--game <game folder>] [--library <folder>] [--no-browser]
  RadioPlayer.exe --extract ...     run the extraction on its own (see server/extract/extract_all.py)

From source, run `python server/main.py` with the same arguments (needs numpy and Pillow, and the
player built into build/web by `npm --prefix player run build`).

Extracted audio goes to the library folder: library\\ next to the exe unless --library says
otherwise. Settings (the game folder, a different library) are remembered in radio.config.json
next to the exe.
"""
import argparse
import json
import os
import sys
import threading
import time
import urllib.request
import webbrowser

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, 'extract'))

import paths  # noqa: E402

DEFAULT_PORT = 8770


def library_dir(cfg, arg=None):
    lib = arg or cfg.get('library') or paths.DEFAULT_LIBRARY
    return os.path.abspath(os.path.join(paths.HOME, lib))


def our_server_at(port):
    """Is a radio player already answering on this port?"""
    try:
        with urllib.request.urlopen(f'http://127.0.0.1:{port}/api/status', timeout=2) as r:
            return 'library' in json.loads(r.read())
    except (OSError, ValueError):
        return False


def remove_old_unpack_dirs():
    """Delete temp folders left by earlier runs of this exe.

    The exe unpacks itself into %TEMP%\\_MEIxxxxx on every start and removes it on a normal exit, but
    not when it's killed. Only folders holding this player's own files are touched. Every running
    copy holds LOCK_NAME open in its folder, and Windows refuses to delete a file another process
    has open, so a running copy's folder is skipped. Folders younger than two minutes are skipped
    too, in case a copy is still starting up.
    """
    import glob
    import shutil
    mine = os.path.normcase(os.path.abspath(paths.BUNDLE))
    root = os.path.dirname(mine)
    for d in glob.glob(os.path.join(root, '_MEI*')):
        if os.path.normcase(os.path.abspath(d)) == mine or not os.path.isdir(d):
            continue
        if not (os.path.isfile(os.path.join(d, 'content', 'station_names.json'))
                and os.path.isfile(os.path.join(d, 'web', 'index.html'))):
            continue
        try:
            if time.time() - os.path.getmtime(d) < 120:
                continue
            lock = os.path.join(d, LOCK_NAME)
            if os.path.exists(lock):
                os.remove(lock)   # fails while the copy that made it is running
        except OSError:
            continue
        shutil.rmtree(d, ignore_errors=True)


LOCK_NAME = 'radio-player.lock'
_lock = None


def hold_lock():
    """Keep a file open in this copy's unpack folder for as long as it runs (see remove_old_unpack_dirs)."""
    global _lock
    try:
        _lock = open(os.path.join(paths.BUNDLE, LOCK_NAME), 'w')
    except OSError:
        pass


def run_extract(argv):
    import extract_all
    import radio_server
    cfg = radio_server.load_config()
    return extract_all.main(argv, library=library_dir(cfg), content=paths.CONTENT, mode=radio_server.audio_mode(cfg),
                            game=cfg.get('gameDir') or None)


def run_server(argv):
    import radio_server
    ap = argparse.ArgumentParser(prog='RadioPlayer', description='Local radio player.')
    ap.add_argument('--port', type=int, default=DEFAULT_PORT)
    ap.add_argument('--game', help='the game folder (remembered for next time)')
    ap.add_argument('--library', help='where the extracted audio goes (remembered for next time)')
    ap.add_argument('--no-browser', action='store_true', help="don't open the browser")
    a = ap.parse_args(argv)

    cfg = radio_server.load_config()
    if a.game or a.library:
        if a.game:
            cfg['gameDir'] = os.path.abspath(a.game)
        if a.library:
            cfg['library'] = os.path.abspath(a.library)
        radio_server.save_config(cfg)
    library = library_dir(cfg, a.library)

    if not os.path.isfile(os.path.join(paths.WEB, 'index.html')):
        print('The player is not built. Run: npm --prefix player run build', file=sys.stderr)
        return 1

    httpd = None
    for port in range(a.port, a.port + 10):
        try:
            httpd = radio_server.make_server(port, library)
            break
        except OSError:
            if our_server_at(port):
                print(f'The radio player is already running: http://localhost:{port}/app/')
                if not a.no_browser:
                    webbrowser.open(f'http://localhost:{port}/app/')
                time.sleep(2)
                return 0
    if httpd is None:
        print(f'No free port between {a.port} and {a.port + 9}.', file=sys.stderr)
        return 1

    url = f'http://localhost:{port}/app/'
    print('Radio player')
    print(f'  Player:   {url}')
    print(f'  Library:  {library}')
    mode = radio_server.audio_mode()
    print('  Audio:    ' + ('played from the game files (runtime layer ' + (radio_server.audio_runtime.version() or 'not available') + ')'
                            if mode == 'runtime' else 'extracted files in the library'))
    print('\nClose this window to stop the radio player.\n', flush=True)

    def report():   # checking ~6,000 files can be slow on a busy disk, so it doesn't hold up the server
        lib = radio_server.library_status()
        if lib['problem']:
            print('Audio: ' + lib['problem']['message'], flush=True)
        else:
            print('Audio: ' + ('ready' if lib['complete'] else
                               f"{lib['missingCount']} files missing; the player will offer to set them up"), flush=True)
    threading.Thread(target=report, daemon=True).start()
    if paths.FROZEN:
        hold_lock()
        threading.Thread(target=remove_old_unpack_dirs, daemon=True).start()
    if not a.no_browser:
        webbrowser.open(url)
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        radio_server.JOB.stop()
        httpd.server_close()
    return 0


def main():
    argv = sys.argv[1:]
    if argv[:1] == ['--extract']:
        return run_extract(argv[1:])
    try:
        return run_server(argv)
    except Exception:  # noqa: BLE001 - keep a double-clicked window open long enough to read the error
        import traceback
        traceback.print_exc()
        if paths.FROZEN:
            input('\nPress Enter to close.')
        return 1


if __name__ == '__main__':
    sys.exit(main())
