/* Keep a pointer capability on a headless Sway seat so swaymsg can inject clicks.
 * Only create_virtual_pointer (version 1, opcode 0) is needed. The connection
 * owns the pointer and Sway removes it when this process exits.
 */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wayland-client.h>

static const struct wl_interface pointer_interface = {
    .name = "zwlr_virtual_pointer_v1",
    .version = 1,
};

static const struct wl_interface *create_types[] = {
    &wl_seat_interface,
    &pointer_interface,
};

static const struct wl_message manager_requests[] = {
    {"create_virtual_pointer", "?on", create_types},
};

static const struct wl_interface manager_interface = {
    .name = "zwlr_virtual_pointer_manager_v1",
    .version = 1,
    .method_count = 1,
    .methods = manager_requests,
};

static void register_global(void *data, struct wl_registry *registry,
                            uint32_t name, const char *interface, uint32_t version) {
    struct wl_proxy **manager = data;
    if (version >= 1 && strcmp(interface, manager_interface.name) == 0) {
        *manager = wl_registry_bind(registry, name, &manager_interface, 1);
    }
}

int main(void) {
    struct wl_display *display = wl_display_connect(NULL);
    struct wl_proxy *manager = NULL;
    static const struct wl_registry_listener listener = {.global = register_global};
    if (display == NULL) {
        fputs("Could not connect to the private Wayland display\n", stderr);
        return 1;
    }
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &listener, &manager);
    if (wl_display_roundtrip(display) < 0 || manager == NULL) {
        fputs("Virtual pointer manager is unavailable\n", stderr);
        wl_display_disconnect(display);
        return 1;
    }
    wl_registry_destroy(registry);
    struct wl_proxy *pointer = wl_proxy_marshal_flags(manager, 0, &pointer_interface, 1, 0,
                                                      NULL, NULL);
    if (pointer == NULL) {
        fputs("Could not create the virtual pointer\n", stderr);
        wl_display_disconnect(display);
        return 1;
    }
    while (wl_display_dispatch(display) >= 0) {
    }
    wl_display_disconnect(display);
    return 0;
}
