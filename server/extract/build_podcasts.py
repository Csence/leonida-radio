"""Join each podcast episode's segments into one continuous Ogg Opus file.

Reads podcasts.json (the one shipped in content/, or the library's own copy once there is one):
  {"shows": [{"id", "name", "station", "episodes": [{"id", "title", "segments": [file, ...]}]}]}
Writes podcasts/<show id>/<episode id>.opus into the library, fills in each episode's "file", "dur"
and "chapters" (segment start times), and saves the result as the library's podcasts.json.

The segments are already Opus, so their packets are copied as they are (no re-encoding, no extra
dependencies), with 0.6 s of silent Opus frames between parts. Episodes whose file already exists
and that already have "dur" and "chapters" are skipped.

In runtime mode (samples_of given) no file is written: the server joins the segments from audio.rpf
when the episode is played (server/extract/audio_runtime.py), and this only works out "dur" and
"chapters", counting each segment's samples through samples_of(segment path).

Usage: python -I build_podcasts.py <library> <podcasts.json to read>
"""
import os, sys, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import oggopus

RATE = 48000
GAP_FRAMES = 30                  # 30 x 20 ms = 0.6 s between segments
SILENCE = bytes([0xFC, 0xFF, 0xFE])   # one 20 ms stereo CELT frame of digital silence


def build_episode(root, ep, out_path):
    tmp = out_path + '.part'
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    chapters, samples = [], 0
    with open(tmp, 'wb') as fh:
        w = oggopus.OggOpusWriter(fh, 2, 1, 1, [], 0)
        for k, seg in enumerate(ep['segments']):
            path = os.path.join(root, *seg.split('/'))
            if not os.path.exists(path):
                raise FileNotFoundError(f'podcast segment missing: {seg}')
            if k:
                for _ in range(GAP_FRAMES):
                    w.add(SILENCE, 960); samples += 960
            chapters.append({'part': k + 1, 'start': round(samples / RATE, 2), 'src': seg})
            for pk in oggopus.read_packets(path):
                n = oggopus.frame_samples(pk)
                w.add(pk, n); samples += n
        w.close()
    os.replace(tmp, out_path)
    return round(samples / RATE, 2), chapters


def index_episode(ep, samples_of):
    """build_episode's "dur" and "chapters" without writing the file."""
    chapters, samples = [], 0
    for k, seg in enumerate(ep['segments']):
        if k:
            samples += GAP_FRAMES * 960
        chapters.append({'part': k + 1, 'start': round(samples / RATE, 2), 'src': seg})
        samples += samples_of(seg)
    return round(samples / RATE, 2), chapters


def main(root, cfg_path, progress=None, cfg_out=None, samples_of=None):
    cfg_out = cfg_out or os.path.join(root, 'podcasts.json')
    cfg = json.load(open(cfg_path, encoding='utf-8'))
    eps = [(show, ep) for show in cfg['shows'] for ep in show['episodes']]
    changed = False
    for i, (show, ep) in enumerate(eps):
        out_rel = f"podcasts/{show['id']}/{ep['id']}.opus"
        out_path = os.path.join(root, *out_rel.split('/'))
        if progress:
            progress(i / len(eps), f"{i + 1} of {len(eps)} · {show['name']} / {ep['title']}")
        indexed = ep.get('file') == out_rel and 'dur' in ep and 'chapters' in ep
        if indexed and (samples_of or os.path.exists(out_path)):
            continue
        if samples_of:
            ep['dur'], ep['chapters'] = index_episode(ep, samples_of)
        else:
            ep['dur'], ep['chapters'] = build_episode(root, ep, out_path)
        ep['file'] = out_rel
        changed = True
        print(f"{show['name']} / {ep['title']}: {len(ep['segments'])} parts, {ep['dur'] / 60:.1f} min -> {out_rel}", flush=True)
    if changed:
        with open(cfg_out + '.part', 'w', encoding='utf-8', newline='\n') as f:
            json.dump(cfg, f, indent=1, ensure_ascii=False)
        os.replace(cfg_out + '.part', cfg_out)
    if progress:
        progress(1, f'{len(eps)} episodes')


if __name__ == '__main__':
    main(*sys.argv[1:3])
