// X11-only Xdnd 3–5 source. Called off the UI thread during a real left drag.
// Keep GPUI's implicit pointer grab intact so it also receives the release.
// https://www.freedesktop.org/wiki/Specifications/XDND/
#define _POSIX_C_SOURCE 200809L
#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <X11/keysym.h>
#include <errno.h>
#include <limits.h>
#include <poll.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>

enum {
    AWARE, PROXY, SELECTION, ENTER, POSITION, STATUS, LEAVE, DROP, FINISHED,
    COPY, ACTIONS, URI, TARGETS, ATOM_COUNT
};
static char *const atom_names[] = {
    "XdndAware", "XdndProxy", "XdndSelection", "XdndEnter", "XdndPosition",
    "XdndStatus", "XdndLeave", "XdndDrop", "XdndFinished", "XdndActionCopy",
    "XdndActionList", "text/uri-list", "TARGETS"
};

typedef struct {
    Window window, receiver;
    int version;
} Target;

typedef struct {
    Display *display;
    Window root, source;
    Atom a[ATOM_COUNT];
    Target target;
    KeyCode escape;
    char *uri;
    int pending, accepts_copy, supplied, dropped;
    uint32_t sent_position;
} Drag;

// Xlib's default BadWindow handler exits the application if the file manager
// closes mid-drag. Scope interception to this connection and serialize drags.
static atomic_flag busy = ATOMIC_FLAG_INIT;
static _Thread_local Display *drag_display;
static _Thread_local int x_error;
static _Atomic(XErrorHandler) other_handler;

static int handle_error(Display *d, XErrorEvent *event) {
    if (d == drag_display) {
        x_error = event->error_code;
        return 0;
    }
    XErrorHandler other = atomic_load(&other_handler);
    return other ? other(d, event) : 0;
}

static int64_t now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}

static char *file_uri(const char *path) {
    struct stat st;
    if (!path || path[0] != '/' || !path[1] || stat(path, &st) != 0 ||
        !(S_ISREG(st.st_mode) || S_ISDIR(st.st_mode))) return NULL;
    size_t n = strlen(path);
    if (n > (INT_MAX - 10) / 3) return NULL;
    char *uri = malloc(3 * n + 10);
    if (!uri) return NULL;
    memcpy(uri, "file://", 7);
    char *out = uri + 7;
    static const char hex[] = "0123456789ABCDEF";
    for (const unsigned char *s = (const unsigned char *)path; *s; s++) {
        unsigned char c = *s;
        if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
            (c >= '0' && c <= '9') || strchr("/-._~", c)) {
            *out++ = (char)c;
        } else {
            *out++ = '%';
            *out++ = hex[c >> 4];
            *out++ = hex[c & 15];
        }
    }
    memcpy(out, "\r\n", 3);
    return uri;
}

static unsigned long first_property(Drag *g, Window w, Atom key, Atom type) {
    Atom actual;
    int format;
    unsigned long count, remaining, value = 0;
    unsigned char *bytes = NULL;
    if (XGetWindowProperty(g->display, w, key, 0, 1, False, type, &actual,
                           &format, &count, &remaining, &bytes) == Success &&
        actual == type && format == 32 && count && bytes)
        value = *(unsigned long *)bytes;
    if (bytes) XFree(bytes);
    return value;
}

// Walk through window-manager decorations to the first Xdnd-aware client.
// Proxy delivery changes the recipient, not the logical target in messages.
static Target find_target(Drag *g, Window child, int x, int y) {
    Window w = child ? child : g->root;
    for (int depth = 0; w && depth < 32; ++depth) {
        Window proxy = first_property(g, w, g->a[PROXY], XA_WINDOW);
        Window receiver = w;
        if (proxy && first_property(g, proxy, g->a[PROXY], XA_WINDOW) == proxy)
            receiver = proxy;
        unsigned long v = first_property(g, receiver, g->a[AWARE], XA_ATOM);
        if (v >= 3) return (Target){w, receiver, v > 5 ? 5 : (int)v};
        int dx, dy;
        Window next;
        if (w == g->root || !XTranslateCoordinates(g->display, g->root, w,
                                                    x, y, &dx, &dy, &next)) break;
        w = next;
    }
    return (Target){0};
}

