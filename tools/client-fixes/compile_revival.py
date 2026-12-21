"""Developers only: compile revival.lua into revival.luac for the 32-bit game. Needs lupa (pip install lupa).

  python compile_revival.py
"""
import os, struct
import lupa.lua51 as lua51, luabc, patch
here = os.path.dirname(os.path.abspath(__file__))

class Wide(luabc.Reader):  # this PC's Lua writes 8-byte string lengths; the game's are 4
    def st(s):
        n = struct.unpack_from('<Q', s.b, s.p)[0]; s.p += 8
        if n == 0: return None
        s.p += n; return s.b[s.p - n:s.p - 1].decode('latin1')

lua = lua51.LuaRuntime(encoding='latin1')
lua.globals().src = open(os.path.join(here, 'revival.lua'), encoding='ascii').read()
data = lua.eval('(function() return string.dump(assert(loadstring(src, "=revival.lua"))) end)()').encode('latin1')
f = (Wide if data[8] == 8 else luabc.Reader)(data).fn()
assert f.nup == 0
out = bytes.fromhex('1b4c75615100010404040800') + patch.emit(None, f)
open(os.path.join(here, 'revival.luac'), 'wb').write(out); print('revival.luac', len(out), 'bytes')
