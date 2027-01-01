import json
import sys

sys.path.insert(0, 'C:/Users/owner/AppData/Local/Temp/ufyt-opus-work/pylib')
from fontTools.pens.basePen import BasePen
from fontTools.ttLib import TTFont
from shapely import affinity
from shapely.geometry import Polygon
from shapely.ops import unary_union

WORK = 'C:/Users/owner/AppData/Local/Temp/ufyt-opus-work/'
STEPS = 14


class Flatten(BasePen):
    def __init__(self, glyphs):
        super().__init__(glyphs)
        self.rings = []

    def _moveTo(self, p):
        self.ring = [p]

    def _lineTo(self, p):
        self.ring.append(p)

    def _curveToOne(self, a, b, c):
        o = self.ring[-1]
        for i in range(1, STEPS + 1):
            t = i / STEPS
            u = 1 - t
            self.ring.append(tuple(u**3 * o[k] + 3 * u * u * t * a[k] + 3 * u * t * t * b[k] + t**3 * c[k] for k in (0, 1)))

    def _qCurveToOne(self, a, b):
        o = self.ring[-1]
        for i in range(1, STEPS + 1):
            t = i / STEPS
            u = 1 - t
            self.ring.append(tuple(u * u * o[k] + 2 * u * t * a[k] + t * t * b[k] for k in (0, 1)))

    def _closePath(self):
        self.rings.append(self.ring)

    _endPath = _closePath


def area(ring):
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(ring, ring[1:] + ring[:1])) / 2


def shape(font, text, track):
    glyphs = font.getGlyphSet()
    cmap = font.getBestCmap()
    x = 0
    parts = []
    for char in text:
        name = cmap[ord(char)]
        pen = Flatten(glyphs)
        glyphs[name].draw(pen)
        solid = [Polygon(r).buffer(0) for r in pen.rings if area(r) < 0]
        holes = [Polygon(r).buffer(0) for r in pen.rings if area(r) > 0]
        outline = unary_union(solid).difference(unary_union(holes)) if holes else unary_union(solid)
        x0, _, x1, _ = outline.bounds
        parts.append(affinity.translate(outline, x - x0, 0))
        x += x1 - x0 + track * font['head'].unitsPerEm
    return unary_union(parts)


def fit(shapes, width, height):
    sizes = [(s.bounds[2] - s.bounds[0], s.bounds[3] - s.bounds[1]) for s in shapes]
    return min(min(width / w for w, _ in sizes), min(height / h for _, h in sizes))


def rings(geometry):
    polys = geometry.geoms if hasattr(geometry, 'geoms') else [geometry]
    out = []
    for poly in polys:
        if poly.area < 0.002:
            continue
        for ring in [poly.exterior, *poly.interiors]:
            out.append([[round(x, 5), round(y, 5)] for x, y in list(ring.coords)[:-1]])
    return out


specs = {
    'ja-wide': ('M:/ufyt-film/fonts/DelaGothicOne-Regular.ttf', ('聴く', '観る'), 0.035, (5.3, 2.5), 0.040),
    'ja-tall': ('M:/ufyt-film/fonts/DelaGothicOne-Regular.ttf', ('聴く', '観る'), 0.035, (4.7, 2.1), 0.034),
    'en-wide': (WORK + 'fonts/ArchivoXCond-Black.ttf', ('Listen', 'Watch'), 0.018, (5.3, 2.5), 0.0),
    'en-tall': (WORK + 'fonts/ArchivoXCond-Black.ttf', ('Listen', 'Watch'), 0.018, (4.7, 2.1), 0.0),
    'key': ('M:/ufyt-film/fonts/DelaGothicOne-Regular.ttf', ('V',), 0, (0.74, 0.62), 0.0),
}
BEVEL = 0.022
result = {}
for name, (path, words, track, box, thin) in specs.items():
    font = TTFont(path)
    shapes = [shape(font, w, track) for w in words]
    scale = fit(shapes, *box)
    made = []
    for s in shapes:
        s = affinity.scale(s, scale, scale, origin=(0, 0))
        inner = s.buffer(-(thin + (0 if name == 'key' else BEVEL)), join_style='mitre', mitre_limit=2.5)
        inner = inner.simplify(0.0008)
        x0, y0, x1, y1 = s.bounds
        inner = affinity.translate(inner, -(x0 + x1) / 2, -(y0 + y1) / 2)
        made.append({'rings': rings(inner), 'width': x1 - x0, 'height': y1 - y0})
    result[name] = made
    print(name, [(round(m['width'], 2), round(m['height'], 2), len(m['rings'])) for m in made])
json.dump(result, open(WORK + 'blender/outlines.json', 'w'))
