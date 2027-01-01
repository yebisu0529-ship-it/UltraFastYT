import json
import os
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.parse
from pathlib import Path

from PIL import Image, ImageDraw, ImageOps

REPO = Path(__file__).resolve().parents[2]
OUT = REPO / 'docs/assets'
STILL_CINEMA = OUT / 'still-cinema.jpg'
FILM_ROOT = Path(os.environ.get('UFYT_FILM_ROOT', REPO.parent / 'ufyt-film'))
JA_CINEMA_SRC = FILM_ROOT / 'footage/frames/video.full/00240.jpg'

sys.path.insert(0, str(FILM_ROOT / 'stage'))
import film  # noqa: E402

KAERIMICHI_LRC = """[00:00.00]雪の残る坂道で
[00:09.00]靴の音が静かに響く
[00:18.00]遠い駅のあかりがゆれて
[00:27.00]白い息が空へ溶けていく
[00:36.00]ポケットの中で鍵が鳴る
[00:40.00]帰り道の灯が ひとつまた灯る
[00:49.00]今日のことばを そっと置いていこう
[00:58.00]風のない角を曲がれば もうすぐ
[01:07.00]あたたかい窓が こちらを見ている
[01:16.00]足あとの数だけ 夜がほどけていく
"""

NORTHBOUND_LRC = """[00:00.00]Highway gold across the windshield glass
[00:09.00]Watching every timberline go past
[00:18.00]Amber ridges climbing into pink and blue
[00:27.00]Quiet radio carrying us through
[00:36.00]Miles of open valley underneath the sky
[00:40.00]Chasing second sunlight over Northbound pines
[00:49.00]Nothing in the mirror, nothing left to prove
[00:58.00]Just the steady rhythm of the mountain road
[01:07.00]Coffee cooling slowly on the dashboard rail
[01:16.00]Every turning ridge begins another tale
"""

EN_DEMO_LRC = """[00:00.00]Postmarked after midnight on a northbound train
[00:07.50]Ink still wet beneath the station awning rain
[00:15.00]Every corner lantern keeps a slower pace
[00:22.50]Folding paper shadows down by Paper Moon
[00:30.00]Ticket stubs and coffee in the window light
[00:37.50]Counting passing bridges through the harbor night
[00:41.50]Keep the tape rolling past the harbor bend
[00:49.00]Let the streetlights blur until the morning comes
[00:56.50]Coins beside the doorway, static on the dial
[01:04.00]Footsteps down the alley quiet for a while
[01:11.50]Letters drift like headlights through the autumn trees
[01:19.00]Fold the map away and listen to the breeze
"""

EN_VIDEO_OVERRIDES = {
    'tsuzukikara': ('Todaimoto - Tsuzukikara (Official Video)', '2.1M views', '3 weeks ago'),
    'vLive000001': ('Todaimoto - Last Train Window (Live)', '310K views', '1 month ago'),
    'vRain000001': ('Rain on the Window 3 Hours | Ambient', '960K views', '5 months ago'),
    'vEgg0000001': ('Late-Night Egg Sandwich in a Small Kitchen', '1.8M views', '2 weeks ago'),
    'vTrain00001': ('First Train by the Sea, 90 Minutes [4K]', '120K views', '4 days ago'),
    'vCode000001': ('Tiny Music Player in Rust #12: Lyrics', '8.2K views', '1 day ago'),
    'vFire000001': ('Solo Camp, Just the Campfire', '470K views', '8 months ago'),
    'vRecord0001': ('Bringing a Dead Turntable Back to Life', '730K views', '3 months ago'),
    'vLoud000001': ('Loudness Explained in 10 Minutes', '220K views', '6 days ago'),
}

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


