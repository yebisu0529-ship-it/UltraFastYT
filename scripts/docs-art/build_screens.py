import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.parse
from pathlib import Path

from PIL import Image, ImageDraw, ImageOps

REPO = Path('M:/Tools/ufyt-design-review')
OUT = REPO / 'docs/assets'
STILL_CINEMA = OUT / 'still-cinema.jpg'
JA_CINEMA_SRC = Path('M:/ufyt-film/footage/frames/video.full/00240.jpg')

FILM_ROOT = Path('M:/ufyt-film')
sys.path.insert(0, str(FILM_ROOT / 'stage'))
import film  # noqa: E402

EN_DEMO_LRC = """[00:00.00]Postmarked after midnight on a blue line train
[00:08.50]Ink still wet beneath the station awning rain
[00:17.00]Every corner lantern hums a slower tune
[00:25.50]Folding paper shadows down by Paper Moon
[00:34.00]Keep the tape rolling past the harbor bend
[00:41.00]Where the quiet chorus opens up again
[00:49.50]No neon static, no crowded browser tab
[00:58.00]Just wood and wire glowing in the listening lab
[01:06.50]Turn the dial gently till the low end breathes
[01:15.00]Letters drift like headlights through the autumn leaves
[01:23.50]Hold the frame a second, watch the skyline clear
[01:32.00]Same beat, wider window, everything is here
"""

JA_QUEUE_IDS = [
    'paperMoon00',
    'secondSunri',
    'harborLight',
    'samenaiUchi',
    'matataki000',
    'toomawari00',
    'northbound0',
    'kaerimichi0',
]

EN_QUEUE_IDS = [
    'secondSunri',
    'harborLight',
    'northbound0',
    'emptyRecita',
]


def erase_box(img, box, fill):
    ImageDraw.Draw(img).rectangle(box, fill=fill)


def paste_video(img, video_path, box):
    x0, y0, x1, y1 = box
    frame = Image.open(video_path).convert('RGB')
    fitted = ImageOps.fit(frame, (x1 - x0, y1 - y0), method=Image.Resampling.LANCZOS)
    img.paste(fitted, (x0, y0))


def clean_chrome(img):
    """Remove obsolete ALPHA titlebar text and bottom-left green dot if present."""
    im = img.convert('RGB')
    w, h = im.size
    tb_bg = im.getpixel((int(w * 0.14), int(h * 0.028)))
    # Check ALPHA region right of UltraFastYT wordmark
    x_lo, x_hi = int(w * 0.085), int(w * 0.13)
    y_lo, y_hi = int(h * 0.012), int(h * 0.045)
    alpha_px = []
    for y in range(y_lo, y_hi):
        for x in range(x_lo, x_hi):
            p = im.getpixel((x, y))
            if abs(p[0] - tb_bg[0]) + abs(p[1] - tb_bg[1]) + abs(p[2] - tb_bg[2]) > 35:
                alpha_px.append((x, y))
    if alpha_px:
        bx0 = max(x_lo, min(p[0] for p in alpha_px) - 3)
        by0 = max(y_lo, min(p[1] for p in alpha_px) - 3)
        bx1 = min(x_hi, max(p[0] for p in alpha_px) + 3)
        by1 = min(y_hi, max(p[1] for p in alpha_px) + 3)
        erase_box(im, (bx0, by0, bx1, by1), tb_bg)

    # Check green dot in bottom-left sidebar above player dock
    sb_bg = im.getpixel((int(w * 0.010), int(h * 0.88)))
    gx_lo, gx_hi = int(w * 0.008), int(w * 0.032)
    gy_lo, gy_hi = int(h * 0.84), int(h * 0.99)
    greens = []
    for y in range(gy_lo, gy_hi):
        for x in range(gx_lo, gx_hi):
            r, g, b = im.getpixel((x, y))
            if g > r + 25 and g > b + 20 and g > 100:
                greens.append((x, y))
    if greens:
        erase_box(
            im,
            (
                min(p[0] for p in greens) - 3,
                min(p[1] for p in greens) - 3,
                max(p[0] for p in greens) + 3,
                max(p[1] for p in greens) + 3,
            ),
            im.getpixel((min(p[0] for p in greens) - 6, min(p[1] for p in greens))),
        )
    return im


def build_ja_cinema():
    img = Image.open(JA_CINEMA_SRC).convert('RGB')
    paste_video(img, STILL_CINEMA, (640, 180, 2800, 1395))
    erase_box(img, (336, 42, 442, 78), img.getpixel((320, 45)))
    erase_box(img, (56, 2086, 84, 2114), img.getpixel((50, 2100)))
    out = img.resize((1536, 864), Image.Resampling.LANCZOS)
    out.save(OUT / 'screen-cinema-ja.webp', 'WEBP', quality=92, method=6)


