// SPDX-License-Identifier: GPL-3.0-or-later
// M53 r1 F2's room test client: an X11 window via Xwayland that reads the
// clipboard once it has the keyboard focus.
//
// usage: m53x11
//
// Maps a small managed X11 window, waits for FocusIn (Mango/Mango's Xwayland
// focusing it), then asks the CLIPBOARD selection for UTF8_STRING (falling
// back to STRING) and prints "got:<text>". Exits 1 if it never gets focus or
// the selection is refused.
#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int wait_for_event(Display *d, Window w, int type, XEvent *out, int timeout_ms) {
	for (int waited = 0; waited < timeout_ms; waited += 10) {
		while (XPending(d) > 0) {
			XNextEvent(d, out);
			if (out->type == type
					&& (type == SelectionNotify
						? out->xselection.requestor == w
						: out->xany.window == w)) {
				return 0;
			}
		}
		usleep(10000);
	}
	return -1;
}

int main(void) {
	Display *d = XOpenDisplay(NULL);
	if (!d) {
		fprintf(stderr, "no X display\n");
		return 1;
	}
	int screen = DefaultScreen(d);
	Window root = RootWindow(d, screen);
	XSetWindowAttributes attrs = {
		.event_mask = FocusChangeMask | PropertyChangeMask,
		.background_pixel = WhitePixel(d, screen),
		.border_pixel = BlackPixel(d, screen),
	};
	Window w = XCreateWindow(d, root, 200, 150, 320, 200, 1,
			CopyFromParent, InputOutput, CopyFromParent,
			CWEventMask | CWBackPixel | CWBorderPixel, &attrs);
	if (!w) {
		fprintf(stderr, "couldn't make the window\n");
		return 1;
	}
	XStoreName(d, w, "M53X11");
	XClassHint class = {.res_name = "m53x11", .res_class = "M53X11"};
	XSetClassHint(d, w, &class);
	XWMHints hints = {.flags = InputHint | StateHint, .input = True, .initial_state = NormalState};
	XSetWMHints(d, w, &hints);
	XSizeHints size = {.flags = PMinSize | PMaxSize, .min_width = 320, .max_width = 320,
		.min_height = 200, .max_height = 200};
	XSetWMNormalHints(d, w, &size);
	XMapWindow(d, w);
	XFlush(d);

	XEvent ev;
	if (wait_for_event(d, w, FocusIn, &ev, 6000) != 0) {
		fprintf(stderr, "no focus\n");
		return 1;
	}
	fprintf(stderr, "focused\n");

	Atom clipboard = XInternAtom(d, "CLIPBOARD", False);
	Atom utf8 = XInternAtom(d, "UTF8_STRING", False);
	Atom string = XInternAtom(d, "STRING", False);
	Atom property = XInternAtom(d, "M53_CLIP", False);
	Atom targets[2] = {utf8, string};
	int ok = 0;
	for (int attempt = 0; attempt < 2 && !ok; attempt++) {
		XConvertSelection(d, clipboard, targets[attempt], property, w, CurrentTime);
		XFlush(d);
		if (wait_for_event(d, w, SelectionNotify, &ev, 5000) != 0) {
			fprintf(stderr, "the selection didn't answer\n");
			return 1;
		}
		if (ev.xselection.property == None) {
			continue;
		}
		Atom type;
		int format;
		unsigned long nitems, after;
		unsigned char *data = NULL;
		if (XGetWindowProperty(d, w, property, 0, 1024, True, AnyPropertyType,
				&type, &format, &nitems, &after, &data) != Success) {
			continue;
		}
		if (!data) {
			continue;
		}
		char text[4096];
		size_t n = nitems < sizeof(text) - 1 ? nitems : sizeof(text) - 1;
		memcpy(text, data, n);
		text[n] = '\0';
		XFree(data);
		for (size_t i = 0; i < n; i++) {
			if (text[i] == '\n' || text[i] == '\r') {
				text[i] = ' ';
			}
		}
		printf("got:%s\n", text);
		fflush(stdout);
		ok = 1;
	}
	if (!ok) {
		fprintf(stderr, "refused\n");
		return 1;
	}
	XDestroyWindow(d, w);
	XCloseDisplay(d);
	return 0;
}