static void send_message(Drag *g, int kind, long b, long c, long d, long e) {
    XEvent msg = {0};
    msg.xclient.type = ClientMessage;
    msg.xclient.display = g->display;
    msg.xclient.window = g->target.window;
    msg.xclient.message_type = g->a[kind];
    msg.xclient.format = 32;
    msg.xclient.data.l[0] = (long)g->source;
    msg.xclient.data.l[1] = b;
    msg.xclient.data.l[2] = c;
    msg.xclient.data.l[3] = d;
    msg.xclient.data.l[4] = e;
    if (!XSendEvent(g->display, g->target.receiver, False, NoEventMask, &msg))
        x_error = BadWindow;
}

// Use a real X server time for selection conversions even when GPUI owns
// pointer events. The property is local to the transient source window.
static Time server_time(Drag *g) {
    XEvent event;
    XChangeProperty(g->display, g->source, g->a[ACTIONS], XA_ATOM, 32,
                    PropModeReplace, (unsigned char *)&g->a[COPY], 1);
    XSync(g->display, False);
    if (XCheckWindowEvent(g->display, g->source, PropertyChangeMask, &event))
        return event.xproperty.time;
    return CurrentTime;
}

static void serve_selection(Drag *g, const XSelectionRequestEvent *r) {
    if (r->send_event || r->selection != g->a[SELECTION] ||
        r->owner != g->source || !r->requestor) return;
    Atom property = r->property ? r->property : r->target;
    XEvent response = {0};
    XSelectionEvent *s = &response.xselection;
    s->type = SelectionNotify;
    s->display = g->display;
    s->requestor = r->requestor;
    s->selection = r->selection;
    s->target = r->target;
    s->time = r->time;
    s->property = None;
    // GTK may request data during negotiation via a separate helper window.
    if (g->target.window && r->target == g->a[URI]) {
        XChangeProperty(g->display, r->requestor, property, r->target, 8,
                        PropModeReplace, (unsigned char *)g->uri, (int)strlen(g->uri));
        s->property = property;
        g->supplied = 1;
    } else if (g->target.window && r->target == g->a[TARGETS]) {
        Atom types[] = {g->a[TARGETS], g->a[URI]};
        XChangeProperty(g->display, r->requestor, property, XA_ATOM, 32,
                        PropModeReplace, (unsigned char *)types, 2);
        s->property = property;
    }
    XSendEvent(g->display, r->requestor, False, NoEventMask, &response);
}

static void change_target(Drag *g, Target next) {
    if (g->target.window) send_message(g, LEAVE, 0, 0, 0, 0);
    g->target = next;
    g->pending = g->accepts_copy = g->supplied = 0;
    if (next.window)
        send_message(g, ENTER, (long)next.version << 24, g->a[URI], 0, 0);
}

