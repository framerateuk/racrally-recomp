# own artwork: a rally car at night, seen from the front
# python3 tools/racrally/make_icon.py assets preview.png
import sys
from PIL import Image, ImageDraw, ImageFilter
N=1024; out=sys.argv[1]
def layer(): return Image.new('RGBA',(N,N),(0,0,0,0))
bg=Image.new('RGBA',(N,N)); d=ImageDraw.Draw(bg)
for y in range(N):
    t=y/N; d.line([(0,y),(N,y)],fill=(int(10+22*t),int(20+38*t),int(48+44*t),255))
def tree(x,base,h,c):
    for i in range(4):
        w=h*(0.17+0.075*i); top=base-h+i*h*0.2; d.polygon([(x,top),(x-w,top+h*0.36),(x+w,top+h*0.36)],fill=c)
for x,h in ((60,470),(215,380),(350,300),(674,300),(810,380),(965,470)): tree(x,640,h,(10,34,40,255))
for x,h in ((-10,600),(135,440),(890,440),(1035,600)): tree(x,690,h,(6,22,28,255))
d.rectangle([0,640,N,N],fill=(20,38,30,255))
d.polygon([(400,640),(624,640),(1010,N),(14,N)],fill=(74,60,48,255))
g=layer(); e=ImageDraw.Draw(g)
e.polygon([(330,690),(420,690),(560,N),(-60,N)],fill=(255,232,170,120)); e.polygon([(604,690),(694,690),(1084,N),(464,N)],fill=(255,232,170,120))
bg=Image.alpha_composite(bg,g.filter(ImageFilter.GaussianBlur(26))); d=ImageDraw.Draw(bg)
B=(30,82,190,255); D=(16,40,104,255); K=(12,14,20,255); Y=(255,196,40,255)
for x in (232,692): d.rounded_rectangle([x,660,x+100,820],24,fill=K)
d.polygon([(352,360),(672,360),(748,530),(276,530)],fill=D); d.polygon([(376,384),(648,384),(708,520),(316,520)],fill=(120,170,200,255))
d.polygon([(376,384),(470,384),(400,520),(316,520)],fill=(168,208,226,255))
d.rounded_rectangle([206,510,818,750],60,fill=B); d.polygon([(330,510),(694,510),(730,610),(294,610)],fill=(44,104,220,255))
d.polygon([(476,510),(548,510),(562,612),(462,612)],fill=Y)
d.rounded_rectangle([214,694,810,764],26,fill=D); d.rounded_rectangle([392,632,632,690],16,fill=K)
for x in (150,): d.rounded_rectangle([x,500,x+80,548],18,fill=B); d.rounded_rectangle([N-x-80,500,N-x,548],18,fill=B)
g=layer(); e=ImageDraw.Draw(g)
for x in (298,726): e.ellipse([x-150,510,x+150,810],fill=(255,236,170,150))
for x in (440,584): e.ellipse([x-85,475,x+85,645],fill=(255,240,190,130))
bg=Image.alpha_composite(bg,g.filter(ImageFilter.GaussianBlur(40))); d=ImageDraw.Draw(bg)
for x in (298,726): d.ellipse([x-62,598,x+62,722],fill=(255,250,226,255))
for x in (440,584): d.ellipse([x-42,518,x+42,602],fill=K); d.ellipse([x-34,526,x+34,594],fill=(255,248,214,255))
m=Image.new('L',(N,N),0); ImageDraw.Draw(m).rounded_rectangle([24,24,N-24,N-24],190,fill=255); bg.putalpha(m)
bg.resize((256,256),Image.LANCZOS).save(out+'/racrally/icon.png')
bg.resize((256,256),Image.LANCZOS).save(out+'/racrally.ico',sizes=[(s,s) for s in (16,24,32,48,64,128,256)])
S=Image.new('RGB',(460,260),(230,230,230)); i=bg.resize((256,256),Image.LANCZOS); S.paste(i,(0,0),i)
for s,p in ((96,(270,10)),(48,(380,10)),(32,(380,70)),(16,(380,120))): i=bg.resize((s,s),Image.LANCZOS); S.paste(i,p,i)
S.save(sys.argv[2])
