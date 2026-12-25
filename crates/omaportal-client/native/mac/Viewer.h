#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// What the viewer needs from macOS that only Objective-C can ask for. No
// objects, Rust values, exceptions or unwinding cross this boundary. Pointers
// are borrowed for the call. Strings are NUL-terminated UTF-8 and never null.
// Whatever returns a pointer says who frees it.

// Native entry points
// Any thread, but only one at a time for each decoder. Units come one after the
// other, each behind its length in four bytes. A decoder knows one kind of
// picture, which the parameter sets describe. It is null if this Mac can't
// decode that. color is an SDL_Colorspace.
void *omaportal_decoder(bool hevc, bool hardware, const uint8_t *sets, size_t length, uint32_t *color);
void omaportal_decoder_free(void *decoder);
// Waits for the picture. Null if there is none, and then why.
void *omaportal_decode(void *decoder, const uint8_t *units, size_t length, int32_t *why);
// A picture is a CVPixelBuffer that counts who keeps it.
void omaportal_picture_keep(void *picture);
void omaportal_picture_free(void *picture);
void omaportal_picture_size(void *picture, int32_t *width, int32_t *height);
bool omaportal_picture_copy(void *picture, void *texture);
// Main thread. The numbers in a picture mean what they do on the web.
void omaportal_layer(void *layer);

// Any thread. A pasteboard is an object that has to be freed: the one of all
// apps, or a new one that nobody else knows. Lists and contents are for free().
void *omaportal_board(bool everybody);
void omaportal_board_free(void *board);
// Counts whatever was copied since the Mac started.
int64_t omaportal_board_changes(void *board);
// The names of its formats, one per line. They say nothing about the contents.
uint8_t *omaportal_board_formats(void *board, size_t *length);
// What to paste: 'F' and paths that each end in a NUL, 'I' and a PNG, or 'T' and
// text. Null if it holds something else.
uint8_t *omaportal_board_read(void *board, uint8_t *kind, size_t *length);
// Takes the same. The mark is a format without contents, for whoever knows it.
bool omaportal_board_write(void *board, uint8_t kind, const uint8_t *data, size_t length,
                           const char *mark);

// Main thread. An item in the menu bar that shows what the standard input says,
// until that ends. Returns never. The program is the one that a menu entry runs.
void omaportal_tray(const char *program);

// Main thread. Windows are those of AppKit.
void omaportal_menu(void);
void omaportal_hide(void);
// Brings a window to the front that just opened. If it isn't the first of its app, it only
// goes there if the process that started this one is in front.
void omaportal_front(void *window, bool first);
// Bounces the folder with downloads in the Dock.
void omaportal_saved(const char *path);
// Calls omaportal_scrolled until it is freed.
void *omaportal_scrolls(void *window, void *context);
void omaportal_scrolls_free(void *scrolls);
// Lets a drag of files begin that left the window, with a picture beside the
// pointer. Takes over the context, unless no button is down anymore.
bool omaportal_drag(void *window, const uint8_t *pixels, int32_t width, int32_t height, int32_t stride,
                    void *context);

// Rust callbacks
// Main thread. phase: 0 for a wheel, 1 for fingers that move, 2 when they leave,
// 3 when they rest, and 4 if they never meant to scroll. Up and right are
// positive, in steps of a wheel.
void omaportal_scrolled(void *context, uint8_t phase, double up, double right, double seconds);
// Any thread. Waits for the files, and returns their addresses on lines that
// somebody has to free. Null if there are none.
uint8_t *omaportal_dragged(void *context, size_t *length);
// Whether it wouldn't have to wait.
bool omaportal_drag_ready(void *context);
// The drag ended, perhaps where it began. The next one ends its context.
void omaportal_dropped(void *context, bool back);
void omaportal_drag_gone(void *context);