def start_temp_server(tmp_dir, port_en=False):
    srv_dir = tmp_dir / ('server-en' if port_en else 'server-ja')
    srv_dir.mkdir(parents=True, exist_ok=True)
    lrc_pm = tmp_dir / 'paperMoon00.lrc'
    lrc_pm.write_text(EN_DEMO_LRC, encoding='utf-8')
    lrc_km = tmp_dir / 'kaerimichi0.lrc'
    lrc_km.write_text(KAERIMICHI_LRC, encoding='utf-8')
    lrc_nb = tmp_dir / 'northbound0.lrc'
    lrc_nb.write_text(NORTHBOUND_LRC, encoding='utf-8')
    src = (FILM_ROOT / 'server/server.py').read_text(encoding='utf-8')
    src = src.replace('HERE = Path(__file__).resolve().parent\nROOT = HERE.parent', f'HERE = Path({str(srv_dir)!r})\nROOT = Path({FILM_ROOT.as_posix()!r})')
    src = src.replace(
        'file = ROOT/"music/final"/t.get("lyrics",t.get("audio",t["id"])+".lrc")',
        f'_LMAP = {{"paperMoon00": Path({str(lrc_pm)!r}), "kaerimichi0": Path({str(lrc_km)!r}), "northbound0": Path({str(lrc_nb)!r})}}\n'
        '            file = _LMAP.get(t["id"], ROOT/"music/final"/t.get("lyrics",t.get("audio",t["id"])+".lrc"))',
    )
    en_patch = (
        f'        for _vid, (_t, _vw, _ag) in {EN_VIDEO_OVERRIDES!r}.items():\n'
        '            if _vid in self.videos:\n'
        '                self.videos[_vid].update(title=_t, views=_vw, age=_ag)\n'
        if port_en else ''
    )
    src = src.replace(
        'self.pages = {x["id"]:x for x in self.items if "seconds" not in x}',
        'self.pages = {x["id"]:x for x in self.items if "seconds" not in x}\n'
        '        self.tracks["paperMoon00"].update(seconds=139, audio="tsuzukikara", video="tsuzukikara", plays="48K views", likes="3.2K", age="3 weeks ago")\n'
        '        self.tracks["kaerimichi0"].update(seconds=139, audio="tsuzukikara", video="tsuzukikara", plays="156万回再生", likes="2.4万", age="2 週間前")\n'
        '        self.tracks["northbound0"].update(seconds=139, audio="tsuzukikara", video="tsuzukikara", plays="611K views", likes="18K", age="1 month ago")\n'
        '        self.channels["UCfilmMarblepost00000003"]["subscribers"] = "129K subscribers"\n'
        '        self.channels["UCfilmKanata000000000008"]["subscribers"] = "465K subscribers"\n'
        + en_patch,
    )
    src = src.replace(
        'CACHE = HERE / "cache"',
        f'CACHE = Path({(FILM_ROOT / "server/cache").as_posix()!r})',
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
    for f in (FILM_ROOT / 'stage/base/rytm-portable').glob('library.db*'):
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
        queue_tracks = [tracks[main_id]] + [tracks[qid] for qid in queue_ids if qid != main_id]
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


def dedupe_home_db(db_path):
    """Remove duplicate-album and meal-tray cover tracks from the TEMP copy of library.db so Home shows 6 distinct music covers."""
    dupes = ('shudenMado0', 'rokujoUmi00', 'tadaimaRen0', 'hanbunYoru0', 'kageOkuri00', 'nijiRecipe0', 'butter00000', 'vLive000001', 'amadareTei0')
    con = sqlite3.connect(db_path)
    try:
        con.executemany('DELETE FROM play_history WHERE track_id = ?', [(t,) for t in dupes])
        con.commit()
    finally:
        con.close()


def capture_ja_studio():
    w, h, scale = 1536, 864, 2.0
    p = film.Player('docs-r3-ja', scale=scale, args=('--no-tray',))
    p.data.mkdir(parents=True, exist_ok=True)
    for f in p.data.glob('library.db*'):
        f.unlink()
    for f in (FILM_ROOT / 'stage/base/rytm-portable').glob('library.db*'):
        shutil.copy2(f, p.data / f.name)
    dedupe_home_db(p.data / 'library.db')
    base_cfg = film.CONFIG
    film.CONFIG = (
        base_cfg
        .replace('auto_headroom = false', 'auto_headroom = true')
        .replace('waveform_fx_mode = "dynamic"', 'waveform_fx_mode = "off"')
        .replace('\n[eq]\n', '\nalbum_art_adaptive_tint = false\n\n[eq]\n')
        + 'enabled = true\n'
        + 'preset = "Bass Boost"\n'
        + 'bands_db = [6.0, 5.0, 3.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]\n'
        + 'loudness_norm = true\n'
        + 'true_peak_limiter = true\n'
        + '\n[stage]\nvisualizer = "off"\n'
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
        queue_tracks = [tracks['tsuzukikara']] + [tracks[qid] for qid in JA_QUEUE_IDS]
        p.api('POST', '/api/player/queue', {
            'tracks': queue_tracks,
            'play_now': True,
            'start_index': 0,
            'shuffle': False,
        })
        wait_playing(p)
        p.api('POST', '/api/player/seek', {'position_ms': 43000})

        # Home (distinct covers)
        p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'home', 'axis': 'music'})
        time.sleep(2.2)
        home = clean_chrome(p.picture().resize((w, h), Image.Resampling.LANCZOS))
        home.save(OUT / 'screen-home.png', 'PNG', optimize=True)
        print(f'Saved {OUT / "screen-home.png"} ({(OUT / "screen-home.png").stat().st_size} bytes)')

        # Copilot drawer over Home
        p.key('J', mods='ctrl')
        time.sleep(1.5)
        cop = clean_chrome(p.picture().resize((w, h), Image.Resampling.LANCZOS))
        cop.save(OUT / 'screen-copilot.png', 'PNG', optimize=True)
        print(f'Saved {OUT / "screen-copilot.png"} ({(OUT / "screen-copilot.png").stat().st_size} bytes)')

        # Close Copilot, open EQ Studio with auto_headroom ON (no warning)
        p.key('Escape')
        time.sleep(0.6)
        p.api('POST', '/api/player/eq', {
            'enabled': True,
            'preset': 'Bass Boost',
            'bands_db': [6.0, 5.0, 3.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            'loudness_norm': True,
            'crossfade_secs': 0.0,
            'bass_boost': 0.0,
            'true_peak_limiter': True,
            'auto_headroom': True,
        })
        p.key('E')
        time.sleep(1.6)
        eq = clean_chrome(p.picture().resize((w, h), Image.Resampling.LANCZOS))
        eq.save(OUT / 'screen-eq.png', 'PNG', optimize=True)
        print(f'Saved {OUT / "screen-eq.png"} ({(OUT / "screen-eq.png").stat().st_size} bytes)')
    finally:
        p.stop()


def clean_compact_chrome(img):
    """Remove obsolete ALPHA text strictly right of 'UltraFastYT' in 940x529->1536x864 captures, keeping the full wordmark intact."""
    im = img.convert('RGB')
    w, h = im.size
    tb_bg = im.getpixel((int(w * 0.22), int(h * 0.04)))
    # In 940x529 scaled to 1536x864, UltraFastYT ends ~x=200 (0.13*w); ALPHA sits around x=212..282 (0.138..0.190*w).
    erase_box(im, (int(w * 0.135), int(h * 0.02), int(w * 0.195), int(h * 0.068)), tb_bg)
    # Remove tiny left-bottom status dot next to sound details if present
    sb_bg = im.getpixel((int(w * 0.012), int(h * 0.85)))
    for y in range(int(h * 0.80), int(h * 0.89)):
        for x in range(int(w * 0.012), int(w * 0.045)):
            r, g, b = im.getpixel((x, y))
            if (g > r + 20 and g > 90) or (b > r + 35 and b > 140):
                erase_box(im, (x - 4, y - 4, x + 5, y + 5), sb_bg)
    return im


def capture_compact_locale(tag, locale, main_id, queue_ids, seek_s, save_stage, save_cinema=None, save_mobile=None):
    """Capture uncropped 16:9 native app window at 940x529 logical so stage enters HeroDensity::Compact with matte studio-noir."""
    w, h, scale = 940, 529, 2.0
    out_w, out_h = 1536, 864
    p = film.Player(tag, scale=scale, args=('--no-tray',))
    p.data.mkdir(parents=True, exist_ok=True)
    for f in p.data.glob('library.db*'):
        f.unlink()
    for f in (FILM_ROOT / 'stage/base/rytm-portable').glob('library.db*'):
        shutil.copy2(f, p.data / f.name)
    base_cfg = film.CONFIG
    film.CONFIG = (
        base_cfg
        .replace('locale = "ja"', f'locale = "{locale}"')
        .replace('waveform_fx_mode = "dynamic"', 'waveform_fx_mode = "off"')
        .replace('\n[eq]\n', '\nalbum_art_adaptive_tint = false\nglass_mode = "off"\n\n[eq]\n')
        + '\n[stage]\nvisualizer = "off"\n'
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
        queue_tracks = [tracks[main_id]] + [tracks[qid] for qid in queue_ids if qid != main_id]
        p.api('POST', '/api/player/queue', {
            'tracks': queue_tracks,
            'play_now': True,
            'start_index': 0,
            'shuffle': False,
        })
        wait_playing(p)
        p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'stage', 'axis': 'music'})
        p.api('POST', '/api/player/seek', {'position_ms': round(seek_s * 1000)})
        time.sleep(0.9)
        p.api('POST', '/api/player/pause')
        time.sleep(0.5)
        st2 = p.state()
        print(f'[compact {locale}] state={st2.get("status")} pos={st2.get("position_ms")}')
        shot = clean_compact_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS))
        if save_stage.suffix == '.webp':
            shot.save(save_stage, 'WEBP', quality=92, method=6)
        else:
            shot.save(save_stage, 'PNG', optimize=True)
        print(f'Saved {save_stage} ({save_stage.stat().st_size} bytes)')

        if save_mobile is not None:
            # Crisp content crop of the compact Stage panel (album + title + large lyrics + progress) without sidebar or edge collision
            mob = shot.crop((364, 72, 1536, 756))
            mob.save(save_mobile, 'WEBP', quality=92, method=6)
            print(f'Saved {save_mobile} ({save_mobile.stat().st_size} bytes)')

        if save_cinema is not None:
            p.api('POST', '/api/player/resume')
            time.sleep(0.2)
            p.api('POST', '/api/player/seek', {'position_ms': 43000})
            p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'home', 'axis': 'music'})
            time.sleep(0.4)
            p.key('V')
            time.sleep(3.2)
            cin = clean_compact_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS))
            cin.save(save_cinema, 'WEBP', quality=92, method=6)
            print(f'Saved {save_cinema} ({save_cinema.stat().st_size} bytes)')
    finally:
        p.stop()


