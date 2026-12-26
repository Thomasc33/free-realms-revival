// The interface at a comfortable, sharp size on large screens: code added to the player's FreeRealms.exe.
//
// The 2014 client has an interface scale (Ui.SetScale, 00c1b8c0), but it only ever shrinks, and it only
// applies to the sizes of windows. This completes it. The program itself keeps working in screen pixels;
// the interface scripts see a smaller screen ("logical" pixels). Every number is converted where a script
// hands it to the program or back, and Scaleform gets the scale for movies that lay themselves out, so
// text and shapes are drawn sharp instead of being enlarged.
//
// `python tools/client-fixes/interface_scale.py` compiles this and writes `interface_scale.patch`.
// The program has one fixed base and no relocations, so its functions are called by address, and Windows'
// through its own import table. No header is needed, so any clang builds it, on any system.
#define WINAPI __attribute__((stdcall))
typedef unsigned int DWORD;
typedef const char *LPCSTR;
typedef void *HANDLE;
typedef struct { int left, top, right, bottom; } RECT;

#define EXE(type, address) (*(__typeof__(type) *)(address))
typedef struct { double number; int type, pad; } Value;   // Lua 5.1 TValue; type 3 is a number
typedef struct { void *a, *b; Value *top, *base; } Lua;
typedef int __cdecl Script(Lua *);
typedef void *__thiscall Move(void *window, int x, int y, int w, int h, int flags);   // GFC; 6 = position only

#define GUI EXE(char *, 0x01be1090)
#define SCALE (*(float *)(GUI + 0xddb4))
#define MOVE ((Move *)0x004072e2)

static void *system_call(const char *library, const char *name) {
    return EXE(void *(WINAPI *)(HANDLE, LPCSTR), 0x017512e4)(EXE(HANDLE (WINAPI *)(LPCSTR), 0x017512e0)(library), name);
}

/* the size */

// Percent: 0 is automatic, 100 the original size, else that many percent. See launcher/src/interface_size.rs.
static int chosen_percent(void) {
    int (WINAPI *read)(LPCSTR, LPCSTR, int, LPCSTR) = system_call("kernel32.dll", "GetPrivateProfileIntA");
    return read ? read("Interface", "Percent", 0, ".\\InterfaceSize.ini") : 100;
}

static float chosen_scale(int width, int height, int dpi) {
    int percent = chosen_percent();
    float scale = percent / 100.0f;
    if (!percent) {
        // The share of the height it has at 1080p, or Windows' own scaling when that is more; never both.
        // Windows used to enlarge the finished picture by that scaling, so this keeps the size and is sharp.
        scale = height / 1080.0f;
        if (dpi / 96.0f > scale) scale = dpi / 96.0f;
        if (scale < 1.15f) scale = 1;   // 1920 x 1200 stays as it was too
    }
    // The biggest original windows (the shop) need 1280 x 800.
    if (scale > width / 1280.0f) scale = width / 1280.0f;
    if (scale > height / 800.0f) scale = height / 800.0f;
    return scale > 1 ? scale : 1;
}

static int device_caps(int what) {
    HANDLE (WINAPI *screen)(HANDLE) = system_call("user32.dll", "GetDC");
    int (WINAPI *release)(HANDLE, HANDLE) = system_call("user32.dll", "ReleaseDC");
    HANDLE dc = screen && release ? screen(0) : 0;
    if (!dc) return 0;
    int value = EXE(int (WINAPI *)(HANDLE, int), 0x01751060)(dc, what);
    release(0, dc);
    return value;
}

// Nothing changes on a screen of up to 1080 lines: Windows then still enlarges the picture as it always did.
static int real_pixels;
static void entry(void) {
    if (device_caps(117) <= 1080) return;   // DESKTOPVERTRES: the real lines
    int (WINAPI *set)(void) = system_call("user32.dll", "SetProcessDPIAware");
    int (WINAPI *aware)(void) = system_call("user32.dll", "IsProcessDPIAware");
    if (!set || !aware) return;
    set();                                  // the player's own compatibility setting may have done it before
    real_pixels = aware();
}

static int desktop_dpi(void) {
    if (!real_pixels) return 96;
    int (WINAPI *dpi)(void) = system_call("user32.dll", "GetDpiForSystem");
    int value = dpi ? dpi() : device_caps(88);   // LOGPIXELSX, for Windows before 10 version 1607
    return value > 0 ? value : 96;
}

// The window's size in UserOptions.ini stays in the desktop's units, as before; the window itself is in real pixels now.
static int __thiscall read_size(void *options, const char *section, const char *key, int missing, int a, int b, int c) {
    return ((int (__thiscall *)(void *, const char *, const char *, int, int, int, int))0x00910880)(options, section, key, missing, a, b, c) * desktop_dpi() / 96;
}
static void __thiscall write_size(void *options, const char *section, const char *key, int value, int a, int b) {
    ((void (__thiscall *)(void *, const char *, const char *, int, int, int))0x009109c0)(options, section, key, value * 96 / desktop_dpi(), a, b);
}

