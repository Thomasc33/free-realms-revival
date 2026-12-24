// The interface at a comfortable, sharp size on large screens: code added to the player's FreeRealms.exe.
//
// The 2014 client has an interface scale (Ui.SetScale, 00c1b8c0), but it only ever shrinks, and it only
// applies to the sizes of windows. This completes it. The program itself keeps working in screen pixels;
// the interface scripts see a smaller screen ("logical" pixels). Every number is converted where a script
// hands it to the program or back, and Scaleform gets the scale for movies that lay themselves out, so
// text and shapes are drawn sharp instead of being enlarged.
//
// `python tools/client-fixes/interface_scale.py` compiles this and writes `interface_scale.patch`.
// The program has one fixed base and no relocations, so its functions are called by address.
#include <windows.h>

#define EXE(type, address) (*(__typeof__(type) *)(address))
typedef struct { double number; int type, pad; } Value;   // Lua 5.1 TValue; type 3 is a number
typedef struct { void *a, *b; Value *top, *base; } Lua;
typedef int __cdecl Script(Lua *);
typedef void *__thiscall Move(void *window, int x, int y, int w, int h, int flags);   // GFC; 6 = position only

#define GUI EXE(char *, 0x01be1090)
#define SCALE (*(float *)(GUI + 0xddb4))
#define MOVE ((Move *)0x004072e2)

static void *system_call(const char *library, const char *name) {
    return (void *)EXE(FARPROC (WINAPI *)(HMODULE, LPCSTR), 0x017512e4)(EXE(HMODULE (WINAPI *)(LPCSTR), 0x017512e0)(library), name);
}

/* the size */

// Percent: 0 is automatic, 100 the original size, else that many percent. See launcher/src/interface_size.rs.
static float chosen_scale(int width, int height, int dpi) {
    int (WINAPI *read)(LPCSTR, LPCSTR, int, LPCSTR) = system_call("kernel32.dll", "GetPrivateProfileIntA");
    int percent = read ? read("Interface", "Percent", 0, ".\\InterfaceSize.ini") : 100;
    float scale = percent / 100.0f;
    if (!percent) {
        // The share of the height it has at 1080p, or Windows' own scaling when that is more; never both.
        // Windows used to enlarge the finished picture by that scaling, so this keeps the size and is sharp.
        scale = height / 1080.0f;
        if (dpi / 96.0f > scale) scale = dpi / 96.0f;
    }
    // The original interface needs 1024 x 768.
    if (scale > width / 1024.0f) scale = width / 1024.0f;
    if (scale > height / 768.0f) scale = height / 768.0f;
    return scale > 1 ? scale : 1;
}

static void __cdecl update(void) {
    char *window = EXE(char *, 0x01be11d0);
    RECT r;
    int (WINAPI *dpi)(void) = system_call("user32.dll", "GetDpiForSystem");
    if (!window || !EXE(BOOL (WINAPI *)(HWND, RECT *), 0x017514d0)(*(HWND *)(window + 0x34), &r) || r.bottom <= 0) return;
    float scale = chosen_scale(r.right, r.bottom, dpi ? dpi() : 96);
    if (scale == SCALE) return;
    ((void (__thiscall *)(void *, float))0x00818360)(GUI, scale);   // SetUiScale
    void *scene = ((void *(__cdecl *)(const char *))0x00c1a4d0)("GameScene");
    if (scene) ((void (__thiscall *)(void *))0x0085dd60)(scene);    // sizes every window again
}

/* Scaleform: GViewport.Scale for movies in NoScale mode, set where GFxWrap fills in 1.0 */

__attribute__((naked)) static void render_scale(void) {      // 10005382: [esp+3c] = xmm0
    __asm__("movl 0x1be1090, %eax\n movss 0xddb4(%eax), %xmm0\n movss %xmm0, 0x40(%esp)\n ret");
}
__attribute__((naked)) static void viewport_scale(void) {    // 10002153: [esp+2c] = xmm0, eax and edx are in use
    __asm__("push %eax\n movl 0x1be1090, %eax\n movss 0xddb4(%eax), %xmm0\n movss %xmm0, 0x34(%esp)\n pop %eax\n ret");
}
static void (*const render_scale_at)(void) = render_scale, (*const viewport_scale_at)(void) = viewport_scale;

static void redirect(char *at, unsigned char disp, const void *pointer) {
    static const unsigned char store[5] = { 0xf3, 0x0f, 0x11, 0x44, 0x24 };
    DWORD old;
    for (int i = 0; i < 5; i++) if ((unsigned char)at[i] != store[i]) return;
    if ((unsigned char)at[5] != disp) return;
    BOOL (WINAPI *protect)(void *, SIZE_T, DWORD, DWORD *) = EXE(void *, 0x017513bc);
    if (!protect(at, 6, PAGE_EXECUTE_READWRITE, &old)) return;
    at[0] = (char)0xff; at[1] = 0x15; *(const void **)(at + 2) = pointer;   // call [pointer]
    protect(at, 6, old, &old);
}