def stamp_brand_icon(img):
    """Replace ONLY the legacy top-left app icon (first contiguous non-bg run) with icon-256.png, never touching 'UltraFastYT'."""
    im = img.convert('RGBA')
    w, h = im.size
    tb_bg = im.getpixel((4, int(h * 0.032)))[:3]
    y_lo, y_hi = int(h * 0.008), int(h * 0.062)
    def col_has_fg(x):
        return any(
            abs(im.getpixel((x, y))[0] - tb_bg[0])
            + abs(im.getpixel((x, y))[1] - tb_bg[1])
            + abs(im.getpixel((x, y))[2] - tb_bg[2]) > 42
            for y in range(y_lo, y_hi)
        )
    # Find FIRST contiguous run of columns (strictly the icon square, stopping at the gap before 'U').
    x0 = x1 = None
    for x in range(int(w * 0.006), int(w * 0.045)):
        if col_has_fg(x):
            if x0 is None:
                x0 = x
            x1 = x
        elif x0 is not None and (x1 - x0) >= 12:
            break
    if x0 is None or x1 is None:
        return im.convert('RGB')
    # Measure exact y span strictly within x0..x1 using higher threshold so titlebar hairline is excluded
    ys = [
        y for y in range(int(h * 0.005), int(h * 0.062))
        if any(
            abs(im.getpixel((x, y))[0] - tb_bg[0])
            + abs(im.getpixel((x, y))[1] - tb_bg[1])
            + abs(im.getpixel((x, y))[2] - tb_bg[2]) > 55
            for x in range(x0, x1 + 1)
        )
    ]
    if not ys:
        return im.convert('RGB')
    by0, by1 = min(ys), max(ys)
    # Make exact square matching icon width (never spilling onto the wordmark)
    side = min(max(x1 - x0 + 1, by1 - by0 + 1), int(h * 0.048), 36)
    cx = (x0 + x1 + 1) // 2
    cy = (by0 + by1 + 1) // 2
    ix0 = cx - side // 2
    iy0 = cy - side // 2
    print(f'stamp_brand_icon ({w}x{h}): x={x0}..{x1} y={by0}..{by1} side={side} pos=({ix0},{iy0}) bg={tb_bg}')
    ImageDraw.Draw(im).rectangle((x0 - 2, by0 - 2, x1 + 2, by1 + 2), fill=(*tb_bg, 255))
    icon = Image.open(OUT / 'icon-256.png').convert('RGBA').resize((side, side), Image.Resampling.LANCZOS)
    im.alpha_composite(icon, (ix0, iy0))
    return im.convert('RGB')