def port_open(host, port):
    try:
        with socket.create_connection((host, port), timeout=0.4):
            return True
    except OSError:
        return False


def start_temp_server(tmp_dir):
    srv_dir = tmp_dir / 'server'
    srv_dir.mkdir(parents=True, exist_ok=True)
    lrc_path = tmp_dir / 'paperMoon00.lrc'
    lrc_path.write_text(EN_DEMO_LRC, encoding='utf-8')
    src = (FILM_ROOT / 'server/server.py').read_text(encoding='utf-8')
    src = src.replace('HERE = Path(__file__).resolve().parent\nROOT = HERE.parent', f'HERE = Path({str(srv_dir)!r})\nROOT = Path("M:/ufyt-film")')
    src = src.replace(
        'file = ROOT/"music/final"/t.get("lyrics",t.get("audio",t["id"])+".lrc")',
        f'file = Path({str(lrc_path)!r}) if t["id"] == "paperMoon00" else ROOT/"music/final"/t.get("lyrics",t.get("audio",t["id"])+".lrc")',
    )
    src = src.replace(
        'self.pages = {x["id"]:x for x in self.items if "seconds" not in x}',
        'self.pages = {x["id"]:x for x in self.items if "seconds" not in x}\n'
        '        self.tracks["paperMoon00"].update(seconds=139, video="tsuzukikara", plays="48K views", likes="3.2K", age="3 weeks ago")\n'
        '        self.channels["UCfilmMarblepost00000003"]["subscribers"] = "129K subscribers"',
    )
    src = src.replace(
        'CACHE = HERE / "cache"',
        'CACHE = Path("M:/ufyt-film/server/cache")',
    )
    srv_py = srv_dir / 'server.py'
    srv_py.write_text(src, encoding='utf-8')
    proc = subprocess.Popen(
        [sys.executable, str(srv_py), '--no-delay'],
        cwd=str(srv_dir),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    deadline = time.time() + 15
    while time.time() < deadline:
        if port_open('127.0.0.77', 443):
            return proc
        if proc.poll() is not None:
            raise RuntimeError('Temp film server exited early')
        time.sleep(0.1)
    proc.kill()
    raise RuntimeError('Temp film server failed to listen on 127.0.0.77:443')


def find_track(player, track_id, query):
    found = player.api('GET', '/api/music/search?q=' + urllib.parse.quote(query) + '&filter=all')['tracks']
    return next(t for t in found if t['id'] == track_id)


def find_tracks_map(player):
    cat = json.loads((FILM_ROOT / 'catalog/catalog.json').read_text(encoding='utf-8'))
    wanted = set(['tsuzukikara', 'paperMoon00'] + JA_QUEUE_IDS + EN_QUEUE_IDS)
    result = {}
    for t in cat['tracks']:
        if t['id'] in wanted:
            result[t['id']] = find_track(player, t['id'], t['title'])
    return result


def wait_playing(player):
    end = time.time() + 40
    while time.time() < end:
        s = player.state()
        if s['status'].get('state') == 'playing' and s['position_ms'] > 0:
            return
        time.sleep(0.08)


def find_inner_video_box(img):
    """Detect exact black 16:9 video rectangle inside the Cinema view (1536x864)."""
    im = img.convert('RGB')
    w, h = im.size
    bg = im.getpixel((int(w * 0.16), int(h * 0.14)))
    # Top row inside player canvas (far from sidebar)
    xs = [x for x in range(int(w * 0.15), int(w * 0.85)) if sum(im.getpixel((x, int(h * 0.10)))) < 18]
    if not xs:
        return None
    x0, x1 = xs[0], xs[-1] + 1
    ys = [y for y in range(int(h * 0.06), int(h * 0.72)) if sum(im.getpixel((x0 + 25, y))) < 18]
    if not ys:
        return None
    y0, y1 = ys[0], ys[-1] + 1
    # Verify aspect ratio is close to 16:9
    ratio = (x1 - x0) / max(1, y1 - y0)
    print(f'Detected cinema video box: {(x0, y0, x1, y1)} size=({x1-x0}x{y1-y0}) ratio={ratio:.3f} bg={bg}')
    return (x0, y0, x1, y1)


def capture_locale(tag, locale, main_id, queue_ids, seek_s, save_stage, save_cinema=None):
    w, h, scale = 1536, 864, 2.0
    p = film.Player(tag, scale=scale, args=('--no-tray',))
    p.data.mkdir(parents=True, exist_ok=True)
    for f in p.data.glob('library.db*'):
        f.unlink()
    for f in Path('M:/ufyt-film/stage/base/rytm-portable').glob('library.db*'):
        shutil.copy2(f, p.data / f.name)
    base_cfg = film.CONFIG
    film.CONFIG = (
        base_cfg
        .replace('locale = "ja"', f'locale = "{locale}"')
        .replace('waveform_fx_mode = "dynamic"', 'waveform_fx_mode = "off"')
        + '\nalbum_art_adaptive_tint = false\n\n[stage]\nvisualizer = "off"\n'
    )
    try:
        p.prepare('')
    finally:
        film.CONFIG = base_cfg

    rect = (film.SCREEN[0], film.SCREEN[1], round(w * scale), round(h * scale))
    p.start(rect=rect)
    try:
        ds = p.api('GET', '/api/audio/devices')['devices']
        dev = next((d['id'] for d in ds if d['name'].startswith('CABLE Input')), ds[0]['id'])
        p.api('POST', '/api/audio/output', {'device_id': dev, 'exclusive': False})
        p.api('POST', '/api/player/volume', {'volume': 0.8, 'muted': False})
        p.api('PUT', '/api/player/autoplay', {'on': False})
        tracks = find_tracks_map(p)
        p.api('DELETE', '/api/player/queue')
        queue_tracks = [tracks[main_id]] + [tracks[qid] for qid in queue_ids]
        p.api('POST', '/api/player/queue', {
            'tracks': queue_tracks,
            'play_now': True,
            'start_index': 0,
            'shuffle': True,
        })
        wait_playing(p)
        p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'stage', 'axis': 'music'})
        p.api('POST', '/api/player/seek', {'position_ms': round(seek_s * 1000)})
        time.sleep(2.4)
        # Double-check state
        st2 = p.state()
        print(f'[{locale}] state={st2.get("status")} pos={st2.get("position_ms")} qlen={len(st2.get("queue", {}).get("items", []))} shuffle={st2.get("queue", {}).get("shuffle")}')
        shot = p.picture().resize((w, h), Image.Resampling.LANCZOS)
        shot = clean_chrome(shot)
        if save_stage.suffix == '.webp':
            shot.save(save_stage, 'WEBP', quality=92, method=6)
        else:
            shot.save(save_stage, 'PNG', optimize=True)
        print(f'Saved {save_stage} ({save_stage.stat().st_size} bytes)')

        if save_cinema is not None:
            p.api('POST', '/api/player/seek', {'position_ms': round(seek_s * 1000)})
            p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'home', 'axis': 'music'})
            time.sleep(0.5)
            p.key('V')
            time.sleep(3.5)
            cin = p.picture().resize((w, h), Image.Resampling.LANCZOS)
            cin = clean_chrome(cin)
            cin.save(save_cinema, 'WEBP', quality=92, method=6)
            print(f'Saved {save_cinema} ({save_cinema.stat().st_size} bytes)')
    finally:
        p.stop()


