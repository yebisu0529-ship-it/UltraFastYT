from pathlib import Path

from PIL import Image, ImageDraw, ImageOps

REPO = Path('M:/Tools/ufyt-design-review')
OUT = REPO / 'docs/assets'
STILL_CINEMA = OUT / 'still-cinema.jpg'

JA_CINEMA_SRC = Path('M:/ufyt-film/footage/frames/video.full/00240.jpg')
EN_HOME_SRC = Path('M:/ufyt-film/design/a32/en-M-home.png')
EN_WATCH_SRC = Path('M:/ufyt-film/design/a32/en-M-watch.png')


def erase_box(img, box, fill):
    ImageDraw.Draw(img).rectangle(box, fill=fill)


def paste_video(img, video_path, box):
    x0, y0, x1, y1 = box
    frame = Image.open(video_path).convert('RGB')
    fitted = ImageOps.fit(frame, (x1 - x0, y1 - y0), method=Image.Resampling.LANCZOS)
    img.paste(fitted, (x0, y0))


def build_ja_cinema():
    img = Image.open(JA_CINEMA_SRC).convert('RGB')
    paste_video(img, STILL_CINEMA, (640, 180, 2800, 1395))
    erase_box(img, (336, 42, 442, 78), img.getpixel((320, 45)))
    erase_box(img, (56, 2086, 84, 2114), img.getpixel((50, 2100)))
    out = img.resize((1536, 864), Image.Resampling.LANCZOS)
    out.save(OUT / 'screen-cinema-ja.webp', 'WEBP', quality=92, method=6)


def build_en_home():
    img = Image.open(EN_HOME_SRC).convert('RGB')
    erase_box(img, (132, 13, 180, 33), img.getpixel((130, 20)))
    erase_box(img, (21, 718, 34, 730), img.getpixel((16, 724)))
    img.save(OUT / 'screen-stage-en.webp', 'WEBP', quality=92, method=6)


def build_en_cinema():
    img = Image.open(EN_WATCH_SRC).convert('RGB')
    paste_video(img, STILL_CINEMA, (255, 65, 1256, 627))
    erase_box(img, (132, 13, 180, 33), img.getpixel((130, 20)))
    erase_box(img, (21, 790, 34, 802), img.getpixel((16, 796)))
    img.save(OUT / 'screen-cinema-en.webp', 'WEBP', quality=92, method=6)


if __name__ == '__main__':
    build_ja_cinema()
    build_en_home()
    build_en_cinema()
    for name in ('screen-cinema-ja.webp', 'screen-stage-en.webp', 'screen-cinema-en.webp'):
        p = OUT / name
        im = Image.open(p)
        print(f'{name}: {im.size} {p.stat().st_size} bytes')
