// The Rust half of the iPad app. A machine is JSON: host, port, user, key, known (the
// fingerprint that the user has agreed to) and windows. Times are microseconds.
#ifndef OMAPORTAL_H
#define OMAPORTAL_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct OmaportalSession OmaportalSession;

enum {
    OMAPORTAL_ENDED = 0,     // the last event, with the reason or nothing
    OMAPORTAL_CONNECTED = 1, // "width height allowed quic|ssh"
    OMAPORTAL_FORMAT = 2,    // 0 for H.264 or 1 for HEVC, then each parameter set after its length
    OMAPORTAL_FRAME = 3,     // units after their lengths of four bytes
    OMAPORTAL_CURSOR = 4,
    OMAPORTAL_AUDIO = 5,
    OMAPORTAL_ABLE = 6,
    OMAPORTAL_CARET = 7,
    OMAPORTAL_BLOCKED = 8,
    OMAPORTAL_CHILD = 9,
    OMAPORTAL_CLIP = 10,  // T, P (a password), I (PNG) or F, then the content
    OMAPORTAL_PULSE = 11, // how long the answer to a ping took, as the time
    // For these and OMAPORTAL_CLIP, the time is the number of the change.
    OMAPORTAL_KEPT = 12,    // copied there but not coming, and one byte why
    OMAPORTAL_WANTED = 13,  // an app pastes what the command O has offered
    OMAPORTAL_REFUSED = 14, // the last paste didn't work
    OMAPORTAL_TITLE = 15,   // what the window is called now
};

// Free what these return with omaportal_free. NULL means that it failed.
char *omaportal_new_key(void);
char *omaportal_public_key(const char *key);
void omaportal_free(char *text);

// Connect anew next time, such as after the iPad slept.
void omaportal_forget(void);

// Blocks until the answer is there, and calls back once before it returns.
void omaportal_ask(const char *machine, const char *request, void *context,
                   void (*answer)(void *context, bool ok, const uint8_t *data, size_t length));

// Events come from a thread of their own, one at a time. The context has to live until
// OMAPORTAL_ENDED, and the session until omaportal_close, which has to follow in any case.
const OmaportalSession *omaportal_open(const char *machine, const char *request, void *context,
                                       void (*tell)(void *context, uint32_t kind, uint64_t id,
                                                    uint64_t geometry, uint64_t time,
                                                    const uint8_t *data, size_t length));
// Every frame needs one, in order, or no more come.
void omaportal_ack(const OmaportalSession *session, uint64_t id, uint64_t decode_us);
// The geometry is that of the frame the user sees. See docs/transport.md for commands.
bool omaportal_send(const OmaportalSession *session, uint64_t geometry, const char *command);
// Pastes this there, in the form of OMAPORTAL_CLIP. Later commands wait for it.
bool omaportal_paste(const OmaportalSession *session, uint64_t geometry, const uint8_t *data,
                     size_t length);
// The answer to OMAPORTAL_WANTED, or nothing.
void omaportal_give(const OmaportalSession *session, uint32_t change, const uint8_t *data,
                    size_t length);
void omaportal_close(const OmaportalSession *session);

#endif