def find_compact_cinema_video_box(img):
    """Detect exact inner 16:9 dark video rectangle inside 936x592->1520x960 Cinema view."""
    im = img.convert('RGB')
    w, h = im.size
    # Sample a row cleanly inside the video viewport (right of the sidebar, around y=0.35*h)
    y_probe = int(h * 0.35)
    x_start = int(w * 0.25)
    x_end = int(w * 0.96)
    dark_xs = [x for x in range(x_start, x_end) if sum(im.getpixel((x, y_probe))) < 14]
    if len(dark_xs) < int(w * 0.3):
        return None
    x0, x1 = dark_xs[0], dark_xs[-1] + 1
    mid_x = (x0 + x1) // 2
    dark_ys = [y for y in range(int(h * 0.08), int(h * 0.78)) if sum(im.getpixel((mid_x, y))) < 14]
    if len(dark_ys) < int(h * 0.25):
        return None
    y0, y1 = dark_ys[0], dark_ys[-1] + 1
    print(f'Compact cinema video box: {(x0, y0, x1, y1)} size={x1-x0}x{y1-y0}')
    return (x0, y0, x1, y1)


def capture_r5_locale(tag, locale, main_id, queue_ids, seek_s, save_stage, save_cinema=None, save_mobile=None):
    """Capture actively-playing (pause icon), unclipped 936x592->1520x960 Compact Stage with Kinetic lyrics and matching brand mark."""
    w, h, scale = 936, 592, 2.0
    out_w, out_h = 1520, 960
    p = film.Player(tag, scale=scale, args=('--no-tray',))
    p.data.mkdir(parents=True, exist_ok=True)
    for f in p.data.glob('library.db*'):
        f.unlink()
    for f in (FILM_ROOT / 'stage/base/rytm-portable').glob('library.db*'):
        shutil.copy2(f, p.data / f.name)
    base_cfg = film.CONFIG
    film.CONFIG = (
        base_cfg
        .replace('locale = "ja"', f'locale = "{locale}"')
        .replace('waveform_fx_mode = "dynamic"', 'waveform_fx_mode = "off"')
        .replace('\n[eq]\n', '\nalbum_art_adaptive_tint = false\nglass_mode = "off"\n\n[eq]\n')
        + '\n[stage]\nvisualizer = "off"\nlyrics = "kinetic"\n'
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
        queue_tracks = [tracks[main_id]] + [tracks[qid] for qid in queue_ids if qid != main_id]
        p.api('POST', '/api/player/queue', {
            'tracks': queue_tracks,
            'play_now': True,
            'start_index': 0,
            'shuffle': False,
        })
        wait_playing(p)
        p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'stage', 'axis': 'music'})
        p.api('POST', '/api/player/seek', {'position_ms': round(seek_s * 1000)})
        time.sleep(1.0)
        st2 = p.state()
        print(f'[r5 {locale}] state={st2.get("status")} pos={st2.get("position_ms")}')
        shot = stamp_brand_icon(clean_compact_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS)))
        if save_stage.suffix == '.webp':
            shot.save(save_stage, 'WEBP', quality=92, method=6)
        else:
            shot.save(save_stage, 'PNG', optimize=True)
        print(f'Saved {save_stage} ({save_stage.stat().st_size} bytes)')

        if save_mobile is not None:
            # Crisp content crop of active Kinetic Stage (cover + title + huge lyrics + dock)
            mob = shot.crop((356, 76, 1520, 816))
            mob.save(save_mobile, 'WEBP', quality=92, method=6)
            print(f'Saved {save_mobile} ({save_mobile.stat().st_size} bytes)')

        if save_cinema is not None:
            p.api('POST', '/api/player/seek', {'position_ms': 43000})
            p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'home', 'axis': 'music'})
            time.sleep(0.4)
            p.key('V')
            time.sleep(2.4)
            cin = stamp_brand_icon(clean_compact_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS)))
            box = find_compact_cinema_video_box(cin)
            if box:
                paste_video(cin, STILL_CINEMA, box)
            cin.save(save_cinema, 'WEBP', quality=92, method=6)
            print(f'Saved {save_cinema} ({save_cinema.stat().st_size} bytes)')
    finally:
        p.stop()


