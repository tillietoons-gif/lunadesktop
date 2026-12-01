/* Tiny X11 pointer helper for the Luna Relay viewer overlay.
 *
 * Returns 0 and writes the pointer position (root-window pixels)
 * on success, -1 when the display cannot be opened, -2 when the
 * pointer cannot be queried. Only ever called on Linux; the Rust
 * side treats any failure as "cursor position unknown", never as a
 * made-up position.
 */
#include <X11/Xlib.h>

int luna_xpointer(const char *display_name, int *x, int *y) {
    Display *d = XOpenDisplay(display_name);
    if (!d) {
        return -1;
    }
    Window root = DefaultRootWindow(d);
    Window root_ret = 0;
    Window child_ret = 0;
    int root_x = 0;
    int root_y = 0;
    int win_x = 0;
    int win_y = 0;
    unsigned int mask = 0;
    Bool ok = XQueryPointer(d, root, &root_ret, &child_ret, &root_x,
                            &root_y, &win_x, &win_y, &mask);
    XCloseDisplay(d);
    if (!ok) {
        return -2;
    }
    *x = root_x;
    *y = root_y;
    return 0;
}