def main():
    mode = sys.argv[1] if len(sys.argv) > 1 else 'all'
    if mode in ('all', 'ja_cinema'):
        build_ja_cinema()
    if mode in ('all', 'capture', 'en_capture'):
        tmp_dir = Path(tempfile.mkdtemp(prefix='ufyt-shot-server-'))
        srv_proc = None
        try:
            if not port_open('127.0.0.77', 443):
                srv_proc = start_temp_server(tmp_dir)
                print('Started temp loopback server on https://127.0.0.77:443')
            if mode in ('all', 'capture'):
                capture_locale(
                    'docs-r2-ja', 'ja', 'tsuzukikara', JA_QUEUE_IDS, 43.0,
                    OUT / 'screen-stage.png',
                )
            capture_locale(
                'docs-r2-en', 'en', 'paperMoon00', EN_QUEUE_IDS, 43.0,
                OUT / 'screen-stage-en.webp',
                save_cinema=OUT / 'screen-cinema-en.webp',
            )
        finally:
            if srv_proc is not None and srv_proc.poll() is None:
                srv_proc.kill()
                srv_proc.wait(10)
            shutil.rmtree(tmp_dir, ignore_errors=True)
            for tag in ('docs-r2-ja', 'docs-r2-en'):
                d = FILM_ROOT / 'stage' / tag
                if d.exists():
                    shutil.rmtree(d, ignore_errors=True)


if __name__ == '__main__':
    main()
