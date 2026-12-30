// The window, its keyboard and its mouse, on Wayland.
#include "gpu.h"
#include <linux/input-event-codes.h>
#include <locale.h>
#include <poll.h>
#include <sys/mman.h>
#include <time.h>
#include <wayland-client.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon.h>
#include "wayland.h"

struct Window window;
const struct wl_interface zwp_tablet_tool_v2_interface; // The cursor shapes can also be a tablet's.

static struct wl_compositor *compositor;
static struct wl_seat *seat;
static struct xdg_wm_base *shell;
static struct wp_viewporter *viewporter;
static struct wp_fractional_scale_manager_v1 *scales;
static struct wp_cursor_shape_manager_v1 *shapes;
static struct zxdg_decoration_manager_v1 *decorations;
static struct zwp_pointer_constraints_v1 *constraints;
static struct zwp_relative_pointer_manager_v1 *relatives;

static struct xdg_toplevel *toplevel;
static struct wp_viewport *viewport;
static struct wl_keyboard *keyboard;
static struct wl_pointer *pointer;
static struct wp_cursor_shape_device_v1 *shape;
static struct zwp_locked_pointer_v1 *lock;

// The size in the compositor's units of `scale` / 120 pixels, the one it last wished for, and the one it is wishing for.
static int32_t logical[2], told[2], wished[2];
static uint32_t scale = 120;
static uint32_t asked[2]; // The pixels that the engine asked for last.
static bool chosen;       // They are what is shown, at any scale.
static uint32_t rows;     // Of pixels, as a person set them for any size of the window, or 0 for its own.
static bool filling, fills; // The compositor gives the size, in fullscreen, maximised or tiled, and is about to.
static bool configured, suspends, captured;
static uint32_t entered; // Serial of the pointer's last entry.

// The screens in pixels, and the one that the window came to last.
static struct { struct wl_output *output; int32_t size[2]; bool upright; } screens[8];
static uint32_t screen_count, screen;

static struct xkb_context *xkb;
static struct xkb_keymap *keymap;
static struct xkb_state *layout;
static struct xkb_compose_state *compose;
static struct { uint32_t key, delay, rate; int64_t next; } repeat; // Milliseconds, and keys a second.
static double wheel, slide; // Since the last frame of pointer events: steps of a wheel, and units on a touchpad.

static Event events[256];
static uint32_t event_count;

/// Appends an event. Travel adds up, and so do places the cursor passed.
static void tell(Event event) {
    Event *last = event_count ? &events[event_count - 1] : nullptr;
    if (last && last->kind == event.kind && event.kind == EVENT_TURN) {
        last->x += event.x;
        last->y += event.y;
    } else if (last && last->kind == event.kind && event.kind == EVENT_POINT) {
        *last = event;
    } else if (event_count < COUNT(events)) {
        events[event_count++] = event;
    }
}

static int64_t milliseconds(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec * 1000 + now.tv_nsec / 1000000;
}

// Size

/// For the events that say nothing here.
static void nothing(void) {}
#define IGNORE ((void *)nothing)

/// Shows a frame of `width` by `height` pixels, exactly those even where the scale does not divide them.
static void choose(uint32_t width, uint32_t height) {
    chosen = true;
    window.size[0] = asked[0] = width;
    window.size[1] = asked[1] = height;
    for (int k = 0; k < 2; k++) logical[k] = (window.size[k] * 120 + scale / 2) / scale;
    wp_viewport_set_destination(viewport, logical[0], logical[1]);
}

/// Fills the size that the compositor gave. Where the frame has fewer rows than that, the compositor enlarges it.
static void follow(void) {
    chosen = false;
    for (int k = 0; k < 2; k++) {
        logical[k] = told[k];
        window.size[k] = (logical[k] * scale + 60) / 120;
    }
    if (filling && rows && rows < window.size[1]) {
        window.size[0] = (window.size[0] * rows / window.size[1] + 1) & ~1u;
        window.size[1] = rows;
    }
    wp_viewport_set_destination(viewport, logical[0], logical[1]);
}

