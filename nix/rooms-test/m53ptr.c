// SPDX-License-Identifier: GPL-3.0-or-later
// M53 r1 F2's room test client: one click through zwlr_virtual_pointer_v1.
//
// usage: m53ptr [X Y]   (the middle of a 1280x800 layout by default)
//
// Moves the pointer absolutely, then presses and releases the left button.
// Exit 0: the manager was there and the click was sent. A message and
// exit 1: the manager is not there — what an On room without `typing` gets.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <linux/input-event-codes.h>
#include <wayland-client.h>
#include "wlr-virtual-pointer-unstable-v1.h"

static struct wl_seat *seat;
static struct zwlr_virtual_pointer_manager_v1 *vpm;

static void registry_global(void *data, struct wl_registry *registry, uint32_t name,
		const char *interface, uint32_t version) {
	(void) data;
	if (strcmp(interface, wl_seat_interface.name) == 0) {
		seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
	} else if (strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name) == 0) {
		vpm = wl_registry_bind(registry, name,
				&zwlr_virtual_pointer_manager_v1_interface, version < 1 ? version : 1);
	}
}

static void registry_global_remove(void *data, struct wl_registry *registry, uint32_t name) {
	(void) data;
	(void) registry;
	(void) name;
}

static const struct wl_registry_listener registry_listener = {
	.global = registry_global,
	.global_remove = registry_global_remove,
};

int main(int argc, char **argv) {
	int32_t x = argc > 1 ? atoi(argv[1]) : 640;
	int32_t y = argc > 2 ? atoi(argv[2]) : 400;
	struct wl_display *display = wl_display_connect(NULL);
	if (!display) {
		fprintf(stderr, "no display\n");
		return 1;
	}
	struct wl_registry *registry = wl_display_get_registry(display);
	wl_registry_add_listener(registry, &registry_listener, NULL);
	if (wl_display_roundtrip(display) < 0 || wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the display didn't answer\n");
		return 1;
	}
	if (!vpm || !seat) {
		fprintf(stderr, "no virtual pointer\n");
		return 1;
	}
	struct zwlr_virtual_pointer_v1 *pointer =
			zwlr_virtual_pointer_manager_v1_create_virtual_pointer(vpm, seat);
	zwlr_virtual_pointer_v1_motion_absolute(pointer, 1000, x, y, 1280, 800);
	zwlr_virtual_pointer_v1_frame(pointer);
	if (wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the move was refused\n");
		return 1;
	}
	zwlr_virtual_pointer_v1_button(pointer, 1000, BTN_LEFT,
			WL_POINTER_BUTTON_STATE_PRESSED);
	zwlr_virtual_pointer_v1_frame(pointer);
	if (wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the press was refused\n");
		return 1;
	}
	zwlr_virtual_pointer_v1_button(pointer, 1050, BTN_LEFT,
			WL_POINTER_BUTTON_STATE_RELEASED);
	zwlr_virtual_pointer_v1_frame(pointer);
	if (wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the release was refused\n");
		return 1;
	}
	usleep(100000);
	zwlr_virtual_pointer_v1_destroy(pointer);
	wl_display_roundtrip(display);
	return 0;
}