def clean_alpha_dynamic(img):
    """Remove obsolete ALPHA badge strictly after the icon+wordmark runs, plus bottom-left status dot if present."""
    im = img.convert('RGB')
    w, h = im.size
    tb_bg = im.getpixel((int(w * 0.24), int(h * 0.032)))
    y_lo, y_hi = int(h * 0.012), int(h * 0.058)

    def col_has_fg(x):
        return any(
            abs(im.getpixel((x, y))[0] - tb_bg[0])
            + abs(im.getpixel((x, y))[1] - tb_bg[1])
            + abs(im.getpixel((x, y))[2] - tb_bg[2]) > 38
            for y in range(y_lo, y_hi)
        )

    runs = []
    in_run = False
    start = 0
    for x in range(int(w * 0.006), int(w * 0.22)):
        fg = col_has_fg(x)
        if fg and not in_run:
            start = x
            in_run = True
        elif not fg and in_run:
            runs.append((start, x - 1))
            in_run = False
    if in_run:
        runs.append((start, int(w * 0.22) - 1))

    # Group nearby glyph columns (gap <= 6 px) into icon, wordmark, and optional trailing ALPHA run
    groups = []
    for r0, r1 in runs:
        if groups and (r0 - groups[-1][1]) <= 6:
            groups[-1] = (groups[-1][0], r1)
        else:
            groups.append((r0, r1))

    # Print detected groups for easy verification
    print(f'Titlebar fg groups ({w}x{h}): {groups}')
    if len(groups) >= 3:
        wordmark_x1 = groups[1][1]
        for g0, g1 in groups[2:]:
            if g0 > wordmark_x1 + 6 and g1 < int(w * 0.22):
                erase_box(im, (max(wordmark_x1 + 5, g0 - 3), int(h * 0.008), min(int(w * 0.22), g1 + 3), int(h * 0.064)), tb_bg)

    sb_bg = im.getpixel((int(w * 0.012), int(h * 0.85)))
    for y in range(int(h * 0.80), int(h * 0.99)):
        for x in range(int(w * 0.008), int(w * 0.042)):
            r, g, b = im.getpixel((x, y))
            if (g > r + 25 and g > b + 20 and g > 100) or (b > r + 35 and b > 140):
                erase_box(im, (max(0, x - 4), max(0, y - 4), min(w, x + 5), min(h, y + 5)), sb_bg)
    return im