/* places in the program that come here */

static void __thiscall init(void *gui, float one) {          // 008a684d, was SetUiScale(1)
    ((void (__thiscall *)(void *, float))0x00818360)(gui, one);
    char *gfx = (char *)EXE(HMODULE (WINAPI *)(LPCSTR), 0x017512d8)("GFxWrap.dll");
    if (gfx) {
        redirect(gfx + 0x5382, 0x3c, &render_scale_at);
        redirect(gfx + 0x2153, 0x2c, &viewport_scale_at);
    }
    update();
}
__attribute__((naked)) static void resized(void) {           // 00917226, before the scripts' HUD:onResize
    __asm__("pushal\n call %P0\n popal\n movl $0x9797a0, %%eax\n jmp *%%eax" :: "i"(update));
}
static void *__thiscall set_x(void *window, int x, int y, int w, int h, int flags) { return MOVE(window, (int)(x * SCALE), y, w, h, flags); }
static void *__thiscall set_y(void *window, int x, int y, int w, int h, int flags) { return MOVE(window, x, (int)(y * SCALE), w, h, flags); }

static void times(Lua *lua, int count, float by) {
    for (int i = 1; i <= count && lua->top - i >= lua->base; i++) {
        Value *v = lua->top - i;
        if (v->type == 3) v->number *= by;
    }
}
// -1, -1 is "not on the screen".
#define TO_SCRIPT(name, address) static int __cdecl name(Lua *lua) { int n = ((Script *)address)(lua); if (n == 2 && lua->top[-1].number != -1) times(lua, 2, 1 / SCALE); return n; }
#define FROM_SCRIPT(name, address, count) static int __cdecl name(Lua *lua) { times(lua, count, SCALE); return ((Script *)address)(lua); }
TO_SCRIPT(window_get_position, 0x00c29050)
TO_SCRIPT(window_get_size, 0x00c290f0)
TO_SCRIPT(window_get_canvas, 0x00c29170)
TO_SCRIPT(ui_get_mouse, 0x00c1ada0)
TO_SCRIPT(ui_get_player, 0x00c1aef0)
TO_SCRIPT(ui_get_clicked, 0x00c14e70)
TO_SCRIPT(edit_get_size, 0x00c27df0)
FROM_SCRIPT(window_set_position, 0x00c28a50, 2)
FROM_SCRIPT(window_set_size, 0x00c28bd0, 2)                  // SetSizeScaled: takes pixels, remembers the logical size
FROM_SCRIPT(ui_dialog_camera, 0x00c17750, 2)
FROM_SCRIPT(ui_camera, 0x00c17860, 2)
FROM_SCRIPT(ui_market_camera, 0x00c177e0, 2)
FROM_SCRIPT(edit_set_size, 0x00c27870, 2)
FROM_SCRIPT(edit_set_placement, 0x00c27e80, 4)

/* before anything else: real pixels instead of an enlarged picture where Windows scales the desktop */

static void entry(void) {
    BOOL (WINAPI *aware)(void) = system_call("user32.dll", "SetProcessDPIAware");
    if (aware) aware();
}
__attribute__((naked, used)) void start(void) { __asm__("call %P0\n movl $0x00d83687, %%eax\n jmp *%%eax" :: "i"(entry)); }

/* read by interface_scale.py: where, what is there now (to be sure), and what comes there;
   0 is the one place in the script function tables that names it */

enum { CALL = 1, POINTER = 2 };
__attribute__((used, section(".hooks"))) static const struct { int kind, at, was; const void *now; } hooks[] = {
    { CALL, 0x008a684d, 0x00818360, init },
    { CALL, 0x00917226, 0x009797a0, resized },
    { CALL, 0x0082058c, 0x004072e2, set_x },
    { CALL, 0x008205dc, 0x004072e2, set_y },
    { POINTER, 0, 0x00c29050, window_get_position },
    { POINTER, 0, 0x00c290f0, window_get_size },
    { POINTER, 0, 0x00c29170, window_get_canvas },
    { POINTER, 0, 0x00c28a50, window_set_position },
    { POINTER, 0, 0x00c28b20, window_set_size },
    { POINTER, 0, 0x00c28bd0, window_set_size },
    { POINTER, 0, 0x00c1ada0, ui_get_mouse },
    { POINTER, 0, 0x00c1aef0, ui_get_player },
    { POINTER, 0, 0x00c14e70, ui_get_clicked },
    { POINTER, 0, 0x00c17750, ui_dialog_camera },
    { POINTER, 0, 0x00c17860, ui_camera },
    { POINTER, 0, 0x00c177e0, ui_market_camera },
    { POINTER, 0, 0x00c27df0, edit_get_size },
    { POINTER, 0, 0x00c27870, edit_set_size },
    { POINTER, 0, 0x00c27e80, edit_set_placement },
};
