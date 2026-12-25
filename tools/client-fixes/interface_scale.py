"""Builds interface_scale.patch from interface_scale.c for the player's FreeRealms.exe.

    python interface_scale.py CLIENT_EXE CLANG LLD [PATCHED_EXE]

CLANG is any clang that knows 32-bit x86, LLD is `lld` or Rust's `rust-lld`.
Another compiler makes other bytes from the same source, and so another `fixed` hash. The patch here was made with
LLVM-MinGW's clang 23.1.8 (llvm-project 8bd1f7f0) and the rust-lld of Rust 1.100.1 (LLD 23.1.5); keep to these.

The patch holds none of the program: a list of (offset, length, bytes), little-endian 32-bit numbers, where
an offset at the end of the file adds to it. The launcher applies it (launcher/src/interface_size.rs).
"""
import hashlib, pathlib, struct, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).parent
ORIGINAL = '26cc1c522a45e71fb57882da515f65bac45c8c8b8c7e740c0cea81c52a733351'
exe, clang, lld = pathlib.Path(sys.argv[1]).read_bytes(), *sys.argv[2:4]
if hashlib.sha256(exe).hexdigest() != ORIGINAL: sys.exit('not the original FreeRealms.exe')
u32 = lambda data, at: struct.unpack_from('<I', data, at)[0]


def sections(data):
    pe = u32(data, 60)
    count, optional = struct.unpack_from('<H', data, pe + 6)[0], struct.unpack_from('<H', data, pe + 20)[0]
    table = pe + 24 + optional
    return pe, table, [(data[s:s + 8].rstrip(b'\0'), *struct.unpack_from('<4I', data, s + 8)) for s in range(table, table + 40 * count, 40)]


pe, table, old = sections(exe)
base, at = u32(exe, pe + 52), u32(exe, pe + 80)   # our section comes after the last one
with tempfile.TemporaryDirectory() as work:
    out = f'{work}/code.exe'
    subprocess.run([clang, '--target=i686-w64-mingw32', '-c', '-Oz', '-ffreestanding', '-fno-stack-protector', '-fno-ident', '-fno-asynchronous-unwind-tables', '-msse2',
                    '-Wall', '-Werror', '-o', f'{work}/code.o', str(HERE / 'interface_scale.c')], check=True)
    subprocess.run([lld, '-flavor', 'link', '/entry:start', '/subsystem:console', '/nodefaultlib', '/safeseh:no', '/dynamicbase:no', '/fixed', '/Brepro', '/merge:.rdata=.text',
                    '/merge:.data=.text', '/merge:.bss=.text', '/ignore:4078', '/filealign:512', f'/base:{base + at - 0x1000:#x}', f'/out:{out}', f'{work}/code.o'], check=True)
    code = pathlib.Path(out).read_bytes()
code_pe, _, made = sections(code)
by = {name: code[raw:raw + min(size, stored)] for name, size, _, stored, raw in made}
place = {name: address for name, _, address, _, _ in made}
if set(by) - {b'.text', b'.hooks', b'.reloc'} or place[b'.text'] != 0x1000: sys.exit(f'unexpected sections {place}')

edits = {}
code_text = by[b'.text'].ljust(next(size for name, size, *_ in made if name == b'.text'), b'\0')   # with its variables


def file_offset(address):
    for _, size, start, stored, raw in old:
        if start <= address - base < start + stored: return address - base - start + raw
    sys.exit(f'{address:#x} is not in the file')


for i in range(0, len(by[b'.hooks']) // 16 * 16, 16):
    kind, site, was, now = struct.unpack_from('<4I', by[b'.hooks'], i)
    if not kind: continue
    if kind == 1:   # call
        spot = file_offset(site)
        if exe[spot] != 0xE8 or (site + 5 + u32(exe, spot + 1)) & 0xFFFFFFFF != was: sys.exit(f'{site:#x} does not call {was:#x}')
        edits[spot + 1] = struct.pack('<I', (now - site - 5) & 0xFFFFFFFF)
    elif kind == 3: # call of a Windows function
        spot = file_offset(site)
        if exe[spot:spot + 6] != b'\xff\x15' + struct.pack('<I', was): sys.exit(f'{site:#x} does not call [{was:#x}]')
        edits[spot] = b'\xe8' + struct.pack('<I', (now - site - 5) & 0xFFFFFFFF) + b'\x90'
    elif kind == 4: # six bytes of code, known by their first four; the new code does their work too
        spot = file_offset(site)
        if exe[spot:spot + 4] != struct.pack('<I', was): sys.exit(f'{site:#x} is not the code expected')
        edits[spot] = b'\xe8' + struct.pack('<I', (now - site - 5) & 0xFFFFFFFF) + b'\x90'
    elif kind == 5: # four bytes for four others
        spot = file_offset(site)
        if exe[spot:spot + 4] != struct.pack('<I', was): sys.exit(f'{site:#x} is not the code expected')
        edits[spot] = struct.pack('<I', now)
    else:           # pointer in a table of script functions
        want = struct.pack('<I', was)
        name, _, _, stored, raw = next(s for s in old if s[0] == b'.rdata')
        found = [p for p in range(raw, raw + stored, 4) if exe[p:p + 4] == want]
        if len(found) != 1: sys.exit(f'{was:#x} is named {len(found)} times')
        edits[found[0]] = struct.pack('<I', now)

size = -(-len(code_text) // 0x1000) * 0x1000
edits[pe + 6] = struct.pack('<H', len(old) + 1)
edits[pe + 40] = struct.pack('<I', u32(code, code_pe + 40) - 0x1000 + at)
edits[pe + 80] = struct.pack('<I', at + size)
edits[table + 40 * len(old)] = struct.pack('<8s4I12xI', b'.scale', len(code_text), at, size, len(exe), 0xE0000020)
edits[len(exe)] = code_text.ljust(size, b'\0')
patch = b''.join(struct.pack('<2I', spot, len(data)) + data for spot, data in sorted(edits.items()))
(HERE / 'interface_scale.patch').write_bytes(patch)
new = bytearray(exe)
for spot, data in sorted(edits.items()): new[spot:spot + len(data)] = data
if len(sys.argv) > 4: pathlib.Path(sys.argv[4]).write_bytes(new)
print(len(code_text), 'bytes of code,', len(patch), 'bytes of patch, result', hashlib.sha256(new).hexdigest())