def capture_r6_stage_locale(tag, locale, main_id, queue_ids, seek_s, save_stage, save_mobile):
    """Capture actively playing 936x592->1520x960 Compact Stage with calm 1.40x synced lyrics and no Kinetic HUD."""
    w, h, scale = 936, 592, 2.0
    out_w, out_h = 1520, 960
    p = film.Player(tag, scale=scale, args=('--no-tray',))
    p.data.mkdir(parents=True, exist_ok=True)
    for f in p.data.glob('library.db*'):
        f.unlink()
    for f in (FILM_ROOT / 'stage/base/rytm-portable').glob('library.db*'):
        shutil.copy2(f, p.data / f.name)
    base_cfg = film.CONFIG
    film.CONFIG = (
        base_cfg
        .replace('locale = "ja"', f'locale = "{locale}"')
        .replace('waveform_fx_mode = "dynamic"', 'waveform_fx_mode = "off"')
        .replace('\n[eq]\n', '\nalbum_art_adaptive_tint = false\nglass_mode = "off"\n\n[eq]\n')
        + '\n[stage]\nvisualizer = "off"\nlyrics = "calm"\nfont_scale = 1.40\n'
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
        queue_tracks = [tracks[main_id]] + [tracks[qid] for qid in queue_ids if qid != main_id]
        p.api('POST', '/api/player/queue', {
            'tracks': queue_tracks,
            'play_now': True,
            'start_index': 0,
            'shuffle': False,
        })
        wait_playing(p)
        p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'stage', 'axis': 'music'})
        p.api('POST', '/api/player/seek', {'position_ms': round(seek_s * 1000)})
        time.sleep(1.0)
        st2 = p.state()
        print(f'[r6 {locale}] state={st2.get("status")} pos={st2.get("position_ms")}')
        shot = stamp_brand_icon(clean_compact_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS)))
        if save_stage.suffix == '.webp':
            shot.save(save_stage, 'WEBP', quality=92, method=6)
        else:
            shot.save(save_stage, 'PNG', optimize=True)
        print(f'Saved {save_stage} ({save_stage.stat().st_size} bytes)')

        mob = shot.crop((356, 76, 1520, 816))
        mob.save(save_mobile, 'WEBP', quality=92, method=6)
        print(f'Saved {save_mobile} ({save_mobile.stat().st_size} bytes)')
    finally:
        p.stop()


def stamp_studio_icon_1536(img):
    """Replace ONLY the legacy 22x22 top-left icon at (17, 12) in 1536x864 studio captures, leaving 'UltraFastYT' untouched."""
    im = img.convert('RGBA')
    tb_bg = im.getpixel((4, 24))[:3]
    ImageDraw.Draw(im).rectangle((15, 10, 41, 36), fill=(*tb_bg, 255))
    icon = Image.open(OUT / 'icon-256.png').convert('RGBA').resize((22, 22), Image.Resampling.LANCZOS)
    im.alpha_composite(icon, (17, 12))
    return im.convert('RGB')


