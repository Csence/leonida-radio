"""Parse the radio section of the game's credits (an RBF0 file carved from data.rpf) into
station -> hosts + songs (title, artist, writers, publisher, label).

Usage: python -I parse_credits.py <credits.rbf> <out.json>
"""
import sys, re, json

KEYS = {'Text', 'Title', 'Name1', 'Name2', 'Name3', 'Lines', 'Item', 'type', 'RBF0', 'uiCreditsPageData'}


def tokens(raw):
    return [x.decode('utf-8', 'replace') for x in re.findall(rb'[\x20-\x7e\xc2-\xf4\x80-\xbf]{2,}', raw)]


def main(path, out_path):
    radio = parse(open(path, 'rb').read())
    json.dump(radio, open(out_path, 'w', encoding='utf-8'), indent=1, ensure_ascii=False)
    for s in radio:
        print(f"{s['station']:40} songs={len(s['songs']):3} hosts={s['hosts'][:4]}")


def parse(raw):
    """Credits RBF bytes -> [{station, hosts, imaging, songs: [{title, artist, ...}], other}]."""
    t = [x for x in tokens(raw) if x not in KEYS]
    stations, cur, sub, song = [], None, None, None
    i = 0
    while i < len(t):
        x = t[i]
        nxt = t[i + 1] if i + 1 < len(t) else ''
        if x == 'uiCreditsLineHeader2':
            cur = {'station': nxt, 'hosts': [], 'imaging': [], 'songs': [], 'other': {}}
            stations.append(cur); sub = None; song = None; i += 2; continue
        if x == 'uiCreditsLineHeader3' and cur is not None:
            sub = nxt; song = None; i += 2; continue
        if x == 'uiCreditsLineJobTitle' and cur is not None and sub == 'SONGS':
            song = {'title': nxt, 'lines': []}; cur['songs'].append(song); i += 2; continue
        if x == 'uiCreditsLineMultiName' and cur is not None:
            # gather values until the next element token
            j = i + 1; vals = []
            while j < len(t) and not t[j].startswith('uiCredits'):
                vals.append(t[j]); j += 1
            if sub == 'SONGS' and song is not None:
                song['lines'].append(', '.join(vals))
            elif sub == 'RADIO HOSTS':
                cur['hosts'] += vals
            elif sub == 'IMAGING VOICE':
                cur['imaging'] += vals
            elif sub:
                cur['other'].setdefault(sub, []).extend(vals)
            i = j; continue
        i += 1
    # keep only sections that look like radio stations (have songs or hosts)
    radio = [s for s in stations if s['songs'] or s['hosts']]
    for s in radio:
        for so in s['songs']:
            L = so.pop('lines')
            so['artist'] = L[0] if L else ''
            so['writers'] = next((l.strip('()') for l in L[1:] if l.startswith('(')), '')
            so['publisher'] = next((l[len('Published by '):] for l in L if l.startswith('Published by')), '')
            so['label'] = next((l[len('Courtesy of '):] for l in L if l.startswith('Courtesy of')), '')
            extra = [l for l in L[1:] if not (l.startswith('(') or l.startswith('Published by') or l.startswith('Courtesy of'))]
            if extra:
                so['extra'] = extra
    return radio


if __name__ == '__main__':
    main(*sys.argv[1:3])
