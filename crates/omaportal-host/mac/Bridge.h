#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Omaportal's in-process Rust/macOS ABI. No Objective-C objects, Rust values,
// exceptions or unwinding cross this boundary. All pointers are borrowed only
// for the call. Copy before dispatching asynchronous work. Strings are non-null,
// NUL-terminated UTF-8. Byte spans are read-only and may be null only at length
// zero. Use C bool (never AppKit BOOL), fixed-width IDs and size_t byte counts.

// Native entry points
// Process main thread. A stream worker owns one session. Its state must never
// be shared with the query host or persistent desktop owner.
void omaportalSetup(void);
bool omaportalDesktop(int32_t width, int32_t height);
void omaportalStart(bool mainDisplay, bool bench, int32_t width, int32_t height, int32_t bitrate,
                     bool audio, bool allowed);
void omaportalMirror(const char *bundle, int32_t rate, bool allowed, bool front);
void omaportalWindow(uint32_t window, int32_t pid, int32_t rate, bool allowed);
void omaportalPatternAudio(void);
void omaportalPattern(int32_t width, int32_t height, int32_t rate);
void omaportalRunQueries(void);

// Status can also be read on the serial query worker. Query waits for AppKit,
// so never call it on the main thread. Pass out unchanged to exactly one
// omaportalQueryReply on the calling thread before returning. Native code
// must never dereference, retain, free or send this Rust-owned token to a block.
uint32_t omaportalStatus(void);
bool testInput(void);
// Asks every instance of an app to quit. False if none was there to ask.
bool omaportalQuit(const char *bundle);
void omaportalQuery(const char *kind, uint32_t window, int32_t pid, void *out);
int32_t omaportalUnlockConsole(void);
int32_t omaportalUnlockFinish(uint64_t sessionID);
int32_t omaportalUnlockProbe(uint64_t sessionID, uint64_t displayID);

// The stream's serial input reader owns command ordering and held input.
// Native code marshals UI work to AppKit. muteAudio also sets startup mute.
bool inputFocused(void);
void focusWindow(void);
void admitBlockedWindow(void);
void closeWindow(void);
// Clipboard sharing starts with watchClipboard. Call beginCopy before every
// press and click, so a change that follows counts as the viewer's copy.
void watchClipboard(void);
void beginCopy(void);
// Call followDrag before the left button goes down or up. If files are dragged
// in between, a RECORD_FILES says so, and exportDrag returns true. It sends them
// from a thread of its own, or a RECORD_FILES if that is impossible: one answer
// for each call, in the same order.
void followDrag(bool down);
bool exportDrag(void);
bool importClipboard(const uint8_t *data, size_t length);
// Promise the Linux clipboard to Mac apps, unless something was copied here that
// the viewer hadn't heard of. A change has a number on either side. When an app
// asks, the AppKit thread sends a RECORD_WANTED and waits for provideClipboard,
// longer if clipboardArrives says that it is on its way. The reader must never
// wait for AppKit in turn. Length zero means there is none.
void offerClipboard(uint32_t kinds, uint32_t change, uint32_t heard);
void clipboardArrives(void);
void provideClipboard(uint32_t change, const uint8_t *data, size_t length);
bool postInput(uint32_t screen, uint8_t kind, int32_t a, int32_t b, int32_t c, int32_t modifiers);
// Type text that no key stands for, up to 20 UTF-16 units. reportCaret gives
// the app waitMs to catch up, then sends a RECORD_CARET from its own thread.
bool postText(uint32_t screen, const uint8_t *text, size_t length);
void reportCaret(uint32_t screen, int32_t waitMs);
// PORTAL2 pairs a validated FIFO ACK with the
// host's first-chunk send time and complete encoded access unit size.
void acknowledgeFrame(uint64_t ackUs, uint64_t decodeUs, uint64_t queuedUs, uint32_t bytes);
void muteAudio(bool mute);
// One of the PICTURE_ constants. It takes effect with the next frame, which
// starts a stream of its own.
void selectPicture(int32_t codec);
// List the menus of the app as RECORD_MENU, or choose the row with a number
// from the last list. Returns at once.
void useMenu(uint32_t number);
// Whether this process belongs to the app of the mirrored window.
bool openedByMirror(int32_t pid);
// Send a line for every notification that this Mac shows, in a process of its
// own on the main thread. openNotification acts like a click on the one with
// this number, if it is still there.
void omaportalNotifications(void);
void openNotification(uint32_t number);
// Whether Omaportal Links is the default browser.
bool linksComeHere(void);
// The scale is how many pixels make a point, in parts of 120.
void requestResize(int32_t width, int32_t height, int32_t scale);
_Noreturn void omaportalExit(int32_t code);

// Rust callbacks
// Start one reader off the main thread. Screen zero denotes a window or
// pattern. Reconnect must wake the reader without waiting for a socket writer.
void omaportalRead(uint32_t screen, bool allowed);
void omaportalReconnect(void);
// Let go of what the viewer holds down. No more input follows.
void omaportalRelease(void);

// The resize path advances the atomic generation. Capture snapshots it before
// asynchronous encoding and returns that same generation with the media.
void omaportalGeometryChanged(void);
uint64_t omaportalGeometry(void);

// AppKit, encoder and clipboard callbacks can send concurrently. Native owns
// bytes until return. Rust must finish reading or copy them before returning.
void omaportalSend(const uint8_t *bytes, size_t length);
void omaportalRecord(uint32_t kind, const uint8_t *bytes, size_t length);
void omaportalMedia(const uint8_t *bytes, size_t length, uint64_t timeUs, uint64_t geometry, bool audio);
// The clipboard waits for its turn, and so does RECORD_FILES without files. So
// never send them on the main thread. The change is the clipboard's number, and
// zero for a drag.
void omaportalClipboard(const uint8_t *bytes, size_t length, uint32_t change, bool drag);

// Only omaportalQuery's serial worker may use out. Rust exclusively owns
// the reply buffer and copies bytes synchronously, even for binary replies.
void omaportalQueryReply(void *out, const uint8_t *bytes, size_t length);