def capture_r6_studio():
    """Capture Home, Copilot, and EQ at 1536x864 logical so every row stays unclipped, with 6 clean music covers and matching brand mark."""
    w, h, scale = 1536, 864, 2.0
    out_w, out_h = 1536, 864
    p = film.Player('docs-r6-studio', scale=scale, args=('--no-tray',))
    p.data.mkdir(parents=True, exist_ok=True)
    for f in p.data.glob('library.db*'):
        f.unlink()
    for f in (FILM_ROOT / 'stage/base/rytm-portable').glob('library.db*'):
        shutil.copy2(f, p.data / f.name)
    dedupe_home_db(p.data / 'library.db')
    base_cfg = film.CONFIG
    film.CONFIG = (
        base_cfg
        .replace('auto_headroom = false', 'auto_headroom = true')
        .replace('waveform_fx_mode = "dynamic"', 'waveform_fx_mode = "off"')
        .replace('\n[eq]\n', '\nalbum_art_adaptive_tint = false\nglass_mode = "off"\n\n[eq]\n')
        + 'enabled = true\n'
        + 'preset = "Bass Boost"\n'
        + 'bands_db = [6.0, 5.0, 3.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]\n'
        + 'loudness_norm = true\n'
        + 'true_peak_limiter = true\n'
        + '\n[stage]\nvisualizer = "off"\nlyrics = "calm"\nfont_scale = 1.40\n'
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
        queue_tracks = [tracks['tsuzukikara']] + [tracks[qid] for qid in JA_QUEUE_IDS]
        p.api('POST', '/api/player/queue', {
            'tracks': queue_tracks,
            'play_now': True,
            'start_index': 0,
            'shuffle': False,
        })
        wait_playing(p)
        p.api('POST', '/api/player/seek', {'position_ms': 43000})

        p.api('POST', '/api/ui/command', {'type': 'navigate', 'view': 'home', 'axis': 'music'})
        time.sleep(2.2)
        home = stamp_studio_icon_1536(clean_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS)))
        home.save(OUT / 'screen-home.png', 'PNG', optimize=True)
        print(f'Saved {OUT / "screen-home.png"} ({(OUT / "screen-home.png").stat().st_size} bytes)')

        p.key('J', mods='ctrl')
        time.sleep(1.5)
        cop = stamp_studio_icon_1536(clean_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS)))
        cop.save(OUT / 'screen-copilot.png', 'PNG', optimize=True)
        print(f'Saved {OUT / "screen-copilot.png"} ({(OUT / "screen-copilot.png").stat().st_size} bytes)')

        p.key('Escape')
        time.sleep(0.6)
        p.api('POST', '/api/player/eq', {
            'enabled': True,
            'preset': 'Bass Boost',
            'bands_db': [6.0, 5.0, 3.0, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            'loudness_norm': True,
            'crossfade_secs': 0.0,
            'bass_boost': 0.0,
            'true_peak_limiter': True,
            'auto_headroom': True,
        })
        p.key('E')
        time.sleep(1.6)
        eq = stamp_studio_icon_1536(clean_chrome(p.picture().resize((out_w, out_h), Image.Resampling.LANCZOS)))
        eq.save(OUT / 'screen-eq.png', 'PNG', optimize=True)
        print(f'Saved {OUT / "screen-eq.png"} ({(OUT / "screen-eq.png").stat().st_size} bytes)')
    finally:
        p.stop()


def main():
    mode = sys.argv[1] if len(sys.argv) > 1 else 'all'
    if mode == 'r6_studio':
        tmp_dir = Path(tempfile.mkdtemp(prefix='ufyt-shot-server-'))
        try:
            srv_ja = start_temp_server(tmp_dir, port_en=False)
            print('Started JA temp loopback server on https://127.0.0.77:443')
            try:
                capture_r6_studio()
            finally:
                srv_ja.kill()
                srv_ja.wait(10)
        finally:
            shutil.rmtree(tmp_dir, ignore_errors=True)
            d = FILM_ROOT / 'stage' / 'docs-r6-studio'
            if d.exists():
                shutil.rmtree(d, ignore_errors=True)
        return
    if mode == 'r6_capture':
        tmp_dir = Path(tempfile.mkdtemp(prefix='ufyt-shot-server-'))
        try:
            srv_ja = start_temp_server(tmp_dir, port_en=False)
            print('Started JA temp loopback server on https://127.0.0.77:443')
            try:
                capture_r6_stage_locale(
                    'docs-r6-ja', 'ja', 'kaerimichi0', JA_QUEUE_IDS, 41.0,
                    OUT / 'screen-stage.png',
                    OUT / 'screen-stage-mobile.webp',
                )
                capture_r6_studio()
            finally:
                srv_ja.kill()
                srv_ja.wait(10)
            time.sleep(0.6)
            srv_en = start_temp_server(tmp_dir, port_en=True)
            print('Started EN temp loopback server on https://127.0.0.77:443')
            try:
                capture_r6_stage_locale(
                    'docs-r6-en', 'en', 'northbound0', EN_QUEUE_IDS, 41.0,
                    OUT / 'screen-stage-en.webp',
                    OUT / 'screen-stage-mobile-en.webp',
                )
            finally:
                srv_en.kill()
                srv_en.wait(10)
        finally:
            shutil.rmtree(tmp_dir, ignore_errors=True)
            for tag in ('docs-r6-ja', 'docs-r6-en', 'docs-r6-studio'):
                d = FILM_ROOT / 'stage' / tag
                if d.exists():
                    shutil.rmtree(d, ignore_errors=True)
        return
    if mode == 'r5_capture':
        # Also refresh top-left brand mark on existing Home / EQ / Copilot screenshots
        for fname in ('screen-home.png', 'screen-eq.png', 'screen-copilot.png'):
            fp = OUT / fname
            if fp.exists():
                im = stamp_brand_icon(Image.open(fp))
                im.save(fp, 'PNG', optimize=True)
                print(f'Stamped brand icon on {fp}')
        tmp_dir = Path(tempfile.mkdtemp(prefix='ufyt-shot-server-'))
        try:
            srv_ja = start_temp_server(tmp_dir, port_en=False)
            print('Started JA temp loopback server on https://127.0.0.77:443')
            try:
                capture_r5_locale(
                    'docs-r5-ja', 'ja', 'kaerimichi0', JA_QUEUE_IDS, 41.0,
                    OUT / 'screen-stage.png',
                    save_cinema=OUT / 'screen-cinema-ja.webp',
                    save_mobile=OUT / 'screen-stage-mobile.webp',
                )
            finally:
                srv_ja.kill()
                srv_ja.wait(10)
            time.sleep(0.6)
            srv_en = start_temp_server(tmp_dir, port_en=True)
            print('Started EN temp loopback server on https://127.0.0.77:443')
            try:
                capture_r5_locale(
                    'docs-r5-en', 'en', 'northbound0', EN_QUEUE_IDS, 41.0,
                    OUT / 'screen-stage-en.webp',
                    save_cinema=OUT / 'screen-cinema-en.webp',
                    save_mobile=OUT / 'screen-stage-mobile-en.webp',
                )
            finally:
                srv_en.kill()
                srv_en.wait(10)
        finally:
            shutil.rmtree(tmp_dir, ignore_errors=True)
            for tag in ('docs-r5-ja', 'docs-r5-en'):
                d = FILM_ROOT / 'stage' / tag
                if d.exists():
                    shutil.rmtree(d, ignore_errors=True)
        return
    if mode in ('all', 'ja_cinema'):
        build_ja_cinema()
    if mode == 'r4_capture':
        tmp_dir = Path(tempfile.mkdtemp(prefix='ufyt-shot-server-'))
        try:
            # JA capture with native Japanese video titles
            srv_ja = start_temp_server(tmp_dir, port_en=False)
            print('Started JA temp loopback server on https://127.0.0.77:443')
            try:
                capture_compact_locale(
                    'docs-r4-ja', 'ja', 'tsuzukikara', JA_QUEUE_IDS, 43.0,
                    OUT / 'screen-stage.png',
                    save_cinema=OUT / 'screen-cinema-ja.webp',
                    save_mobile=OUT / 'screen-stage-mobile.webp',
                )
            finally:
                srv_ja.kill()
                srv_ja.wait(10)
            time.sleep(0.6)
            # EN capture with English-localized titles
            srv_en = start_temp_server(tmp_dir, port_en=True)
            print('Started EN temp loopback server on https://127.0.0.77:443')
            try:
                capture_compact_locale(
                    'docs-r4-en', 'en', 'paperMoon00', EN_QUEUE_IDS, 42.0,
                    OUT / 'screen-stage-en.webp',
                    save_cinema=OUT / 'screen-cinema-en.webp',
                    save_mobile=OUT / 'screen-stage-mobile-en.webp',
                )
            finally:
                srv_en.kill()
                srv_en.wait(10)
        finally:
            shutil.rmtree(tmp_dir, ignore_errors=True)
            for tag in ('docs-r4-ja', 'docs-r4-en'):
                d = FILM_ROOT / 'stage' / tag
                if d.exists():
                    shutil.rmtree(d, ignore_errors=True)
        return
    if mode in ('all', 'capture', 'en_capture', 'r3_capture'):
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
            if mode == 'r3_capture':
                capture_ja_studio()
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
            for tag in ('docs-r2-ja', 'docs-r2-en', 'docs-r3-ja'):
                d = FILM_ROOT / 'stage' / tag
                if d.exists():
                    shutil.rmtree(d, ignore_errors=True)


if __name__ == '__main__':
    main()
