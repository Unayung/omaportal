#pragma once
#include <stdbool.h>

// A busy app answers no question, and each one takes time that all input after
// it has to wait. So it gets a break after every question without an answer.
// Any thread can ask. Times are in seconds.
typedef struct {
    _Atomic double since, until;
} Silence;

static inline void answered(Silence *s) { s->since = s->until = 0; }

static inline void unanswered(Silence *s, double now) {
    // Nobody knows about the time before if the last question was long ago.
    if (!s->since || now > s->until + 1)
        s->since = now;
    s->until = now + 0.3;
}

// During the break, what it said last has to do.
static inline bool quiet(Silence *s, double now) { return now < s->until; }

// Not just busy for a moment.
static inline bool hangs(Silence *s, double now) {
    return s->since && now - s->since >= 1 && now <= s->until + 1;
}
