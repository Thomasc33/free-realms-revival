"""Free Realms Revival client fixes: free Station Cash, a working shop sort menu and a chat fix.

The launcher applies these itself (launcher/src/client_fixes.rs). This is the reference it is tested
against: it only writes copies, never the installed game.

  python patch.py build IN OUT           patched copy of UI/ScriptsBase.bin
  python patch.py text LOCALE_IN OUT     patched copies of en_us_data.dat and .dir, folder to folder

After changing the fixes: run compile_revival.py if revival.lua changed, put the SHA-256 that build prints
into SCRIPTS.fixed in client_fixes.rs, and move the old hash to its `previous` list.
"""
import hashlib, os, struct, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import luabc

ORIGINAL = 'd301f2c4206db9c2a5714d79b703914763383edd5918dd2087fcb6e1c661956d'
COMMAND = 'realm sc 5000'
HERE = os.path.dirname(os.path.abspath(__file__))
OLD_TEXT = b'\tBuy Station Cash with real world money'
NEW_TEXT = b'\tStation Cash is free here! Press Add Station Cash to get 5,000 more.'
BLOCKED = {'goToPayPal', 'goToSMS', 'addCreditCard', 'EditCard', 'previewSCWithExistingCard',
           'buySCWithExistingCard', 'purchaseMembershipWithCard', 'purchaseMembershipPreviewWithCC',
           'addFundsChinaEnv', 'SubmitNewCard', 'PreviewSCWithExistingCard', 'BuySCWithExistingCard',
           'PreveiwMembershipWithCard', 'PurchaseMembershipWithCard', 'PayWithCreditCard'}
OP = {n: i for i, n in enumerate(luabc.OPS)}

def abc(o, a, b=0, c=0): return OP[o] | a << 6 | c << 14 | b << 23
def abx(o, a, bx): return OP[o] | a << 6 | bx << 14
def jmp(at, to): return OP['JMP'] | (to - at - 1 + 131071) << 14

def k(f, v):
    for i, x in enumerate(f.k):
        if type(x) is type(v) and x == v: return i
    f.k.append(v); assert len(f.k) <= 256; return len(f.k) - 1

def give(f, r):
    return [abx('GETGLOBAL', r, k(f, 'Ui')), abc('GETTABLE', r, r, 256 + k(f, 'ProcessChatCommand')),
            abx('LOADK', r + 1, k(f, COMMAND)), abc('CALL', r, 2, 1)]

def patch_tracking(f):
    """Add funds -> free cash, then close the shop. Card pages -> just close the shop."""
    assert f.np == 3 and f.maxs >= 6
    dis = luabc.dis(f).split('\n'); n = len(f.code)
    g = give(f, 3); mh = k(f, 'MarketplaceHandler')
    close = [abx('GETGLOBAL', 3, mh), abc('SETTABLE', 3, 256 + k(f, 'isPrintScreenLocked'), 256 + k(f, False)),
             abx('GETGLOBAL', 3, mh), abc('SELF', 3, 3, 256 + k(f, 'Hide')), abc('CALL', 3, 2, 1), abc('RETURN', 0, 1)]
    for name, to in (('OnFundWalletScreenOpen', n), ('OnAddCreditCardScreenOpen', n + len(g)),
                     ('OnUpdateCreditCardScreenOpen', n + len(g))):
        hit = [i for i, l in enumerate(dis) if 'GETTABLE' in l and repr(name) in l]; assert len(hit) == 1, name
        f.code[hit[0] - 1] = jmp(hit[0] - 1, to)
    f.code += g + close

def patch_show(f):
    """The separate card window never opens; asking for it gives free cash."""
    new = give(f, 2) + [abc('RETURN', 0, 1)]
    assert f.np == 2 and f.maxs >= 4
    f.code[:len(new)] = new

