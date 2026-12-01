/* XTest input driver for the Luna Relay viewer control (R3).
 *
 * Luna's own Linux adapter implements no input ops (it fails
 * closed with PERM_DENIED on this VM — no AT-SPI), so viewer
 * control on the real test desktop drives the X server directly
 * through XTest: fake motion, button, and key events. This is the
 * relay's own control channel, stated as such: it is NOT Luna
 * acting through its platform adapter, and it only ever runs after
 * the relay server has checked the viewer holds a live control
 * grant, the input lease, and host policy (see control.rs).
 *
 * Return codes: 0 ok, -1 display cannot be opened, -2 unknown
 * keysym, -3 unsupported character (type only handles ASCII),
 * -4 XTest is not available on this server.
 */
#include <X11/Xlib.h>
#include <X11/extensions/XTest.h>
#include <X11/keysym.h>
#include <string.h>

static int open_display(const char *name, Display **out) {
    Display *d = XOpenDisplay(name);
    if (!d) {
        return -1;
    }
    int ev = 0, err = 0, major = 0, minor = 0;
    if (!XTestQueryExtension(d, &ev, &err, &major, &minor)) {
        XCloseDisplay(d);
        return -4;
    }
    *out = d;
    return 0;
}

int luna_xtest_move(const char *display_name, int x, int y) {
    Display *d = NULL;
    int rc = open_display(display_name, &d);
    if (rc != 0) {
        return rc;
    }
    XTestFakeMotionEvent(d, -1, x, y, CurrentTime);
    XFlush(d);
    XCloseDisplay(d);
    return 0;
}

int luna_xtest_click(const char *display_name, int x, int y, int button) {
    Display *d = NULL;
    int rc = open_display(display_name, &d);
    if (rc != 0) {
        return rc;
    }
    XTestFakeMotionEvent(d, -1, x, y, CurrentTime);
    XTestFakeButtonEvent(d, (unsigned int)button, True, CurrentTime);
    XTestFakeButtonEvent(d, (unsigned int)button, False, CurrentTime);
    XFlush(d);
    XCloseDisplay(d);
    return 0;
}

int luna_xtest_key(const char *display_name, const char *keysym_name) {
    Display *d = NULL;
    int rc = open_display(display_name, &d);
    if (rc != 0) {
        return rc;
    }
    KeySym sym = XStringToKeysym(keysym_name);
    if (sym == NoSymbol) {
        XCloseDisplay(d);
        return -2;
    }
    KeyCode code = XKeysymToKeycode(d, sym);
    if (code == 0) {
        XCloseDisplay(d);
        return -2;
    }
    XTestFakeKeyEvent(d, code, True, CurrentTime);
    XTestFakeKeyEvent(d, code, False, CurrentTime);
    XFlush(d);
    XCloseDisplay(d);
    return 0;
}

/* One character: does it need Shift held? Uppercase letters and
 * the shifted symbol row do. */
static int needs_shift(char c) {
    if (c >= 'A' && c <= 'Z') {
        return 1;
    }
    return strchr("~!@#$%^&*()_+{}|:\"<>?", c) != NULL;
}

int luna_xtest_type(const char *display_name, const char *text) {
    Display *d = NULL;
    int rc = open_display(display_name, &d);
    if (rc != 0) {
        return rc;
    }
    KeyCode shift = XKeysymToKeycode(d, XK_Shift_L);
    for (const unsigned char *p = (const unsigned char *)text; *p; p++) {
        if (*p > 127) {
            XCloseDisplay(d);
            return -3;
        }
        /* X keysyms for Latin-1 characters are the character
         * codes themselves ('>' is XK_greater = 0x3e, 'a' is
         * 0x61). XStringToKeysym does NOT map punctuation by
         * its glyph — XStringToKeysym(">") is NoSymbol — so
         * the keysym here is the character itself, never a
         * name lookup. (Found live 2026-12-01: the first
         * type-text failed "unknown key for type" on '>'.)
         */
        KeySym sym = (KeySym)*p;
        KeyCode code = XKeysymToKeycode(d, sym);
        if (code == 0) {
            XCloseDisplay(d);
            return -2;
        }
        int shift_needed = needs_shift((char)*p);
        if (shift_needed && shift != 0) {
            XTestFakeKeyEvent(d, shift, True, CurrentTime);
        }
        XTestFakeKeyEvent(d, code, True, CurrentTime);
        XTestFakeKeyEvent(d, code, False, CurrentTime);
        if (shift_needed && shift != 0) {
            XTestFakeKeyEvent(d, shift, False, CurrentTime);
        }
    }
    XFlush(d);
    XCloseDisplay(d);
    return 0;
}