static void update(int width, int height) {
    if (width <= 0 || height <= 0) return;
    float scale = chosen_scale(width, height, desktop_dpi());
    if (scale == SCALE) return;
    ((void (__thiscall *)(void *, float))0x00818360)(GUI, scale);   // SetUiScale
    // It tells the scripts too. Theirs is a smaller screen already, so for them the scale is 1 (the Esc menu multiplies by it).
    ((void (__thiscall *)(void *, const char *, float))0x00976490)(GUI, "UiScale", 1);
    void *scene = ((void *(__cdecl *)(const char *))0x00c1a4d0)("GameScene");
    if (scene) ((void (__thiscall *)(void *))0x0085dd60)(scene);    // sizes every window again
}

/* Scaleform: GViewport.Scale, set where GFxWrap fills in 1.0. It counts only for movies in NoScale mode (some turn it
   on themselves, like the adventure journal): they show Scale times the window's pixels (GFxWrap 1010c798), so it is
   one over the interface's scale, which the program keeps beside it. The other movies fill their window anyway. */

__attribute__((naked)) static void render_scale(void) {      // 10005382: [esp+3c] = xmm0
    __asm__("movl 0x1be1090, %eax\n movss 0xddb8(%eax), %xmm0\n movss %xmm0, 0x40(%esp)\n ret");
}
__attribute__((naked)) static void viewport_scale(void) {    // 10002153: [esp+2c] = xmm0, eax and edx are in use
    __asm__("push %eax\n movl 0x1be1090, %eax\n movss 0xddb8(%eax), %xmm0\n movss %xmm0, 0x34(%esp)\n pop %eax\n ret");
}
static void (*const render_scale_at)(void) = render_scale, (*const viewport_scale_at)(void) = viewport_scale;

static void redirect(char *at, unsigned char disp, const void *pointer) {
    static const unsigned char store[5] = { 0xf3, 0x0f, 0x11, 0x44, 0x24 };
    DWORD old;
    for (int i = 0; i < 5; i++) if ((unsigned char)at[i] != store[i]) return;
    if ((unsigned char)at[5] != disp) return;
    int (WINAPI *protect)(void *, DWORD, DWORD, DWORD *) = EXE(void *, 0x017513bc);
    if (!protect(at, 6, 0x40, &old)) return;
    at[0] = (char)0xff; at[1] = 0x15; *(const void **)(at + 2) = pointer;   // call [pointer]
    protect(at, 6, old, &old);
}

/* the view on very wide windows */

// Ordinary play asks for a fixed angle from side to side, and the program takes the height from the window's shape: the
// wider the window, the lower the picture. Beyond 16:9 the height stays that of 16:9 and the sides grow. Nothing else has to
// know: drawing, culling, clicks and name plates all go by the view made here. 0x244 and 0x248 are its size.
// The near plane, 0.5 away, widens with the view. The camera keeps off walls with balls 0.05 thick, 0.3 to its left and right:
// the plane reaches 0.32 to each side at 16:9 but 0.64 at 32:9, through the wall. So it comes nearer as the view widens.
static void __thiscall wide_view(char *view, float degrees) {     // 00b01315, 00a6f285, 00aed785
    int width = *(int *)(view + 0x244), height = *(int *)(view + 0x248);
    float *near_plane = (float *)0x01b2efd0, usual = *near_plane;
    if (height > 0 && width * 9 > height * 16) {
        const float half = 0.008726646f, whole = 114.59156f;      // degrees to half the angle in radians, and back
        float wider = width * 9 / (height * 16.0f);
        __asm__("fmuls %1\n fptan\n fmulp\n fmuls %2\n fld1\n fpatan\n fmuls %3"
                : "+t"(degrees) : "m"(half), "m"(wider), "m"(whole) : "st(1)", "st(2)");
        *near_plane = usual / wider;
    }
    ((void (__thiscall *)(char *, float))0x007935a0)(view, degrees);
    *near_plane = usual;                                          // the other views read it too
}

/* back from being minimised */

// The program follows its window by itself: seeing it back, it marks it as before and asks Windows to restore it. When a click on
// the taskbar asked, that is how it comes back. But another program or Windows itself can have brought it back already. A maximised
// window was then restored a second time, to its small size, while the program still took it for maximised and kept the large
// picture, squeezed. Now a window that is back is left alone, and marked as what it is: 0xc8 is 0 usual, 2 maximised, 3 full screen.
__attribute__((naked)) static void window_back(void) {       // 0044d5ce: edi = window; ecx, esi = place, still needed
    __asm__("movl %edx, 0xcc(%edi)\n cmpl $3, 0xc8(%edi)\n je 1f\n"
            "pushl %ecx\n pushl 0x34(%edi)\n calll *0x175151c\n popl %ecx\n testl %eax, %eax\n jne 1f\n"     // IsIconic
            "movb $0, 0xd4(%edi)\n pushl $-16\n pushl 0x34(%edi)\n calll *0x17514cc\n"                       // GetWindowLong, the style
            "shrl $23, %eax\n andl $2, %eax\n movl %eax, 0xc8(%edi)\n"                                        // WS_MAXIMIZE, 1 << 24
            "movl $0x44d787, (%esp)\n 1: ret");             // to the end of the function: done
}

/* a window that got another size without the program knowing */