static void on_scale(void *, struct wp_fractional_scale_v1 *, uint32_t to) {
    scale = to;
    if (chosen) choose(window.size[0], window.size[1]);
    else follow();
}

static void on_toplevel(void *, struct xdg_toplevel *, int32_t width, int32_t height, struct wl_array *states) {
    wished[0] = width;
    wished[1] = height;
    suspends = fills = false;
    uint32_t *state;
    wl_array_for_each(state, states) {
        suspends |= *state == XDG_TOPLEVEL_STATE_SUSPENDED;
        fills |= *state == XDG_TOPLEVEL_STATE_FULLSCREEN || *state == XDG_TOPLEVEL_STATE_MAXIMIZED ||
                 (*state >= XDG_TOPLEVEL_STATE_TILED_LEFT && *state <= XDG_TOPLEVEL_STATE_TILED_BOTTOM);
    }
}

static void on_surface(void *, struct xdg_surface *surface, uint32_t serial) {
    xdg_surface_ack_configure(surface, serial);
    configured = true;
    window.hidden = suspends;
    bool same = fills == filling;
    filling = fills;
    if (same && !memcmp(wished, told, sizeof told)) return;
    memcpy(told, wished, sizeof told);
    // The compositor leaves the size to a window that opened in fullscreen and leaves it.
    if (!told[0] || !told[1]) {
        if (!chosen) choose(asked[0], asked[1]);
    } else if (!same || memcmp(logical, told, sizeof told)) follow();
}

static void on_mode(void *data, struct wl_output *, uint32_t flags, int32_t width, int32_t height, int32_t) {
    if (flags & WL_OUTPUT_MODE_CURRENT) memcpy(screens[(size_t)data].size, (int32_t[]){width, height}, sizeof screens->size);
}

static void on_turned(void *data, struct wl_output *, int32_t, int32_t, int32_t, int32_t, int32_t, const char *, const char *, int32_t turn) {
    screens[(size_t)data].upright = turn & 1;
}

static void on_screen(void *, struct wl_surface *, struct wl_output *output) {
    for (uint32_t k = 0; k < screen_count; k++) if (screens[k].output == output) screen = k;
}

static void on_close(void *, struct xdg_toplevel *) { tell((Event){EVENT_CLOSE}); }

static void on_ping(void *, struct xdg_wm_base *base, uint32_t serial) { xdg_wm_base_pong(base, serial); }

// Mouse

/// Holds the pointer still and hidden while the mouse is captured, and shows it otherwise.
static void hold(void) {
    if (!pointer) return;
    if (captured && !lock && constraints)
        lock = zwp_pointer_constraints_v1_lock_pointer(constraints, window.surface, pointer, nullptr,
                                                       ZWP_POINTER_CONSTRAINTS_V1_LIFETIME_PERSISTENT);
    if (!captured && lock) {
        // It returns in the middle of the window.
        zwp_locked_pointer_v1_set_cursor_position_hint(lock, wl_fixed_from_int(logical[0] / 2), wl_fixed_from_int(logical[1] / 2));
        wl_surface_commit(window.surface);
        zwp_locked_pointer_v1_destroy(lock);
        lock = nullptr;
    }
    if (captured) wl_pointer_set_cursor(pointer, entered, nullptr, 0, 0);
    else if (shape) wp_cursor_shape_device_v1_set_shape(shape, entered, WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_DEFAULT);
}

static void on_motion(void *, struct wl_pointer *, uint32_t, wl_fixed_t x, wl_fixed_t y) {
    if (captured) return;
    tell((Event){EVENT_POINT, .x = wl_fixed_to_double(x) * window.size[0] / logical[0],
                 .y = wl_fixed_to_double(y) * window.size[1] / logical[1]});
}

static void on_enter(void *data, struct wl_pointer *of, uint32_t serial, struct wl_surface *, wl_fixed_t x, wl_fixed_t y) {
    entered = serial;
    hold();
    on_motion(data, of, 0, x, y);
}

