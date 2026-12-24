// SPDX-License-Identifier: GPL-3.0-or-later
// M53 r1 F2's room test client: one key through zwp_virtual_keyboard_v1.
//
// usage: m53key [KEYCODE]   (the letter A, 30, by default)
//
// Exit 0: the compositor showed the manager, the keymap was accepted and the
// key was sent. A message and exit 1: the manager is not there — what an On
// room without `typing` gets — or the connection failed.
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/mman.h>
#include <wayland-client.h>
#include "virtual-keyboard-unstable-v1.h"

static struct wl_seat *seat;
static struct zwp_virtual_keyboard_manager_v1 *vkm;

static void registry_global(void *data, struct wl_registry *registry, uint32_t name,
		const char *interface, uint32_t version) {
	(void) data;
	if (strcmp(interface, wl_seat_interface.name) == 0) {
		seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
	} else if (strcmp(interface, zwp_virtual_keyboard_manager_v1_interface.name) == 0) {
		vkm = wl_registry_bind(registry, name,
				&zwp_virtual_keyboard_manager_v1_interface, version < 1 ? version : 1);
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
	uint32_t code = argc > 1 ? (uint32_t) strtoul(argv[1], NULL, 0) : 30;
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
	if (!vkm || !seat) {
		fprintf(stderr, "no virtual keyboard\n");
		return 1;
	}
	struct zwp_virtual_keyboard_v1 *keyboard =
			zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(vkm, seat);
	// A minimal keymap, so the compositor accepts key events.
	static const char keymap[] =
			"xkb_keymap { xkb_keycodes { include \"evdev\" }; "
			"xkb_types { include \"complete\" }; xkb_compat { include \"basic\" }; "
			"xkb_symbols { include \"pc+us\" }; };";
	int fd = memfd_create("keymap", 0);
	if (fd < 0) {
		perror("memfd_create");
		return 1;
	}
	if (ftruncate(fd, sizeof(keymap)) != 0 || write(fd, keymap, sizeof(keymap)) < 0) {
		perror("keymap");
		return 1;
	}
	zwp_virtual_keyboard_v1_keymap(keyboard, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
			fd, sizeof(keymap));
	close(fd);
	if (wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the keymap was refused\n");
		return 1;
	}
	zwp_virtual_keyboard_v1_key(keyboard, 1000, code, WL_KEYBOARD_KEY_STATE_PRESSED);
	if (wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the key press was refused\n");
		return 1;
	}
	zwp_virtual_keyboard_v1_key(keyboard, 1001, code, WL_KEYBOARD_KEY_STATE_RELEASED);
	if (wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the key release was refused\n");
		return 1;
	}
	zwp_virtual_keyboard_v1_destroy(keyboard);
	wl_display_roundtrip(display);
	return 0;
}
