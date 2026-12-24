// SPDX-License-Identifier: GPL-3.0-or-later
// M53 r1 F2's room test client: draw one layer surface over other windows
// with zwlr_layer_shell_v1.
//
// usage: m53lay
//
// Exit 0: the compositor took the layer surface — drawing over other windows
// is what an On room may always do. A message and exit 1: the manager is not
// there, the surface was refused, or it never came up.
#define _GNU_SOURCE
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/mman.h>
#include <wayland-client.h>
#include "wlr-layer-shell-unstable-v1.h"

#define W 64
#define H 64

static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct zwlr_layer_shell_v1 *shell;
static struct zwlr_layer_surface_v1 *layer;
static int configured;
static uint32_t configure_serial;
static int closed_by_server;

static void layer_configure(void *data, struct zwlr_layer_surface_v1 *ls,
		uint32_t serial, uint32_t width, uint32_t height) {
	(void) data;
	(void) ls;
	(void) width;
	(void) height;
	configured = 1;
	configure_serial = serial;
}

static void layer_closed(void *data, struct zwlr_layer_surface_v1 *ls) {
	(void) data;
	(void) ls;
	closed_by_server = 1;
}

static const struct zwlr_layer_surface_v1_listener layer_listener = {
	.configure = layer_configure,
	.closed = layer_closed,
};

static void registry_global(void *data, struct wl_registry *registry, uint32_t name,
		const char *interface, uint32_t version) {
	(void) data;
	if (strcmp(interface, wl_compositor_interface.name) == 0) {
		compositor = wl_registry_bind(registry, name, &wl_compositor_interface,
				version < 4 ? version : 4);
	} else if (strcmp(interface, wl_shm_interface.name) == 0) {
		shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
	} else if (strcmp(interface, zwlr_layer_shell_v1_interface.name) == 0) {
		shell = wl_registry_bind(registry, name, &zwlr_layer_shell_v1_interface,
				version < 1 ? version : 1);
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

// Dispatch until `done` or a timeout, so a compositor that never answers
// fails the test instead of hanging it.
static int wait_for(struct wl_display *display, int (*done)(void), int timeout_ms) {
	int fd = wl_display_get_fd(display);
	int elapsed = 0;
	while (!done() && elapsed < timeout_ms) {
		if (wl_display_flush(display) < 0) {
			return -1;
		}
		struct pollfd pfd = {.fd = fd, .events = POLLIN};
		int r = poll(&pfd, 1, 100);
		if (r < 0) {
			return -1;
		}
		elapsed += 100;
		if (pfd.revents & POLLIN) {
			if (wl_display_dispatch(display) < 0) {
				return -1;
			}
		}
	}
	return done() ? 0 : -1;
}

static int is_configured(void) {
	return configured || closed_by_server;
}

int main(void) {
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
	if (!shell || !compositor || !shm) {
		fprintf(stderr, "no layer shell\n");
		return 1;
	}
	struct wl_surface *surface = wl_compositor_create_surface(compositor);
	layer = zwlr_layer_shell_v1_get_layer_surface(
			shell, surface, NULL, ZWLR_LAYER_SHELL_V1_LAYER_OVERLAY, "m53-room-test");
	zwlr_layer_surface_v1_add_listener(layer, &layer_listener, NULL);
	zwlr_layer_surface_v1_set_size(layer, W, H);
	// First commit, without a buffer: the compositor answers with a configure.
	wl_surface_commit(surface);
	if (wait_for(display, is_configured, 5000) < 0) {
		fprintf(stderr, "the layer surface was never configured\n");
		return 1;
	}
	if (closed_by_server) {
		fprintf(stderr, "the layer surface was closed\n");
		return 1;
	}
	zwlr_layer_surface_v1_ack_configure(layer, configure_serial);

	int fd = memfd_create("buffer", 0);
	if (fd < 0) {
		perror("memfd_create");
		return 1;
	}
	size_t size = (size_t) W * H * 4;
	if (ftruncate(fd, size) != 0) {
		perror("ftruncate");
		return 1;
	}
	uint32_t *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	if (pixels == MAP_FAILED) {
		perror("mmap");
		return 1;
	}
	memset(pixels, 0x808080ff, size);
	struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, size);
	struct wl_buffer *buffer =
			wl_shm_pool_create_buffer(pool, 0, W, H, W * 4, WL_SHM_FORMAT_ARGB8888);
	wl_surface_attach(surface, buffer, 0, 0);
	wl_surface_commit(surface);
	// Let the compositor take the mapped surface; a refusal breaks the link.
	if (wait_for(display, is_configured, 2000) < 0 && !closed_by_server) {
		// A second configure is normal; only a broken link is not.
		if (wl_display_roundtrip(display) < 0) {
			fprintf(stderr, "the layer surface was refused\n");
			return 1;
		}
	}
	zwlr_layer_surface_v1_destroy(layer);
	wl_buffer_destroy(buffer);
	wl_shm_pool_destroy(pool);
	wl_surface_destroy(surface);
	close(fd);
	if (wl_display_roundtrip(display) < 0) {
		fprintf(stderr, "the display didn't answer\n");
		return 1;
	}
	return 0;
}