static void on_turn(void *, struct zwp_relative_pointer_v1 *, uint32_t, uint32_t, wl_fixed_t, wl_fixed_t, wl_fixed_t x, wl_fixed_t y) {
    if (captured) tell((Event){EVENT_TURN, .x = wl_fixed_to_double(x), .y = wl_fixed_to_double(y)});
}

static void on_button(void *, struct wl_pointer *, uint32_t, uint32_t, uint32_t button, uint32_t state) {
    tell((Event){EVENT_BUTTON, .code = button, .state = state});
}

static void on_axis(void *, struct wl_pointer *, uint32_t, uint32_t axis, wl_fixed_t by) {
    if (axis == WL_POINTER_AXIS_VERTICAL_SCROLL) slide += wl_fixed_to_double(by);
}

static void on_step(void *, struct wl_pointer *, uint32_t axis, int32_t by) {
    if (axis == WL_POINTER_AXIS_VERTICAL_SCROLL) wheel += by / 120.0;
}

/// A wheel reports both its steps and the distance they stand for.
static void on_frame(void *, struct wl_pointer *) {
    constexpr double PIXELS_PER_NOTCH = 50;
    double notches = wheel != 0 ? wheel : slide * scale / 120 / PIXELS_PER_NOTCH;
    wheel = slide = 0;
    if (notches != 0) tell((Event){EVENT_SCROLL, .y = -notches});
}

static const struct wl_pointer_listener POINTER = {
    .enter = on_enter, .leave = IGNORE, .motion = on_motion, .button = on_button, .axis = on_axis, .frame = on_frame, .axis_source = IGNORE,
    .axis_stop = IGNORE, .axis_discrete = IGNORE, .axis_value120 = on_step};
static const struct zwp_relative_pointer_v1_listener RELATIVE = {on_turn};

// Keyboard

static void on_keymap(void *, struct wl_keyboard *, uint32_t, int32_t file, uint32_t size) {
    char *text = mmap(nullptr, size, PROT_READ, MAP_PRIVATE, file, 0);
    close(file);
    if (text == MAP_FAILED) return;
    xkb_state_unref(layout);
    xkb_keymap_unref(keymap);
    keymap = xkb_keymap_new_from_string(xkb, text, XKB_KEYMAP_FORMAT_TEXT_V1, 0);
    layout = keymap ? xkb_state_new(keymap) : nullptr;
    munmap(text, size);
}

/// The character that a press types, after any accent before it. Control characters are left out.
static uint32_t typed(uint32_t key, bool again) {
    if (!layout) return 0;
    xkb_keysym_t symbol = xkb_state_key_get_one_sym(layout, key + 8);
    uint32_t text = xkb_state_key_get_utf32(layout, key + 8);
    if (compose && !again && xkb_compose_state_feed(compose, symbol) == XKB_COMPOSE_FEED_ACCEPTED) {
        switch (xkb_compose_state_get_status(compose)) {
            case XKB_COMPOSE_COMPOSED: text = xkb_keysym_to_utf32(xkb_compose_state_get_one_sym(compose)); break;
            case XKB_COMPOSE_COMPOSING:
            case XKB_COMPOSE_CANCELLED: text = 0; break;
            case XKB_COMPOSE_NOTHING: break;
        }
    }
    return text < 0x20 || (text >= 0x7F && text < 0xA0) ? 0 : text;
}

static void on_key(void *, struct wl_keyboard *, uint32_t, uint32_t, uint32_t key, uint32_t state) {
    tell((Event){EVENT_KEY, .code = key, .state = state, .text = state ? typed(key, false) : 0});
    if (!state && key == repeat.key) repeat.next = 0;
    if (state && repeat.rate && keymap && xkb_keymap_key_repeats(keymap, key + 8)) {
        repeat.key = key;
        repeat.next = milliseconds() + repeat.delay;
    }
}

