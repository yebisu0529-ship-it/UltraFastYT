import os
import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter1d
rng = np.random.default_rng(3)
W, H = 1200, 600
base = rng.normal(size=(H, W))
long = gaussian_filter1d(base, 190, axis=1, mode='wrap')
mid = gaussian_filter1d(rng.normal(size=(H, W)), 46, axis=1, mode='wrap')
fine = gaussian_filter1d(rng.normal(size=(H, W)), 9, axis=1, mode='wrap')
mix = sum(k * layer / layer.std() for k, layer in ((0.6, long), (0.5, mid), (0.35, fine)))
mix = gaussian_filter1d(mix, 0.55, axis=0, mode='wrap')
mix /= np.abs(mix).max()
grey = np.clip(128 + mix * 34, 0, 255).astype(np.uint8)
out = 'M:/Tools/ufyt-arena-opus/docs/assets/brushed.webp'
Image.fromarray(grey, 'L').convert('RGB').save(out, quality=46, method=6)
print(os.path.getsize(out) // 1024, 'KB')
