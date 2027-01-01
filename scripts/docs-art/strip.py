import numpy as np, wave
from PIL import Image
W='C:/Users/owner/AppData/Local/Temp/ufyt-opus-work/'
w=wave.open('M:/ufyt-film/music/master.wav'); n=w.getnframes(); sr=w.getframerate()
raw=np.frombuffer(w.readframes(n),np.uint8).reshape(-1,3).astype(np.int32)
x=(raw[:,0]|(raw[:,1]<<8)|(raw[:,2]<<16)); x=np.where(x&0x800000,x-0x1000000,x)/8388608
x=x.reshape(-1,2).mean(1); dur=n/sr
bars=278
edges=np.linspace(0,len(x),bars+1).astype(int)
rms=np.array([np.sqrt((x[a:b]**2).mean()) for a,b in zip(edges,edges[1:])])
v=(rms/rms.max())**0.85
digits='0123456789abcdefghijklmnopqrstuvwxyz'
text=''.join(digits[int(round(k*35))] for k in v)
open(W+'final/wave.txt','w').write(text); print(dur,len(text)); print(text)
fps=1680/140
cols=[]
H=300
for i in range(0,1668,2):
    im=Image.open(f'M:/ufyt-film/video/row/{i:04d}.png').convert('RGB')
    c=im.crop((1278,0,1282,1440)).resize((2,H),Image.LANCZOS)
    cols.append(np.asarray(c))
slit=np.concatenate(cols,1); Image.fromarray(slit).save(W+'shots/slit.png'); print(slit.shape)
cells=14; cw,ch=188,300
strip=Image.new('RGB',(cells*cw,ch))
for k in range(cells):
    t=(k+.5)*139/cells
    im=Image.open(f'M:/ufyt-film/video/row/{min(1679,int(t*12)):04d}.png').convert('RGB')
    h=1440; ww=int(h*cw/ch); im=im.crop((1280-ww//2,0,1280+ww//2,h)).resize((cw,ch),Image.LANCZOS)
    strip.paste(im,(k*cw,0))
strip.save(W+'shots/cells.png')