static void on_modifiers(void *, struct wl_keyboard *, uint32_t, uint32_t held, uint32_t latched, uint32_t locked, uint32_t group) {
    if (layout) xkb_state_update_mask(layout, held, latched, locked, 0, 0, group);
}

static void on_repeat(void *, struct wl_keyboard *, int32_t rate, int32_t delay) {
    repeat.rate = rate;
    repeat.delay = delay;
}

static void on_focus(void *, struct wl_keyboard *, uint32_t, struct wl_surface *, struct wl_array *) {
    tell((Event){EVENT_FOCUS, .state = 1});
}

static void on_blur(void *, struct wl_keyboard *, uint32_t, struct wl_surface *) {
    repeat.next = 0;
    tell((Event){EVENT_FOCUS, .state = 0});
}

static const struct wl_keyboard_listener KEYBOARD = {on_keymap, on_focus, on_blur, on_key, on_modifiers, on_repeat};

static void on_seat(void *, struct wl_seat *, uint32_t holds) {
    if (holds & WL_SEAT_CAPABILITY_KEYBOARD && !keyboard) {
        keyboard = wl_seat_get_keyboard(seat);
        wl_keyboard_add_listener(keyboard, &KEYBOARD, nullptr);
    }
    if (holds & WL_SEAT_CAPABILITY_POINTER && !pointer) {
        pointer = wl_seat_get_pointer(seat);
        wl_pointer_add_listener(pointer, &POINTER, nullptr);
        if (relatives)
            zwp_relative_pointer_v1_add_listener(zwp_relative_pointer_manager_v1_get_relative_pointer(relatives, pointer), &RELATIVE,
                                                 nullptr);
        if (shapes) shape = wp_cursor_shape_manager_v1_get_pointer(shapes, pointer);
        hold();
    }
}

// The window

