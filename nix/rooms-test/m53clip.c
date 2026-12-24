// SPDX-License-Identifier: GPL-3.0-or-later
// M53 r1 F2's room test client: a Wayland window that reads the clipboard
// once it has the keyboard focus.
//
// usage: m53clip
//
// Opens a small xdg_toplevel window, waits for the keyboard to enter it (the
// window is in front), then reads the ordinary Wayland clipboard
// (wl_data_device) and prints "clip:<text>". Exits 1 with a message if the
// window never gets focus or the clipboard has no text.
#define _GNU_SOURCE
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include "xdg-shell.h"

#define W 320
#define H 200

static struct wl_display *display;
static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct wl_seat *seat;
static struct wl_data_device_manager *ddm;
static struct xdg_wm_base *wm;
static struct wl_surface *surface;
static struct xdg_surface *xdg_surface;
static struct xdg_toplevel *toplevel;
static struct wl_data_device *data_device;
static struct wl_keyboard *keyboard;
static struct wl_data_offer *offer;
static int configured;
static int have_focus;
static int have_mime;
static char mime[128];

static long now_ms(void) {
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1000L + t.tv_nsec / 1000000L;
}

static void keyboard_keymap(void *data, struct wl_keyboard *k, uint32_t format, int fd, uint32_t size);
static void keyboard_enter(void *data, struct wl_keyboard *k, uint32_t serial,
		struct wl_surface *s, struct wl_array *keys);
static void keyboard_leave(void *data, struct wl_keyboard *k, uint32_t serial,
		struct wl_surface *s);
static void keyboard_key(void *data, struct wl_keyboard *k, uint32_t serial,
		uint32_t time, uint32_t key, uint32_t state);
static void keyboard_modifiers(void *data, struct wl_keyboard *k, uint32_t serial,
		uint32_t dep, uint32_t lat, uint32_t locked, uint32_t group);
static void keyboard_repeat(void *data, struct wl_keyboard *k, int32_t rate, int32_t delay);

static const struct wl_keyboard_listener keyboard_listener = {
	.keymap = keyboard_keymap,
	.enter = keyboard_enter,
	.leave = keyboard_leave,
	.key = keyboard_key,
	.modifiers = keyboard_modifiers,
	.repeat_info = keyboard_repeat,
};

static void seat_caps(void *data, struct wl_seat *s, uint32_t caps) {
	(void) data;
	if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !keyboard) {
		keyboard = wl_seat_get_keyboard(s);
		wl_keyboard_add_listener(keyboard, &keyboard_listener, NULL);
	}
}

static const struct wl_seat_listener seat_listener = {
	.capabilities = seat_caps,
	.name = NULL,
};