// The program makes its picture anew only when it changes the size itself. Dragging the frame, Win+arrow, or a system that gives less
// than was asked for (a Mac's menu bar) left the old picture squeezed or stretched into the window. Once the new size has been still
// for a moment (REST), the program makes its picture anew at that size, by its own way for a chosen size, and the window stays put.
#define REST 400        // milliseconds (R)
static int rest[2], tried[2], resting, follow;      // the size being watched, the last one asked for
static DWORD rest_since;
typedef char *Client;   // 0x44 window, 0x48 parent, 0xe8 view, 0x6d8 options, 0x872 "a size was chosen"
#define WINDOW(client) (*(HANDLE *)((client) + 0x44))
#define CLIENT_RECT EXE(int (WINAPI *)(HANDLE, RECT *), 0x017514d0)

static int window_size(Client client, int *size) {       // 0: not a window whose picture follows it
    RECT r;
    if (!WINDOW(client) || *(HANDLE *)(client + 0x48) || EXE(int (WINAPI *)(HANDLE), 0x0175151c)(WINDOW(client))    // IsIconic
        || !CLIENT_RECT(WINDOW(client), &r) || r.right < 320 || r.bottom < 240) return 0;
    size[0] = r.right, size[1] = r.bottom;
    return 1;
}
// Leaving the game took the keyboard from the card table for good: Enter then opened the town's chat behind it.
static void *card_control(void);
static char table_had, away;
static DWORD seen_at, back_since;
static void card_keyboard(Client client) {
    DWORD now = EXE(DWORD (WINAPI *)(void), 0x01751388)(), since = now - seen_at;
    char *table = card_control(), *focus = table ? *(char **)(*(char **)(table + 0x44) + 0x170) : 0;
    seen_at = now;
    // Wine calls a minimised window the one in front; there the empty focus tells, or that no picture was drawn for a while.
    if (EXE(HANDLE (WINAPI *)(void), 0x017514e4)() != WINDOW(client) || (table && !focus)) { away = 1; return; }
    if (away || since > 250) away = 0, back_since = now;
    if (table && table_had && focus != table && now - back_since < REST) ((char (__thiscall *)(void *, int))0x00406607)(table, 0);    // SetFocus
    else table_had = table && focus == table;
}
static void __cdecl each_frame(Client client, char *asked) {
    card_keyboard(client);
    if (*asked) { resting = 0; return; }
    follow = 0;
    char *view = *(char **)(client + 0xe8);
    int size[2];
    if (!view || view[0x258] || !window_size(client, size)) { resting = 0; return; }      // 0x258: full screen
    if (size[0] == *(int *)(view + 0x244) && size[1] == *(int *)(view + 0x248)) { resting = tried[0] = 0; return; }
    if (size[0] == tried[0] && size[1] == tried[1]) return;                                // refused once: not again and again
    DWORD now = EXE(DWORD (WINAPI *)(void), 0x01751388)();
    if (!resting || size[0] != rest[0] || size[1] != rest[1] || EXE(short (WINAPI *)(int), 0x01751570)(1) < 0) {    // the mouse still drags
        rest[0] = size[0], rest[1] = size[1], rest_since = now, resting = 1;
        return;
    }
    // Making the picture anew brings the window to the front, so one behind another waits.
    if (now - rest_since < REST || EXE(HANDLE (WINAPI *)(void), 0x017514e4)() != WINDOW(client)) return;
    resting = 0, tried[0] = size[0], tried[1] = size[1];
    follow = client[0x872] = *asked = 1;
    if (EXE(DWORD (WINAPI *)(HANDLE, int), 0x017514cc)(WINDOW(client), -16) & 0x01000000) return;       // maximised: not a size to come back to
    void *options = *(void **)(client + 0x6d8);
    write_size(options, (const char *)0x01802cf8, (const char *)0x0180513c, size[0], -1, -1);
    write_size(options, (const char *)0x01802cf8, (const char *)0x0180512c, size[1], -1, -1);
}
__attribute__((naked)) static void frame(void) {             // 0090ca48: esi = the client; [esp+4] = is a new picture wanted?
    __asm__("pushl %%ecx\n leal 8(%%esp), %%eax\n pushl %%eax\n pushl %%esi\n call %P0\n addl $8, %%esp\n popl %%ecx\n movl $0x822e20, %%eax\n jmp *%%eax" :: "i"(each_frame));
}
// The sizes for the new picture, 009170d5 and 0091717a: full screen, two styles, x, y, the picture's width and height, two more, ...
static void __thiscall picture_size(Client client, char *full, void *b, void *c, void *d, void *e, int *w, int *h, void *i, void *j, void *k, void *l, void *m) {
    int size[2];
    ((void (__thiscall *)(Client, char *, void *, void *, void *, void *, int *, int *, void *, void *, void *, void *, void *))0x00915b80)(client, full, b, c, d, e, w, h, i, j, k, l, m);
    if (follow && !*full && window_size(client, size)) *w = size[0], *h = size[1];
}
static int WINAPI place_window(HANDLE window, HANDLE after, int x, int y, int w, int h, DWORD flags) {      // 009172b4
    return follow || EXE(int (WINAPI *)(HANDLE, HANDLE, int, int, int, int, DWORD), 0x017514a0)(window, after, x, y, w, h, flags);
}

/* places in the program that come here */

