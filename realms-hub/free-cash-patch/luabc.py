import struct
OPS="MOVE LOADK LOADBOOL LOADNIL GETUPVAL GETGLOBAL GETTABLE SETGLOBAL SETUPVAL SETTABLE NEWTABLE SELF ADD SUB MUL DIV MOD POW UNM NOT LEN CONCAT JMP EQ LT LE TEST TESTSET CALL TAILCALL RETURN FORLOOP FORPREP TFORLOOP SETLIST CLOSE CLOSURE VARARG".split()
class F: pass
class Reader:
    def __init__(s,b): s.b=b; s.p=12
    def u8(s): s.p+=1; return s.b[s.p-1]
    def i(s): s.p+=4; return struct.unpack_from('<I',s.b,s.p-4)[0]
    def st(s):
        n=s.i()
        if n==0: return None
        s.p+=n; return s.b[s.p-n:s.p-1].decode('latin1')
    def fn(s,path='0'):
        f=F(); f.path=path; f.start=s.p; f.src=s.st(); f.line=s.i(); f.last=s.i()
        f.nup=s.u8(); f.np=s.u8(); f.va=s.u8(); f.maxs=s.u8()
        n=s.i(); f.code_off=s.p; f.code=list(struct.unpack_from('<%dI'%n,s.b,s.p)); s.p+=4*n
        f.k=[]
        for _ in range(s.i()):
            t=s.u8()
            if t==0:f.k.append(None)
            elif t==1:f.k.append(bool(s.u8()))
            elif t==3:s.p+=8;f.k.append(struct.unpack_from('<d',s.b,s.p-8)[0])
            elif t==4:f.k.append(s.st())
            else: raise ValueError(t)
        f.kids=[s.fn(path+'.'+str(j)) for j in range(s.i())]
        f.lines=[s.i() for _ in range(s.i())]
        f.locs=[(s.st(),s.i(),s.i()) for _ in range(s.i())]
        f.ups=[s.st() for _ in range(s.i())]
        f.end=s.p; f.name=None; return f
def dec(c): return OPS[c&63],(c>>6)&255,(c>>23)&511,(c>>14)&511,c>>14
def walk(f):
    yield f
    for k in f.kids: yield from walk(k)
def name(f):
    # name closures by the SETTABLE / SETGLOBAL that follows them
    j=0
    for i,c in enumerate(f.code):
        o,a,b,cc,bx=dec(c)
        if o=='CLOSURE':
            kid=f.kids[bx]
            for d in f.code[i+1:i+1+kid.nup+1]:
                o2,a2,b2,c2,bx2=dec(d)
                if o2=='SETTABLE' and c2==a and b2>=256: kid.name=f.k[b2-256]; break
                if o2=='SETGLOBAL' and a2==a: kid.name=f.k[bx2]; break
    for k in f.kids: name(k)
def load(p):
    b=open(p,'rb').read(); r=Reader(b); f=r.fn(); assert r.p==len(b),(r.p,len(b)); name(f); return b,f
def dis(f):
    rk=lambda x: repr(f.k[x-256]) if x>=256 else 'R%d'%x
    out=[]
    for i,c in enumerate(f.code):
        o,a,b,cc,bx=dec(c)
        if o in('LOADK','GETGLOBAL','SETGLOBAL'): s='R%d %r'%(a,f.k[bx])
        elif o in('JMP','FORLOOP','FORPREP'): s='R%d ->%d'%(a,i+1+bx-131071)
        elif o=='CLOSURE': s='R%d fn%d'%(a,bx)
        elif o in('GETTABLE','SELF'): s='R%d R%d %s'%(a,b,rk(cc))
        elif o in('SETTABLE','EQ','LT','LE','ADD','SUB','MUL','DIV'): s='R%d %s %s'%(a,rk(b),rk(cc))
        else: s='%d %d %d'%(a,b,cc)
        out.append('%3d %-9s %s'%(i,o,s))
    return '\n'.join(out)