static void registry_global(void *data, struct wl_registry *registry, uint32_t name,
		const char *interface, uint32_t version) {
	(void) data;
	if (strcmp(interface, wl_compositor_interface.name) == 0) {
		compositor = wl_registry_bind(registry, name, &wl_compositor_interface,
				version < 4 ? version : 4);
	} else if (strcmp(interface, wl_shm_interface.name) == 0) {
		shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
	} else if (strcmp(interface, wl_seat_interface.name) == 0) {
		seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
		wl_seat_add_listener(seat, &seat_listener, NULL);
	} else if (strcmp(interface, wl_data_device_manager_interface.name) == 0) {
		ddm = wl_registry_bind(registry, name, &wl_data_device_manager_interface, 1);
	} else if (strcmp(interface, xdg_wm_base_interface.name) == 0) {
		wm = wl_registry_bind(registry, name, &xdg_wm_base_interface, 1);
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

static void offer_mime(void *data, struct wl_data_offer *o, const char *type) {
	(void) data;
	(void) o;
	if (strstr(type, "text/plain") != NULL && !have_mime) {
		snprintf(mime, sizeof(mime), "%s", type);
		have_mime = 1;
	}
}

static void offer_source_actions(void *data, struct wl_data_offer *o, uint32_t actions) {
	(void) data;
	(void) o;
	(void) actions;
}

static void offer_action(void *data, struct wl_data_offer *o, uint32_t action) {
	(void) data;
	(void) o;
	(void) action;
}

static const struct wl_data_offer_listener offer_listener = {
	.offer = offer_mime,
	.source_actions = offer_source_actions,
	.action = offer_action,
};

static void device_offer(void *data, struct wl_data_device *d, struct wl_data_offer *o) {
	(void) data;
	(void) d;
	/* The protocol sends data_offer before selection and the offer's events
	 * can arrive before selection, so add the listener here and never twice. */
	if (o) {
		wl_data_offer_add_listener(o, &offer_listener, NULL);
	}
}

static void device_selection(void *data, struct wl_data_device *d, struct wl_data_offer *o) {
	(void) data;
	(void) d;
	offer = o;
}

static const struct wl_data_device_listener device_listener = {
	.data_offer = device_offer,
	.selection = device_selection,
};

static void keyboard_keymap(void *data, struct wl_keyboard *k, uint32_t format, int fd, uint32_t size) {
	(void) data;
	(void) k;
	(void) format;
	(void) size;
	close(fd);
}

static void keyboard_enter(void *data, struct wl_keyboard *k, uint32_t serial,
		struct wl_surface *s, struct wl_array *keys) {
	(void) data;
	(void) k;
	(void) serial;
	(void) s;
	(void) keys;
	have_focus = 1;
}

static void keyboard_leave(void *data, struct wl_keyboard *k, uint32_t serial,
		struct wl_surface *s) {
	(void) data;
	(void) k;
	(void) serial;
	(void) s;
	have_focus = 0;
}

static void keyboard_key(void *data, struct wl_keyboard *k, uint32_t serial,
		uint32_t time, uint32_t key, uint32_t state) {
	(void) data;
	(void) k;
	(void) serial;
	(void) time;
	(void) key;
	(void) state;
}

static void keyboard_modifiers(void *data, struct wl_keyboard *k, uint32_t serial,
		uint32_t dep, uint32_t lat, uint32_t locked, uint32_t group) {
	(void) data;
	(void) k;
	(void) serial;
	(void) dep;
	(void) lat;
	(void) locked;
	(void) group;
}

static void keyboard_repeat(void *data, struct wl_keyboard *k, int32_t rate, int32_t delay) {
	(void) data;
	(void) k;
	(void) rate;
	(void) delay;
}

static void wm_ping(void *data, struct xdg_wm_base *base, uint32_t serial) {
	(void) data;
	xdg_wm_base_pong(base, serial);
}

static const struct xdg_wm_base_listener wm_listener = {
	.ping = wm_ping,
};

static void xdg_surface_configure(void *data, struct xdg_surface *s, uint32_t serial) {
	(void) data;
	xdg_surface_ack_configure(s, serial);
	if (!configured) {
		configured = 1;
		int fd = memfd_create("m53clip", 0);
		if (fd < 0) {
			perror("memfd_create");
			exit(1);
		}
		size_t size = (size_t) W * H * 4;
		if (ftruncate(fd, size) != 0) {
			perror("ftruncate");
			exit(1);
		}
		uint32_t *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		if (pixels == MAP_FAILED) {
			perror("mmap");
			exit(1);
		}
		memset(pixels, 0x3050c0ff, size);
		struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, size);
		struct wl_buffer *buffer = wl_shm_pool_create_buffer(pool, 0, W, H, W * 4,
				WL_SHM_FORMAT_ARGB8888);
		wl_surface_attach(surface, buffer, 0, 0);
		wl_surface_damage(surface, 0, 0, W, H);
		wl_surface_commit(surface);
		/* Keep pool/buffer/fd alive until the compositor received them;
		 * process exit releases them. */
	}
}

static const struct xdg_surface_listener xdg_surface_listener = {
	.configure = xdg_surface_configure,
};

static void toplevel_configure(void *data, struct xdg_toplevel *t, int32_t w, int32_t h,
		struct wl_array *states) {
	(void) data;
	(void) t;
	(void) w;
	(void) h;
	(void) states;
}

static void toplevel_close(void *data, struct xdg_toplevel *t) {
	(void) data;
	(void) t;
	exit(1);
}

static void toplevel_bounds(void *data, struct xdg_toplevel *t, int32_t w, int32_t h) {
	(void) data;
	(void) t;
	(void) w;
	(void) h;
}

static void toplevel_caps(void *data, struct xdg_toplevel *t, struct wl_array *caps) {
	(void) data;
	(void) t;
	(void) caps;
}

static const struct xdg_toplevel_listener toplevel_listener = {
	.configure = toplevel_configure,
	.close = toplevel_close,
	.configure_bounds = toplevel_bounds,
	.wm_capabilities = toplevel_caps,
};

static int read_clipboard(void) {
	if (!offer || !have_mime) {
		return 1;
	}
	int p[2];
	if (pipe(p) != 0) {
		perror("pipe");
		return 1;
	}
	wl_data_offer_receive(offer, mime, p[1]);
	close(p[1]);
	wl_display_flush(display);
	struct pollfd q = {.fd = p[0], .events = POLLIN};
	if (poll(&q, 1, 2000) <= 0) {
		close(p[0]);
		return 1;
	}
	char buf[4096];
	ssize_t n = read(p[0], buf, sizeof(buf) - 1);
	close(p[0]);
	if (n < 0) {
		return 1;
	}
	buf[n] = '\0';
	/* Keep the output on one line for the test. */
	for (ssize_t i = 0; i < n; i++) {
		if (buf[i] == '\n' || buf[i] == '\r') {
			buf[i] = ' ';
		}
	}
	printf("clip:%s\n", buf);
	fflush(stdout);
	return 0;
}

int main(void) {
	display = wl_display_connect(NULL);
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
	if (!compositor || !shm || !seat || !ddm || !wm) {
		fprintf(stderr, "missing Wayland globals\n");
		return 1;
	}
	xdg_wm_base_add_listener(wm, &wm_listener, NULL);
	data_device = wl_data_device_manager_get_data_device(ddm, seat);
	wl_data_device_add_listener(data_device, &device_listener, NULL);

	surface = wl_compositor_create_surface(compositor);
	xdg_surface = xdg_wm_base_get_xdg_surface(wm, surface);
	xdg_surface_add_listener(xdg_surface, &xdg_surface_listener, NULL);
	toplevel = xdg_surface_get_toplevel(xdg_surface);
	xdg_toplevel_add_listener(toplevel, &toplevel_listener, NULL);
	xdg_toplevel_set_title(toplevel, "M53CLIP");
	xdg_toplevel_set_app_id(toplevel, "m53.clip");
	wl_surface_commit(surface);
	wl_display_flush(display);

	long deadline = now_ms() + 8000;
	int fd = wl_display_get_fd(display);
	while (now_ms() < deadline) {
		while (wl_display_prepare_read(display) != 0) {
			if (wl_display_dispatch_pending(display) < 0) {
				fprintf(stderr, "display error\n");
				return 1;
			}
		}
		if (wl_display_flush(display) < 0) {
			wl_display_cancel_read(display);
			break;
		}
		struct pollfd q = {.fd = fd, .events = POLLIN};
		int r = poll(&q, 1, 100);
		if (r > 0) {
			if (wl_display_read_events(display) < 0) {
				fprintf(stderr, "display error\n");
				return 1;
			}
			wl_display_dispatch_pending(display);
		} else {
			wl_display_cancel_read(display);
		}
		if (configured && have_focus && offer && have_mime) {
			/* Let any remaining offer events arrive. */
			if (wl_display_roundtrip(display) < 0) {
				fprintf(stderr, "display error\n");
				return 1;
			}
			if (read_clipboard() == 0) {
				return 0;
			}
			fprintf(stderr, "couldn't read the clipboard\n");
			return 1;
		}
	}
	if (!have_focus) {
		fprintf(stderr, "no focus\n");
	} else {
		fprintf(stderr, "no clipboard text\n");
	}
	return 1;
}