static void __thiscall init(void *gui, float one) {          // 008a684d, was SetUiScale(1)
    ((void (__thiscall *)(void *, float))0x00818360)(gui, one);
    char *gfx = (char *)EXE(HANDLE (WINAPI *)(LPCSTR), 0x017512d8)("GFxWrap.dll");
    if (gfx) {
        redirect(gfx + 0x5382, 0x3c, &render_scale_at);
        redirect(gfx + 0x2153, 0x2c, &viewport_scale_at);
    }
    char *window = EXE(char *, 0x01be11d0);
    RECT r;
    if (window && EXE(int (WINAPI *)(HANDLE, RECT *), 0x017514d0)(*(HANDLE *)(window + 0x34), &r)) update(r.right, r.bottom);
}
// By the picture's size, not by the window's: coming from full screen, or back from maximised to a window that had been dragged to
// another size, the program gives the window its size only after this.
static void card_follow(int width, int height);
static void __cdecl new_size(char *view) {
    int width = *(int *)(view + 0x244), height = *(int *)(view + 0x248);
    update(width, height);
    card_follow(width, height);
    away = 1;           // the scripts give the keyboard to another window now
}
__attribute__((naked)) static void resized(void) {           // 00917226, after the device's reset, before the scripts' HUD:onResize; esi = the client
    __asm__("pushal\n pushl 0xe8(%%esi)\n call %P0\n popl %%eax\n popal\n movl $0x9797a0, %%eax\n jmp *%%eax" :: "i"(new_size));
}
static void *__thiscall set_x(void *window, int x, int y, int w, int h, int flags) { return MOVE(window, (int)(x * SCALE), y, w, h, flags); }
static void *__thiscall set_y(void *window, int x, int y, int w, int h, int flags) { return MOVE(window, x, (int)(y * SCALE), w, h, flags); }

