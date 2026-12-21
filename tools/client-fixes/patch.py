"""Free Station Cash patch for the local game client's interface scripts (UI/ScriptsBase.bin).

  python patch.py build IN OUT   write a patched copy
  python patch.py install        patch the installed game (keeps a backup)
  python patch.py undo           put the original file back
"""
import hashlib, os, shutil, struct, subprocess, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import luabc

ORIGINAL = 'd301f2c4206db9c2a5714d79b703914763383edd5918dd2087fcb6e1c661956d'
COMMAND = 'realm sc 5000'
GAME = os.path.join(os.environ.get('LOCALAPPDATA', ''), 'FreeRealmsExpanded', 'client', 'UI', 'ScriptsBase.bin')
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

def build(src):
    raw = open(src, 'rb').read()
    if hashlib.sha256(raw).hexdigest() != ORIGINAL: raise SystemExit('This game file is a different version (or already patched). Nothing changed.')
    _, root = luabc.load(src)
    assert raw[:12] + emit(raw, root) == raw, 'round trip failed'
    d = {x.path: x for x in luabc.walk(root)}
    for m in ('0.83', '0.175'): patch_tracking(d[m + '.10'])
    patch_show(d['0.213.0'])
    log = {p: block(d[p]) for p in ('0.83.173', '0.175.173', '0.213.36', '0.81.15')}
    return raw[:12] + emit(raw, root), log

def running(): return b'FreeRealms.exe' in subprocess.run(['tasklist'], capture_output=True).stdout

if __name__ == '__main__':
    what = sys.argv[1] if len(sys.argv) > 1 else 'install'
    if what == 'build':
        data, log = build(sys.argv[2]); open(sys.argv[3], 'wb').write(data); print(log)
    else:
        if running(): raise SystemExit('Close the game first, then run this again.')
        backup = GAME + '.original'
        if what == 'undo': shutil.copyfile(backup, GAME); print('Original file restored.')
        else:
            data, _ = build(GAME); shutil.copyfile(GAME, backup)
            open(GAME + '.new', 'wb').write(data); os.replace(GAME + '.new', GAME); print('Free Station Cash patch installed.')
