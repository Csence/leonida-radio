"""Radio Player: start the local server and open the player in the browser.

  RadioPlayer.exe [--port 8770] [--game <game folder>] [--library <folder>] [--no-browser]
  RadioPlayer.exe --extract ...     run the extraction on its own (see run_extract below)

From source, run `python server/main.py` with the same arguments. It needs the player built into
build/web (`npm --prefix player run build`) and the Rust part built
(`cargo build --release --manifest-path runtime/Cargo.toml`).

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
    """The extraction on its own, from the command line:

      --extract --game <game folder> [--library <folder>] [--mode extract|runtime] [--json] [--ignore-version]
      --extract --check                     report what's extracted, as JSON
      --extract --check-game <game folder>  report which game files are found

    The extraction itself is radio_extract (runtime/extract), run with the saved settings as defaults.
    With --json its progress lines ('@@' and a JSON object) are passed on, and the final "done" line
    gets the library check added. Exit codes: 0 done, 1 failed or still incomplete, 2 game files not
    found, 3 different game version, 4 not enough disk space.
    """
    import subprocess
    import library
    import radio_server
    cfg = radio_server.load_config()
    ap = argparse.ArgumentParser(prog='extract', description='Extract the radio from your copy of the game.')
    ap.add_argument('--game', default=cfg.get('gameDir') or None,
                    help='the game folder (holds audio.rpf, data.rpf and data/ttdb)')
    ap.add_argument('--library', default=library_dir(cfg), help='the folder to extract into')
    ap.add_argument('--content', default=paths.CONTENT, help="the folder with the player's own JSON files")
    ap.add_argument('--json', action='store_true', help='print progress as @@{json} lines')
    ap.add_argument('--ignore-version', action='store_true', help='extract even if the game files are a different version')
    ap.add_argument('--mode', choices=library.AUDIO_MODES, default=radio_server.audio_mode(cfg),
                    help='extract: write the audio files; runtime: prepare for playing from the game files')
    ap.add_argument('--max-mbps', type=float, help='read the game files at most this fast (MB/s), to go easy on a hard disk')
    ap.add_argument('--check', action='store_true', help='print what is extracted, as JSON, and exit')
    ap.add_argument('--check-game', metavar='DIR', help='print which game files are in DIR, as JSON, and exit')
    ap.add_argument('--parent-pid', type=int, help=argparse.SUPPRESS)
    a = ap.parse_args(argv)
    if a.check_game:
        print(json.dumps(library.check_game(os.path.abspath(a.check_game)), indent=1))
        return 0
    out, content = os.path.abspath(a.library), os.path.abspath(a.content)
    game = os.path.abspath(a.game) if a.game else None
    if a.check:
        print(json.dumps(library.check_library(out, content, a.mode, game), indent=1))
        return 0
    if not game:
        ap.error('--game is required: the folder that holds audio.rpf')
    cmd = paths.worker_command('--game', game, '--library', out, '--content', content, '--mode', a.mode)
    cmd += [flag for flag, on in (('--json', a.json), ('--ignore-version', a.ignore_version)) if on]
    if a.max_mbps:
        cmd += ['--max-mbps', str(a.max_mbps)]
    if a.parent_pid:
        cmd += ['--parent-pid', str(a.parent_pid)]
    if not os.path.isfile(cmd[0]):
        print(f'The extraction program is missing: {cmd[0]}', file=sys.stderr)
        return library.EXIT_FAILED
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True, encoding='utf-8', errors='replace', bufsize=1)
    done = False
    for line in proc.stdout:
        if line.startswith('@@') and json.loads(line[2:]).get('type') == 'done':
            done = True
            continue   # sent below, with the library check
        sys.stdout.write(line)
        sys.stdout.flush()
    code = proc.wait()
    if code != 0:
        return code
    lib = library.check_library(out, content, a.mode, game)
    if a.json:
        if done:
            sys.stdout.write('@@' + json.dumps({'type': 'done', 'pct': 1, 'library': lib}) + '\n')
        if not lib['complete']:
            sys.stdout.write('@@' + json.dumps({'type': 'error', **library.incomplete_error(lib)}) + '\n')
    else:
        print('Everything the player needs is there.' if lib['complete'] else f"Still missing: {lib['missing']}")
    return 0 if lib['complete'] else library.EXIT_FAILED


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
