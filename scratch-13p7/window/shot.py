import struct,sys,zlib
b=open(sys.argv[1],'rb').read(); h=struct.unpack('>25I',b[:100]); hs,w,ht,bpl,nc=h[0],h[4],h[5],h[12],h[19]
o=hs+nc*12; le=h[7]==0; rows=[]
for y in range(ht):
    r=b[o+y*bpl:o+y*bpl+w*4]; out=bytearray(w*3); s=(2,1,0) if le else (1,2,3)
    for k in range(3): out[k::3]=r[s[k]::4]
    rows.append(b'\0'+bytes(out))
c=lambda t,d: struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d))
open(sys.argv[2],'wb').write(b'\x89PNG\r\n\x1a\n'+c(b'IHDR',struct.pack('>IIBBBBB',w,ht,8,2,0,0,0))+c(b'IDAT',zlib.compress(b''.join(rows),6))+c(b'IEND',b''))