static int run_drag(Drag *g) {
    Display *d = g->display;
    int64_t deadline = now_ms() + 60000;
    int released = 0, first = 1;
    uint32_t position = 0;
    struct pollfd fd = {ConnectionNumber(d), POLLIN, 0};
    for (;;) {
        if (x_error || now_ms() >= deadline) return -1;
        for (int count = 0; count < 128 && XPending(d); ++count) {
            XEvent event;
            XNextEvent(d, &event);
            if (event.type == SelectionClear) return 0;
            if (event.type == KeyPress && !released && event.xkey.keycode == g->escape)
                return 0;
            if (event.type == SelectionRequest) serve_selection(g, &event.xselectionrequest);
            if (event.type != ClientMessage || !g->target.window) continue;
            XClientMessageEvent *m = &event.xclient;
            if (m->window != g->source || m->format != 32 ||
                (Window)m->data.l[0] != g->target.window) continue;
            if (m->message_type == g->a[STATUS] && g->pending) {
                g->pending = 0;
                g->accepts_copy = (m->data.l[1] & 1) && (Atom)m->data.l[4] == g->a[COPY];
            } else if (m->message_type == g->a[FINISHED] && g->dropped) {
                if (g->target.version >= 5 && (!(m->data.l[1] & 1) ||
                    (Atom)m->data.l[2] != g->a[COPY])) return 0;
                return g->supplied ? 1 : -1;
            }
        }
        int changed = 0;
        if (!released) {
            Window root, child;
            int x, y, wx, wy;
            unsigned int buttons;
            if (!XQueryPointer(d, g->root, &root, &child, &x, &y, &wx, &wy, &buttons))
                return 0;
            released = !(buttons & Button1Mask);
            if (released && first) return 0;
            first = 0;
            position = ((uint32_t)(uint16_t)x << 16) | (uint16_t)y;
            Target next = find_target(g, child, x, y);
            if (x_error) return -1;
            changed = next.window != g->target.window || next.receiver != g->target.receiver;
            if (changed) change_target(g, next);
            if (released) {
                XUngrabKey(d, g->escape, AnyModifier, g->root);
                if (!g->target.window) return 0;
                deadline = now_ms() + 1500;
            }
        }
        if (g->target.window && !g->dropped && !g->pending) {
            if (changed || position != g->sent_position) {
                // Only one outstanding position. Coalesce motion while waiting.
                g->sent_position = position;
                g->pending = 1;
                send_message(g, POSITION, 0, position, server_time(g), g->a[COPY]);
            } else if (released) {
                if (!g->accepts_copy) return 0;
                send_message(g, DROP, 0, server_time(g), 0, 0);
                g->dropped = 1;
                deadline = now_ms() + 15000;
            }
        }
        XFlush(d);
        if (XPending(d)) continue;
        int result = poll(&fd, 1, released ? 50 : 16);
        if (result < 0 && errno != EINTR) return -1;
        if (result > 0 && (fd.revents & (POLLERR | POLLHUP | POLLNVAL))) return -1;
    }
}

int tf_drag_x11(const char *utf8path) {
    if (atomic_flag_test_and_set(&busy)) return -1;
    int result = -1;
    Drag g = {0};
    g.uri = file_uri(utf8path);
    if (!g.uri) goto done;
    Display *d = XOpenDisplay(NULL);
    if (!d) goto done;
    drag_display = g.display = d;
    x_error = 0;
    atomic_store(&other_handler, XSetErrorHandler(handle_error));
    g.root = DefaultRootWindow(d);
    // Downloading a remote item may outlive the initiating mouse gesture.
    // Never take the selection or reserve Escape after that gesture ended.
    Window root, child;
    int x, y, wx, wy;
    unsigned int buttons;
    if (!XQueryPointer(d, g.root, &root, &child, &x, &y, &wx, &wy, &buttons) ||
        !(buttons & Button1Mask)) {
        result = 0;
        goto close;
    }
    g.escape = XKeysymToKeycode(d, XK_Escape);
    char *names[ATOM_COUNT];
    memcpy(names, atom_names, sizeof(names));
    if (!g.escape || !XInternAtoms(d, names, ATOM_COUNT, False, g.a)) goto close;
    g.source = XCreateSimpleWindow(d, g.root, 0, 0, 1, 1, 0, 0, 0);
    XSelectInput(d, g.source, PropertyChangeMask);
    XGrabKey(d, g.escape, AnyModifier, g.root, False, GrabModeAsync, GrabModeAsync);
    Time start = server_time(&g);
    if (x_error) goto close;
    XSetSelectionOwner(d, g.a[SELECTION], g.source, start);
    if (XGetSelectionOwner(d, g.a[SELECTION]) != g.source) goto close;
    result = run_drag(&g);
    if (g.target.window && !g.dropped) send_message(&g, LEAVE, 0, 0, 0, 0);
close:
    // Destroying the owner releases only our selection. Never clear a successor's.
    if (g.source) XDestroyWindow(d, g.source);
    XCloseDisplay(d); // Also releases any outstanding Escape grab.
    XSetErrorHandler(atomic_load(&other_handler));
    drag_display = NULL;
done:
    free(g.uri);
    atomic_flag_clear(&busy);
    return result;
}