static void times(Lua *lua, int count, float by) {
    for (int i = 1; i <= count && lua->top - i >= lua->base; i++) {
        Value *v = lua->top - i;
        // A text that is a number counts as one: the talking camera is given its place as texts.
        if (v->type == 4 && ((int (__cdecl *)(Lua *, int))0x00e3a5f0)(lua, -i)) {
            v->number = ((double (__cdecl *)(Lua *, int))0x00e3a770)(lua, -i);
            v->type = 3;
        }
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

// A window's X, Y, Width and Height by name come back in screen pixels. Every window that slides or grows starts there.
static int __cdecl window_get_property(Lua *lua) {
    int which = 0;
    if (lua->top - lua->base == 2 && lua->base[1].type == 4)
        which = ((int (__cdecl *)(const char *))0x00820460)(((const char *(__cdecl *)(Lua *, int, int))0x00e39c30)(lua, 2, 0));
    int n = ((Script *)0x00c29380)(lua);
    if (n == 1 && which >= 1 && which <= 4) times(lua, 1, 1 / SCALE);
    return n;
}

// Where a person was clicked in the world: the round menu's script gets this without asking for it.
static char __thiscall popup_place(void *gui, const char *name, int *at) {
    char found = ((char (__thiscall *)(void *, const char *, int *))0x00976630)(gui, name, at);
    if (found) *at = (int)(*at / SCALE);
    return found;
}

// The arrows at the edge of the soccer field: their script gets a share of the screen, less the room for an arrow of 80
// logical pixels, so the size that this room is taken from has to be the scripts' one.
static int __thiscall arrow_width(void *view) { return (int)(((int (__thiscall *)(void *))0x00790d00)(view) / SCALE); }
static int __thiscall arrow_height(void *view) { return (int)(((int (__thiscall *)(void *))0x00790d10)(view) / SCALE); }

// How large a text came out: lines, height, width. The chat bubbles are made to fit it.
static int __cdecl edit_get_info(Lua *lua) { int n = ((Script *)0x00c277f0)(lua); if (n == 3) times(lua, 2, 1 / SCALE); return n; }

/* the interface's own fonts (chat bubbles): made for more dots per inch, so the letters are drawn larger, not enlarged */

static void __cdecl font_dpi(int *dpi, int vertical) {
    float scale = GUI && SCALE > 1 ? SCALE : 1;
    dpi[0] = (int)(dpi[0] * scale + 0.5f), dpi[1] = (int)(vertical * scale + 0.5f);
}
__attribute__((naked)) static void font_made(void) {         // 00454a5f: [ebp-60] and [ebp-5c] = esi are the font's dpi
    __asm__("movl %%ecx, -0x58(%%ebp)\n pushal\n leal -0x60(%%ebp), %%eax\n pushl %%esi\n pushl %%eax\n call %P0\n addl $8, %%esp\n popal\n ret" :: "i"(font_dpi));
}

/* the mouse pointers: 38 files of 32 x 32, kept by the program in a list by number */

static struct { HANDLE drawn, big; float scale; } pointers[64];
static HANDLE pointer(HANDLE drawn) {
    HANDLE (WINAPI *copy)(HANDLE, DWORD, int, int, DWORD) = system_call("user32.dll", "CopyImage");
    float scale = SCALE;
    if (!copy || scale <= 1) return drawn;
    for (int i = 0; i < 64; i++) {
        if (pointers[i].drawn == drawn && pointers[i].scale == scale) return pointers[i].big;
        if (pointers[i].drawn && pointers[i].drawn != drawn) continue;
        HANDLE big = copy(drawn, 2, (int)(32 * scale), (int)(32 * scale), 0);   // IMAGE_CURSOR, the hot spot moves along
        if (!big) return drawn;
        // The one before may still be on the screen. It is left alone: a few hundred bytes at each new size.
        pointers[i].drawn = drawn, pointers[i].big = big, pointers[i].scale = scale;
        return big;
    }
    return drawn;
}
static HANDLE WINAPI set_pointer(HANDLE drawn) { return EXE(HANDLE (WINAPI *)(HANDLE), 0x01751564)(pointer(drawn)); }
static void __thiscall window_pointer(void *window, HANDLE drawn) { ((void (__thiscall *)(void *, HANDLE))0x008bab00)(window, pointer(drawn)); }

/* the trading card game: a Qt program inside this one. It paints its windows in main memory, each picture goes into a texture
   as large as its main window, and the texture is copied onto the whole screen, point by point. Here that main window gets the
   scripts' smaller screen, the graphics card enlarges the picture, and the mouse is converted on its way in. */

// The card game shows nothing at all in a window 4,112 wide, also in the original program; 3840 x 2160 is the largest seen to work.
static float card_scale(int w, int h) {
    float scale = SCALE;
    if (w > 3840 * scale) scale = w / 3840.0f;
    if (h > 2160 * scale) scale = h / 2160.0f;
    return scale;
}
// The game's place for the cards, in screen pixels.
static int card_place[2];
static void __thiscall card_size(void *cards, int w, int h) {     // 00ad408d at the start, 010ce171 and 010ce1cd when the place changes
    float scale = card_scale(w, h);
    card_place[0] = w, card_place[1] = h;
    ((void (__thiscall *)(void *, int, int))0x010d08f0)(cards, (int)(w / scale), (int)(h / scale));
}
// The program gives the cards the window's size when they open and never again, so in a smaller window the hand and END were
// cut off. Their control passes a new size on by itself (010ce140), to card_size above.
static void *card_control(void) {
    void *found = 0;
    DWORD name = ((DWORD (__cdecl *)(const char *))0x00705bc0)(EXE(const char *, 0x01b55514));    // "TcgMainWindow"
    if (!((char (__thiscall *)(void *, DWORD, void **))0x00819650)(GUI, name, &found) || !found) return 0;
    return ((void *(__cdecl *)(void *, int, DWORD, DWORD, int))0x00d8d382)(found, 0, 0x01b349c0, 0x01b552e0, 0);
}
static void card_follow(int width, int height) {
    void *control = card_control();
    if (!control || width <= 0 || height <= 0) return;
    if (width != card_place[0] || height != card_place[1]) MOVE(control, 0, 0, width, height, 5);
}
// By the sizes there are, not by the scale: Qt has a smallest size.
static void __cdecl card_point(int *at) {
    char *cards = EXE(char *, 0x01cb9638), *first = cards ? *(char **)(cards + 0x23e4) : 0;
    if (!first) return;
    RECT *own = (RECT *)(first + 4);
    int w = own->right - own->left, h = own->bottom - own->top;
    if (w <= 0 || h <= 0 || card_place[0] <= 0 || card_place[1] <= 0) return;
    at[0] = at[0] * w / card_place[0], at[1] = at[1] * h / card_place[1];
}
__attribute__((naked)) static void card_mouse(void) {        // 010ce2dd: is it running? Then ebp, ebx = x, y of the mouse
    __asm__("movl $0x10cff50, %%eax\n call *%%eax\n testb %%al, %%al\n je 1f\n pushl %%ebx\n pushl %%ebp\n pushl %%esp\n call %P0\n"
            "popl %%ecx\n popl %%ebp\n popl %%ebx\n movb $1, %%al\n 1: ret" :: "i"(card_point));
}

__attribute__((naked)) static void card_mouse_on(void) {     // 010ce3a4: the game's own handler gets x, y as they came in
    __asm__("movl 56(%esp), %eax\n movl %eax, 16(%esp)\n movl 60(%esp), %eax\n movl %eax, 20(%esp)\n movl $0x4065d8, %eax\n jmp *%eax");
}

typedef struct { void **calls; } Com;
#define RELEASE(object) ((DWORD (WINAPI *)(Com *))(object)->calls[2])(object)

// How the picture is drawn: number, value. Everything else the program has set makes no difference to it.
static const DWORD card_render[][2] = {      // no depth, alpha test, culling, blending, fog, stencil, clip planes, scissors, sRGB; with clipping
    { 7, 0 }, { 8, 3 }, { 14, 0 }, { 15, 0 }, { 22, 1 }, { 27, 0 }, { 28, 0 }, { 29, 0 }, { 52, 0 }, { 128, 0 }, { 136, 1 }, { 152, 0 },
    { 162, 0xffffffff }, { 168, 15 }, { 174, 0 }, { 194, 0 } };
static const DWORD card_sampler[][2] = { { 1, 3 }, { 2, 3 }, { 5, 2 }, { 6, 2 }, { 7, 0 }, { 9, 0 }, { 11, 0 } };   // clamp, linear, no mipmaps
static const DWORD card_stage[][3] = { { 0, 1, 2 }, { 0, 2, 2 }, { 0, 4, 2 }, { 0, 5, 2 }, { 0, 11, 0 }, { 0, 24, 0 }, { 1, 1, 1 }, { 1, 4, 1 } };   // the texture alone

// The graphics card enlarges the picture: one rectangle. (StretchRect refuses it: the texture is in the managed pool.)
// Nothing is kept from frame to frame, so there is nothing to release before a Reset, and a lost device only makes the calls fail.
static int card_enlarge(Com *d3d, Com *to, Com *image, int w, int h) {
    int (WINAPI *state)(Com *, DWORD, DWORD) = d3d->calls[57], (WINAPI *stage)(Com *, DWORD, DWORD, DWORD) = d3d->calls[67],
        (WINAPI *sampler)(Com *, DWORD, DWORD, DWORD) = d3d->calls[69], (WINAPI *set_texture)(Com *, DWORD, Com *) = d3d->calls[65],
        (WINAPI *get_target)(Com *, DWORD, Com **) = d3d->calls[38], (WINAPI *set_target)(Com *, DWORD, Com *) = d3d->calls[37],
        (WINAPI *get_depth)(Com *, Com **) = d3d->calls[40], (WINAPI *set_depth)(Com *, Com *) = d3d->calls[39],
        (WINAPI *shader)(Com *, void *), (WINAPI *draw)(Com *, DWORD, DWORD, const void *, DWORD) = d3d->calls[83];
    Com *before = 0, *target = 0, *depth = 0;
    int about[8], done = -1;
    if (((int (WINAPI *)(Com *, DWORD, int *))image->calls[17])(image, 0, about) < 0 || about[6] <= 0 || about[7] <= 0) return -1;   // GetLevelDesc
    if (((int (WINAPI *)(Com *, int, Com **))d3d->calls[59])(d3d, 1, &before) < 0 || !before) return -1;      // CreateStateBlock, all
    if (get_target(d3d, 0, &target) >= 0 && target) {
        if (get_depth(d3d, &depth) < 0) depth = 0;
        int begun = ((int (WINAPI *)(Com *))d3d->calls[41])(d3d) >= 0;       // refused inside a scene; then that scene is used
        if (set_target(d3d, 0, to) >= 0) {                                   // and the whole of it becomes the viewport
            set_depth(d3d, 0);
            shader = d3d->calls[92], shader(d3d, 0);
            shader = d3d->calls[107], shader(d3d, 0);
            ((int (WINAPI *)(Com *, DWORD))d3d->calls[89])(d3d, 0x104);      // SetFVF: finished screen places and a texture place
            for (unsigned i = 0; i < sizeof card_render / sizeof *card_render; i++) state(d3d, card_render[i][0], card_render[i][1]);
            for (unsigned i = 0; i < sizeof card_sampler / sizeof *card_sampler; i++) sampler(d3d, 0, card_sampler[i][0], card_sampler[i][1]);
            for (unsigned i = 0; i < sizeof card_stage / sizeof *card_stage; i++) stage(d3d, card_stage[i][0], card_stage[i][1], card_stage[i][2]);
            set_texture(d3d, 0, image);
            // Direct3D 9 has its pixel centres at whole numbers: half a pixel up and left.
            float right = card_place[0] - 0.5f, bottom = card_place[1] - 0.5f, u = (float)w / about[6], v = (float)h / about[7];
            float corners[4][6] = { { -0.5f, -0.5f, 0, 1, 0, 0 }, { right, -0.5f, 0, 1, u, 0 }, { -0.5f, bottom, 0, 1, 0, v }, { right, bottom, 0, 1, u, v } };
            done = draw(d3d, 5, 2, corners, sizeof *corners);
        }
        if (begun) ((int (WINAPI *)(Com *))d3d->calls[42])(d3d);
        set_target(d3d, 0, target);
        set_depth(d3d, depth);
        RELEASE(target);
        if (depth) RELEASE(depth);
    }
    ((int (WINAPI *)(Com *))before->calls[5])(before);                       // Apply, after the target: that changes the viewport
    RELEASE(before);
    return done;
}
static void __thiscall card_draw(char *device, char *texture) {
    Com *from = 0, *to = *(Com **)(device + 0x1774), *image = *(Com **)(texture + 0x24), *d3d = *(Com **)(device + 0x5d8);
    int w = *(int *)(texture + 0x3c), h = *(int *)(texture + 0x40), about[8];      // D3DSURFACE_DESC; 6 and 7 are width and height
    if (!to || !image || card_place[0] <= 0 || card_place[1] <= 0 || (w == card_place[0] && h == card_place[1])
        || ((int (WINAPI *)(Com *, int *))to->calls[12])(to, about) < 0) {
        ((void (__thiscall *)(void *, void *))0x00fb07c0)(device, texture);
        return;
    }
    if (card_enlarge(d3d, to, image, w, h) >= 0) return;
    // The last resort, by the processor. A window that became smaller cuts the picture off, as it always did.
    RECT whole = { 0, 0, card_place[0], card_place[1] }, part = { 0, 0, w, h };
    if (whole.right > about[6]) whole.right = about[6], part.right = about[6] * w / card_place[0];
    if (whole.bottom > about[7]) whole.bottom = about[7], part.bottom = about[7] * h / card_place[1];
    if (((int (WINAPI *)(Com *, int, Com **))image->calls[18])(image, 0, &from) < 0) return;          // GetSurfaceLevel
    ((int (WINAPI *)(Com *, void *, RECT *, Com *, void *, RECT *, int, DWORD))0x01111488)(to, 0, &whole, from, 0, &part, 3, 0);
    RELEASE(from);
}
__attribute__((naked)) static void card_drawn(void) { __asm__("movl %0, %%eax\n ret" :: "i"(card_draw)); }   // 00ad3a34, was eax = the call

// Qt asks Windows itself for the pointer and for the size of its screen, which is the game's window.
static char *qt;
static int WINAPI card_get_pointer(int *at) {
    int (WINAPI *get)(int *) = system_call("user32.dll", "GetCursorPos"), (WINAPI *to_screen)(HANDLE, int *) = system_call("user32.dll", "ClientToScreen");
    int corner[2] = { 0, 0 }, done = get(at);
    if (!done || !to_screen(*(HANDLE *)(qt + 0x6341d4), corner)) return done;
    at[0] -= corner[0], at[1] -= corner[1];
    card_point(at);
    at[0] += corner[0], at[1] += corner[1];
    return done;
}
static int WINAPI card_get_client(HANDLE window, RECT *r) {
    int done = EXE(int (WINAPI *)(HANDLE, RECT *), 0x017514d0)(window, r);
    if (done && window == *(HANDLE *)(qt + 0x6341d4)) {
        float scale = card_scale(r->right, r->bottom);
        r->right = (int)(r->right / scale), r->bottom = (int)(r->bottom / scale);
    }
    return done;
}
static void replace(int slot, const char *name, const void *now) {
    void **at = (void **)(qt + slot);
    DWORD old;
    int (WINAPI *protect)(void *, DWORD, DWORD, DWORD *) = EXE(void *, 0x017513bc);
    if (*at != system_call("user32.dll", name) || !protect(at, 4, 4, &old)) return;
    *at = (void *)now;
    protect(at, 4, old, &old);
}
static void __cdecl card_start(int level, const char *format, const char *line) {   // 010d1f77: loaded, not started yet
    ((void (__cdecl *)(int, const char *, const char *))0x00704dd0)(level, format, line);
    qt = EXE(char *(WINAPI *)(LPCSTR), 0x017512e0)("QtGui4.dll");
    if (!qt || *(DWORD *)(qt + *(int *)(qt + 0x3c) + 0x50) < 0x6341d8) return;      // another, smaller one: its size in memory
    replace(0x491a78, "GetCursorPos", card_get_pointer);
    replace(0x4919ec, "GetClientRect", card_get_client);
}

/* help */

// OnlineHelpWindow.ClearCookies, 00c04baa: the only one of the web page's functions that never asked whether there is a page.
static void __thiscall clear_cookies(void *help) {
    void *page = ((void *(__thiscall *)(void *))0x009940f0)(help);
    if (page) ((void (__thiscall *)(void *))0x008457d0)(page);
}

// The browser inside the game ends it, on Windows while it is being made. It has no page to show any more, so none is made:
// the window's own "there is none" (008468a0), and once more where the browser itself would start (008630d0).
__attribute__((naked)) static void no_browser(void) { __asm__("addl $4, %esp\n xorl %eax, %eax\n ret $12"); }
__attribute__((naked)) static void no_browser_start(void) { __asm__("addl $4, %esp\n xorl %eax, %eax\n ret $20"); }

/* one thread at a time at the graphics card */

// Update gives the render lock back (0090d3cd) and only then draws the waiting portraits, while the loading screen may be drawing
// from its own thread: both use one list of settings to send, and one that is lost there is never sent again. So the portraits ask
// for the same lock, as the world and the loading screen do: whoever does not get it leaves its picture out until the next frame.
static void __thiscall portraits(char *manager) {            // 0090d442; the manager keeps the client at 4
    char *client = manager ? *(char **)(manager + 4) : 0, *base = client ? *(char **)(client + 0x20) : 0;
    if (!base || !((char (__thiscall *)(void *))0x00fc45c0)(base + 0x66f20)) return;       // tries, never waits
    ((void (__thiscall *)(void *))0x00b50330)(manager);
    ((void (__thiscall *)(void *))0x00fc4610)(base + 0x66f20);
}

/* before anything else: real pixels on a large screen, instead of a picture that Windows enlarges */

__attribute__((naked, used)) void start(void) { __asm__("call %P0\n movl $0x00d83687, %%eax\n jmp *%%eax" :: "i"(entry)); }

/* read by interface_scale.py: where, what is there now (to be sure), and what comes there;
   0 is the one place in the script function tables that names it */

enum { CALL = 1, POINTER = 2, IMPORT = 3, CODE = 4, BYTES = 5 };
__attribute__((used, section(".hooks"))) static const struct { int kind, at, was; const void *now; } hooks[] = {
    { CALL, 0x008a684d, 0x00818360, init },
    { CALL, 0x00917226, 0x009797a0, resized },
    { CALL, 0x00915fd8, 0x00910880, read_size },
    { CALL, 0x00915ffc, 0x00910880, read_size },
    { CALL, 0x00917abf, 0x009109c0, write_size },
    { CALL, 0x00917add, 0x009109c0, write_size },
    { CALL, 0x0090ca48, 0x00822e20, frame },
    { CALL, 0x009170d5, 0x00915b80, picture_size },
    { CALL, 0x0091717a, 0x00915b80, picture_size },
    { IMPORT, 0x009172b4, 0x017514a0, place_window },
    { CALL, 0x00b01315, 0x007935a0, wide_view },
    { CALL, 0x00a6f285, 0x007935a0, wide_view },    // the story's scenes (ControllerCinematic) and rides on rails (ControllerRail)
    { CALL, 0x00aed785, 0x007935a0, wide_view },
    { CALL, 0x00c04baa, 0x009943c0, clear_cookies },
    { CODE, 0x008468a0, 0x5608ec83, no_browser },
    { CODE, 0x008630d0, 0x5d68ff6a, no_browser_start },
    { CALL, 0x0082058c, 0x004072e2, set_x },
    { CALL, 0x008205dc, 0x004072e2, set_y },
    { CALL, 0x00a387c9, 0x00976630, popup_place },
    { CALL, 0x00a387e6, 0x00976630, popup_place },
    { CALL, 0x00b7c6fe, 0x00790d00, arrow_width },
    { CALL, 0x00b7c719, 0x00790d10, arrow_height },
    { CALL, 0x00b7d279, 0x00790d00, arrow_width },
    { CALL, 0x00b7d294, 0x00790d10, arrow_height },
    { CALL, 0x00a46b20, 0x008bab00, window_pointer },
    { IMPORT, 0x00a46b16, 0x01751564, set_pointer },
    { IMPORT, 0x010d1a5b, 0x01751564, set_pointer },
    { CALL, 0x00ad408d, 0x010d08f0, card_size },
    { CALL, 0x010ce171, 0x010d08f0, card_size },
    { CALL, 0x010ce1cd, 0x010d08f0, card_size },
    { CALL, 0x010ce2dd, 0x010cff50, card_mouse },
    { CALL, 0x010ce3a4, 0x004065d8, card_mouse_on },
    { CALL, 0x010d1f77, 0x00704dd0, card_start },
    // The cards heard the mouse move only while they had the keyboard focus. Back from another window or from being minimised,
    // the program gives the focus to something else, and no card lit up until the next click. The jump past them goes (je, two nop).
    { BYTES, 0x010ce430, 0x1d740000, (const void *)0x90900000 },
    { CODE, 0x00ad3a34, 0x010c828b, card_drawn },
    { CODE, 0x00454a5f, 0x89a84d89, font_made },
    { CODE, 0x0044d5ce, 0x00cc9789, window_back },
    { POINTER, 0, 0x00c29050, window_get_position },
    { POINTER, 0, 0x00c290f0, window_get_size },
    { POINTER, 0, 0x00c29170, window_get_canvas },
    { POINTER, 0, 0x00c29380, window_get_property },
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
    { POINTER, 0, 0x00c277f0, edit_get_info },
    { POINTER, 0, 0x00c27870, edit_set_size },
    { POINTER, 0, 0x00c27e80, edit_set_placement },
    { CALL, 0x0090d442, 0x00b50330, portraits },
    // Orbit, the part of an effect that lets its particles circle (00886ea0). One of its loops compares its counter with the end at
    // 00886f22, works out a sine and a cosine, and only then jumps back at 00886f6e. What was seen in the crashes is a write past the end
    // of an emitter's array of positions. In tests on a Mac with 200 effects a second the program without this change
    // crashed in all four runs, after 14 to 38 seconds; with only this change it kept running in both runs of 201 seconds. That the
    // compare's result is lost on the way is a guess; it was not seen directly. The same instructions in the same order otherwise:
    // the ones between neither use the flags nor write the counter or the end.
    { BYTES, 0x00886f22, 0xd8104d3b, (const void *)0xfc8a4cd8 }, { BYTES, 0x00886f26, 0x8bfc8a4c, (const void *)0x1024548b },
    { BYTES, 0x00886f2a, 0xd9102454, (const void *)0xffd9c0d9 }, { BYTES, 0x00886f2e, 0xd9ffd9c0, (const void *)0x0c245cd9 },
    { BYTES, 0x00886f32, 0xf30c245c, (const void *)0x44100ff3 }, { BYTES, 0x00886f36, 0x2444100f, (const void *)0xfed90c24 },
    { BYTES, 0x00886f3a, 0x0ffed90c, (const void *)0x074c280f }, { BYTES, 0x00886f3e, 0xf0074c28, (const void *)0xc0c60ff0 },
    { BYTES, 0x00886f42, 0x00c0c60f, (const void *)0xc1590f00 }, { BYTES, 0x00886f46, 0x0fc1590f, (const void *)0xf048280f },
    { BYTES, 0x00886f4a, 0x0ff04828, (const void *)0xd9c1580f }, { BYTES, 0x00886f4e, 0x5cd9c158, (const void *)0xf30c245c },
    { BYTES, 0x00886f52, 0x0ff30c24, (const void *)0x244c100f }, { BYTES, 0x00886f56, 0x0c244c10, (const void *)0x54280f0c },
    { BYTES, 0x00886f5a, 0x0254280f, (const void *)0xc60ff002 }, { BYTES, 0x00886f5e, 0xc9c60ff0, (const void *)0x590f00c9 },
    { BYTES, 0x00886f62, 0xca590f00, (const void *)0xc1580fca }, { BYTES, 0x00886f66, 0x0fc1580f, (const void *)0x0344290f },
    { BYTES, 0x00886f6a, 0xf0034429, (const void *)0x104d3bf0 },
};
