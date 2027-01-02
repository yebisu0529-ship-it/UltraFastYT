import os, sys, tempfile
from pathlib import Path
import numpy as np
from PIL import Image
W = Path(tempfile.gettempdir()) / 'ufyt-opus-work'
OUT = Path(__file__).resolve().parents[2] / 'docs/assets'
FILM_ROW = Path(os.environ.get('UFYT_FILM_ROOT', Path(__file__).resolve().parents[3] / 'ufyt-film')) / 'video/row'
rng = np.random.default_rng(7)

def load16(path):
    import subprocess
    probe = Image.open(path)
    w, h = probe.size
    raw = subprocess.run(['ffmpeg', '-v', 'error', '-i', path, '-f', 'rawvideo', '-pix_fmt', 'rgb48le', '-'], capture_output=True, check=True).stdout
    return np.frombuffer(raw, np.uint16).reshape(h, w, 3).astype(np.float64) / 65535

def save(image, name, quality, size=None, grain=0.9):
    if size:
        planes = [Image.fromarray(image[..., c].astype(np.float32), 'F').resize(size, Image.LANCZOS) for c in range(3)]
        image = np.stack([np.asarray(p) for p in planes], -1)
    noise = rng.normal(0, grain, image.shape[:2])[..., None]
    out = np.clip(np.round(image * 255 + noise), 0, 255).astype(np.uint8)
    Image.fromarray(out).save(OUT / name, quality=quality, speed=3, subsampling='4:4:4')
    print(name, out.shape[1::-1], os.path.getsize(OUT / name) // 1024, 'KB')

which = sys.argv[1]
if which == 'wide':
    lang, mode = sys.argv[2:4]
    im = load16(W / f'final/wide-{lang}-{mode}.png')
    save(im, f'plate-{lang}-{mode}-wide@2x.avif', 64)
    save(im, f'plate-{lang}-{mode}-wide.avif', 68, (2400, 960))
elif which == 'tall':
    for lang in ('ja', 'en'):
        for mode in ('music', 'cinema'):
            save(load16(W / f'final/tall-{lang}-{mode}.png'), f'plate-{lang}-{mode}-tall.avif', 66)
elif which == 'keys':
    cells = []
    for layout in ('wide', 'tall'):
        row = [load16(W / f'final/key-{layout}-{lang}-{mode}.png') for lang in ('ja', 'en') for mode in ('music', 'cinema')]
        side = min(r.shape[0] for r in row)
        cells.append(np.concatenate([np.stack([np.asarray(Image.fromarray(r[..., c].astype(np.float32), 'F').resize((384, 384), Image.LANCZOS)) for c in range(3)], -1) for r in row], 1))
    save(np.concatenate(cells, 0), 'vkey-down.avif', 58)
    caps = [Image.open(W / f'final/cap-music-{s}.png').convert('RGBA').resize((224, 224), Image.LANCZOS) for s in ('up', 'down')]
    sheet = Image.new('RGBA', (448, 224))
    for i, c in enumerate(caps): sheet.paste(c, (i * 224, 0))
    sheet.save(OUT / 'keycap.webp', quality=86, method=6, exact=False)
    print('keycap.webp', os.path.getsize(OUT / 'keycap.webp') // 1024, 'KB')
elif which == 'mv':
    cols = []
    for i in range(0, 1668):
        im = Image.open(FILM_ROW / f'{i:04d}.png').convert('RGB')
        cols.append(np.asarray(im.crop((1279, 0, 1281, 1440)).resize((1, 480), Image.LANCZOS)))
    slit = Image.fromarray(np.concatenate(cols, 1)).resize((2400, 480), Image.LANCZOS)
    slit.save(OUT / 'mv-strip.avif', quality=52, speed=3)
    print('mv-strip.avif', os.path.getsize(OUT / 'mv-strip.avif') // 1024, 'KB')
elif which == 'frames':
    sheet = Image.new('RGB', (3200, 1260))
    for k in range(70):
        im = Image.open(FILM_ROW / f'{min(1679, k * 24):04d}.png').convert('RGB').resize((320, 180), Image.LANCZOS)
        sheet.paste(im, (k % 10 * 320, k // 10 * 180))
    sheet.save(OUT / 'mv-frames.avif', quality=52, speed=3)
    print('mv-frames.avif', os.path.getsize(OUT / 'mv-frames.avif') // 1024, 'KB')
    still = Image.open(FILM_ROW / '1200.png').convert('RGB').resize((1600, 900), Image.LANCZOS)
    still.save(OUT / 'still-cinema.jpg', quality=84, progressive=True, optimize=True)
    print('still-cinema.jpg', os.path.getsize(OUT / 'still-cinema.jpg') // 1024, 'KB')