static void on_global(void *, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
#define TAKE(global, type, newest) \
    if (!strcmp(interface, type##_interface.name)) \
        global = wl_registry_bind(registry, name, &type##_interface, version < newest ? version : newest);
    TAKE(compositor, wl_compositor, 4)
    TAKE(seat, wl_seat, 8)
    TAKE(shell, xdg_wm_base, 6)
    TAKE(viewporter, wp_viewporter, 1)
    TAKE(scales, wp_fractional_scale_manager_v1, 1)
    TAKE(shapes, wp_cursor_shape_manager_v1, 1)
    TAKE(decorations, zxdg_decoration_manager_v1, 1)
    TAKE(constraints, zwp_pointer_constraints_v1, 1)
    TAKE(relatives, zwp_relative_pointer_manager_v1, 1)
#undef TAKE
    if (!strcmp(interface, wl_output_interface.name) && screen_count < COUNT(screens)) {
        static const struct wl_output_listener OUTPUT = {.geometry = on_turned, .mode = on_mode};
        struct wl_output *output = wl_registry_bind(registry, name, &wl_output_interface, 1);
        screens[screen_count].output = output;
        wl_output_add_listener(output, &OUTPUT, (void *)(size_t)screen_count++);
    }
}

static void alive(int result) {
    if (result < 0) die("lost the Wayland display");
}

void window_open(uint32_t width, uint32_t height, bool decorated, bool fullscreen) {
    if (!(window.display = wl_display_connect(nullptr))) die("no Wayland display");
    struct wl_registry *registry = wl_display_get_registry(window.display);
    static const struct wl_registry_listener REGISTRY = {on_global, IGNORE};
    wl_registry_add_listener(registry, &REGISTRY, nullptr);
    alive(wl_display_roundtrip(window.display));
    if (!compositor || !shell || !viewporter || !seat) die("the Wayland compositor lacks xdg-shell, viewporter or a seat");
    xkb = xkb_context_new(0);
    const char *locale = setlocale(LC_CTYPE, "");
    struct xkb_compose_table *accents = xkb_compose_table_new_from_locale(xkb, locale ? locale : "C", 0);
    if (accents) compose = xkb_compose_state_new(accents, 0);

    window.surface = wl_compositor_create_surface(compositor);
    static const struct wl_surface_listener SHOWN = {.enter = on_screen, .leave = IGNORE};
    wl_surface_add_listener(window.surface, &SHOWN, nullptr);
    viewport = wp_viewporter_get_viewport(viewporter, window.surface);
    static const struct wp_fractional_scale_v1_listener SCALE = {on_scale};
    static const struct xdg_wm_base_listener SHELL = {on_ping};
    static const struct xdg_surface_listener SURFACE_EVENTS = {on_surface};
    static const struct xdg_toplevel_listener TOPLEVEL = {on_toplevel, on_close, IGNORE, IGNORE};
    static const struct wl_seat_listener SEAT = {on_seat, IGNORE};
    if (scales)
        wp_fractional_scale_v1_add_listener(wp_fractional_scale_manager_v1_get_fractional_scale(scales, window.surface), &SCALE, nullptr);
    xdg_wm_base_add_listener(shell, &SHELL, nullptr);
    wl_seat_add_listener(seat, &SEAT, nullptr);
    struct xdg_surface *role = xdg_wm_base_get_xdg_surface(shell, window.surface);
    xdg_surface_add_listener(role, &SURFACE_EVENTS, nullptr);
    toplevel = xdg_surface_get_toplevel(role);
    xdg_toplevel_add_listener(toplevel, &TOPLEVEL, nullptr);
    xdg_toplevel_set_app_id(toplevel, "orogen");
    xdg_toplevel_set_title(toplevel, "Orogen");
    if (decorations)
        zxdg_toplevel_decoration_v1_set_mode(zxdg_decoration_manager_v1_get_toplevel_decoration(decorations, toplevel),
                                             decorated ? ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE :
                                                         ZXDG_TOPLEVEL_DECORATION_V1_MODE_CLIENT_SIDE);
    if (fullscreen) xdg_toplevel_set_fullscreen(toplevel, nullptr);
    choose(width, height);
    wl_surface_commit(window.surface);
    while (!configured) alive(wl_display_roundtrip(window.display));
}

size_t window_poll(Event *out, size_t capacity, uint32_t wait) {
    while (wl_display_prepare_read(window.display)) alive(wl_display_dispatch_pending(window.display));
    wl_display_flush(window.display);
    if (event_count) wait = 0;
    if (poll(&(struct pollfd){wl_display_get_fd(window.display), POLLIN}, 1, wait) > 0) alive(wl_display_read_events(window.display));
    else wl_display_cancel_read(window.display);
    alive(wl_display_dispatch_pending(window.display));
    for (int64_t now = milliseconds(); repeat.next && repeat.next <= now; repeat.next += 1000 / repeat.rate)
        tell((Event){EVENT_KEY, .code = repeat.key, .state = 2, .text = typed(repeat.key, true)});
    size_t count = event_count < capacity ? event_count : capacity;
    memcpy(out, events, count * sizeof *out);
    event_count -= count;
    memmove(events, events + count, event_count * sizeof *events);
    return count;
}

void window_resize(uint32_t width, uint32_t height) {
    if (window.size[0] != width || window.size[1] != height) choose(width, height);
}

bool window_screen(uint32_t size[2]) {
    int32_t *of = screens[screen].size;
    size[0] = of[screens[screen].upright];
    size[1] = of[!screens[screen].upright];
    return filling;
}

void window_resolve(uint32_t to) {
    uint32_t size[2];
    rows = to;
    if (window_screen(size)) follow();
    else if (rows && size[1]) choose((size[0] * rows / size[1] + 1) & ~1u, rows);
}

void window_capture(bool on) {
    captured = on;
    hold();
}

void window_fullscreen(bool on) {
    if (on) xdg_toplevel_set_fullscreen(toplevel, nullptr);
    else xdg_toplevel_unset_fullscreen(toplevel);
}

void window_title(const char *text, size_t bytes) {
    char title[1024];
    snprintf(title, sizeof title, "%.*s", (int)bytes, text);
    xdg_toplevel_set_title(toplevel, title);
}