def block(f):
    """Rename the event each card branch waits for, so it can never match."""
    hits = []
    for i, c in enumerate(f.code):
        o, a, b, cc, _ = luabc.dec(c)
        if o != 'EQ': continue
        for side in (b, cc):
            if side >= 256 and f.k[side - 256] in BLOCKED:
                word = f.k[side - 256]; hits.append(word); j = k(f, 'disabled:' + word)
                f.code[i] = abc('EQ', a, 256 + j if side == b else b, 256 + j if side == cc else cc)
    return hits

def emit(raw, f, size='<I'):
    def s(v): return struct.pack(size, 0) if v is None else struct.pack(size, len(v) + 1) + v.encode('latin1') + b'\0'
    out = s(f.src) + struct.pack('<IIBBBB', f.line, f.last, f.nup, f.np, f.va, f.maxs)
    out += struct.pack('<I', len(f.code)) + struct.pack('<%dI' % len(f.code), *f.code) + struct.pack('<I', len(f.k))
    for v in f.k:
        if v is None: out += b'\0'
        elif isinstance(v, bool): out += bytes((1, v))
        elif isinstance(v, float): out += b'\3' + struct.pack('<d', v)
        else: out += b'\4' + s(v)
    out += struct.pack('<I', len(f.kids)) + b''.join(emit(raw, x, size) for x in f.kids)
    lines = f.lines + f.lines[-1:] * (len(f.code) - len(f.lines)) if f.lines else []  # one per instruction
    out += struct.pack('<%dI' % (len(lines) + 1), len(lines), *lines) + struct.pack('<I', len(f.locs))
    out += b''.join(s(n) + struct.pack('<II', a, z) for n, a, z in f.locs)
    return out + struct.pack('<I', len(f.ups)) + b''.join(map(s, f.ups))

def fix_chat(f):
    """Messages that arrive before the chat window opens were queued without their text."""
    o, a, _, _, bx = luabc.dec(f.code[7]); assert (o, f.k[bx]) == ('GETGLOBAL', 'htmlSafe')
    f.code[7] = abc('MOVE', a, 3)

def add_revival(root):
    _, kid = luabc.load(os.path.join(HERE, 'revival.luac'))
    end = root.code[-1]; assert luabc.dec(end)[0] == 'RETURN'
    root.kids.append(kid); root.maxs = max(root.maxs, 2)
    root.code[-1:] = [abx('CLOSURE', 0, len(root.kids) - 1), abc('CALL', 0, 1, 1), end]

def shop_text(dat, dir):
    """Swap the shop's credit card line for one of the same length, so only the index's checksum changes."""
    at = dat.index(OLD_TEXT); line = dat[at:dat.index(b'\r\n', at)]
    new = dat[:at] + NEW_TEXT.ljust(len(line)) + dat[at + len(line):]; assert len(new) == len(dat)
    md5 = lambda b: hashlib.md5(b).hexdigest().upper().encode()
    assert dir.count(md5(dat)) == 1
    return new, dir.replace(md5(dat), md5(new))

def build(src):
    raw = open(src, 'rb').read()
    if hashlib.sha256(raw).hexdigest() != ORIGINAL: raise SystemExit('This game file is a different version (or already patched). Nothing changed.')
    _, root = luabc.load(src)
    assert raw[:12] + emit(raw, root) == raw, 'round trip failed'
    d = {x.path: x for x in luabc.walk(root)}
    for m in ('0.83', '0.175'): patch_tracking(d[m + '.10'])
    patch_show(d['0.213.0'])
    log = {p: block(d[p]) for p in ('0.83.173', '0.175.173', '0.213.36', '0.81.15')}
    fix_chat(d['0.41.9']); add_revival(root)
    return raw[:12] + emit(raw, root), log

if __name__ == '__main__':
    what, src, out = sys.argv[1:] if len(sys.argv) == 4 else (None,) * 3
    if what == 'build':
        data, log = build(src); open(out, 'wb').write(data); print(log, hashlib.sha256(data).hexdigest())
    elif what == 'text':
        names = 'en_us_data.dat', 'en_us_data.dir'
        for name, data in zip(names, shop_text(*(open(os.path.join(src, n), 'rb').read() for n in names))):
            open(os.path.join(out, name), 'wb').write(data)
    else: raise SystemExit(__doc__)
