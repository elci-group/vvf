import mmap, struct, sys, collections
names = {0:'programme',1:'samples',2:'keyed',3:'block',4:'keyed-block'}
for path in sys.argv[1:]:
    with open(path,'rb') as f:
        m = mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
        pos = 0; rows = []
        while True:
            i = m.find(b'VVF0', pos)
            if i < 0: break
            pos = i + 4
            if m[i+4:i+6] != b'\x0d\x00' or m[i+6:i+8] != b'\x00\x00': continue
            w,h,_,_,fc,px = struct.unpack_from('<6I', m, i+8)
            if w == 0 or w > 512 or h == 0 or h > 512 or px != w*h: continue
            rows.append((m[i+32], w*h*fc))
        per = collections.Counter(); tot = 0
        print(path, 'bricks', len(rows))
        for k in range(0, len(rows), 135):
            c = collections.Counter(names.get(r[0], r[0]) for r in rows[k:k+135])
            print(f'  window {k//135:2d}: ' + ', '.join(f'{n} {c[n]}' for n in names.values() if c[n]))
