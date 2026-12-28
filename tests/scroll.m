#import "../crates/omaportal-host/mac/Scroll.m"
#import "../crates/omaportal-host/mac/Input.m"
#include <assert.h>
#include <stdatomic.h>

// Which events a touchpad gesture turns into. Nothing scrolls on screen.
typedef struct {
    uint8_t kind;
    int up, left, phase, momentum;
    double x, at;
    CGEventFlags flags;
} Event;

static Event events[1000];
static atomic_int count;
static bool refused;

InputAction mainInputAction(uint8_t kind __unused, int down __unused) { return PostInput; }

CGRect inputBounds(CGDirectDisplayID display __unused) { return CGRectMake(0, 0, 65536, 65536); }
CGPoint keepOffEdges(CGPoint point) { return point; }

static double now(void) { return (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / NSEC_PER_SEC; }

bool deliverInput(CGEventRef e, uint8_t kind, bool down __unused) {
    if (CGEventGetType(e) != kCGEventScrollWheel)
        return true;
    // What was refused never goes on.
    assert(!refused || kind == 'W');
    assert(CGEventGetIntegerValueField(e, kCGScrollWheelEventIsContinuous));
    events[count] =
        (Event){.kind = kind,
                .up = (int)CGEventGetIntegerValueField(e, kCGScrollWheelEventPointDeltaAxis1),
                .left = (int)CGEventGetIntegerValueField(e, kCGScrollWheelEventPointDeltaAxis2),
                .phase = (int)CGEventGetIntegerValueField(e, kCGScrollWheelEventScrollPhase),
                .momentum = (int)CGEventGetIntegerValueField(e, kCGScrollWheelEventMomentumPhase),
                .x = CGEventGetLocation(e).x,
                .at = now(),
                .flags = CGEventGetFlags(e)};
    count++;
    return !refused;
}

static bool touch(int up, int left, int phase, int held) {
    return postInput(0, 'W', up, left, phase, held);
}

static void expect(const Event *wanted, int length) {
    assert(count == length);
    for (int i = 0; i < length; i++) {
        Event got = events[i], want = wanted[i];
        assert(got.kind == want.kind && got.up == want.up && got.left == want.left);
        assert(got.phase == want.phase && got.momentum == want.momentum && got.x == want.x);
    }
    count = 0;
}

static void point(int x) { assert(postInput(0, 'M', x, 5, 0, 0)); }

static void wheels(void) {
    point(10);
    assert(touch(36, -4, 0, SHIFT));
    assert(events[0].flags & kCGEventFlagMaskShift);
    expect((Event[]){{'W', 36, -4, 0, 0, .x = 10}}, 1);
}

static void gestures(void) {
    assert(!touch(0, 0, Ended, 0));
    assert(touch(3, 1, Began, 0));
    // It stays with what is there, even if a mouse moves away.
    point(20);
    assert(touch(4, 0, Moved, 0) && touch(0, 0, Ended, 0));
    const Event whole[] = {{'W', 3, 1, 1, 0, .x = 10},
                           {'w', 4, 0, 2, 0, .x = 10},
                           {'w', 0, 0, 4, 0, .x = 10},
                           {'w', 0, 0, 0, 3, .x = 10}};
    expect(whole, 4);
    // Another one begins before the first has ended.
    point(10);
    touch(3, 1, Began, 0);
    touch(4, 0, Moved, 0);
    count = 0;
    assert(touch(5, 0, Began, 0));
    expect((Event[]){whole[2], whole[3], {'W', 5, 0, 1, 0, .x = 10}}, 3);
    touch(0, 0, Ended, 0);
    count = 0;
    // The window doesn't have the focus, and then it does.
    refused = true;
    assert(!touch(3, 1, Began, 0) && !touch(4, 0, Moved, 0));
    refused = false;
    assert(touch(5, 0, Moved, 0));
    expect((Event[]){{'W', 3, 1, 1, 0, .x = 10}, {'W', 4, 0, 1, 0, .x = 10}, {'W', 5, 0, 1, 0, .x = 10}},
           3);
    touch(0, 0, Ended, 0);
    refused = true;
    assert(!touch(1, 0, Began, 0));
    refused = false;
    count = 0;
    assert(!touch(900, 0, Ended, 0) && !count);
}

static void flick(int up, int left) {
    touch(1, 0, Began, 0);
    count = 0;
    assert(touch(up, left, Ended, OPTION));
}

static void coasts(void) {
    double speed = hypot(-900, 300), time = coastTime(speed), way = coasted(speed, time);
    flick(-900, 300);
    double start = now();
    usleep((useconds_t)((time + .1) * 1e6));
    int length = count, up = 0, left = 0;
    assert(length > time * BEATS / 2 && length < time * BEATS + 4);
    assert(events[0].phase == Ended && !events[0].momentum);
    for (int i = 1; i < length; i++) {
        Event e = events[i];
        assert(e.kind == 'w' && !e.phase && e.x == 10 && e.flags & kCGEventFlagMaskAlternate);
        assert(e.momentum == (i == length - 1 ? 3 : i > 1 ? 2 : 1));
        up += e.up;
        left += e.left;
    }
    assert(abs(up + (int)lround(way * 900 / speed)) <= 1 &&
           abs(left - (int)lround(way * 300 / speed)) <= 1);
    assert(fabs(events[length - 1].at - start - time) < .1);
    // It gets slower.
    assert(events[2].up <= events[length / 2].up && events[length / 2].up <= events[length - 2].up);
    // Nothing is faster than the fastest.
    assert(coastTime(FASTEST) < 2);
}

// What stops a page that coasts, and how many events that takes.
static void stops(int length, bool (^act)(void)) {
    flick(3000, 0);
    usleep(60000);
    // Moving the pointer and letting go of something don't matter.
    point(10);
    assert(postInput(0, 'K', 0, 0, 0, 0) && postInput(0, 'B', 0, 0, 1, 0));
    int before = count;
    assert(before > 2);
    usleep(40000);
    assert(count > before && act());
    before = count;
    assert(events[before - length].momentum == kCGMomentumScrollPhaseEnd);
    usleep(40000);
    assert(count == before);
    touch(0, 0, Ended, 0);
}

// Speeds, and how far a scroll view of macOS 27.2 went on after them.
static void feelsNative(void) {
    const double measured[][2] = {{250, 25},   {500, 58},   {1000, 150},
                                  {2000, 381}, {4000, 977}, {8000, 2461}};
    for (int i = 0; i < 6; i++) {
        double speed = measured[i][0], way = coasted(speed, 9);
        assert(fabs(way / measured[i][1] - 1) < .05);
        assert(!coasted(speed, 0) && way == coasted(speed, coastTime(speed)));
    }
}

int main(void) {
    @autoreleasepool {
        wheels();
        gestures();
        coasts();
        stops(1, ^{
            return touch(0, 0, Rests, 0);
        });
        stops(1, ^{
            return postInput(0, 'K', 0, 1, 0, 0);
        });
        stops(1, ^{
            return postInput(0, 'B', 0, 1, 1, 0);
        });
        stops(1, ^{
            return postText(0, (const uint8_t *)"a", 1);
        });
        stops(2, ^{
            return touch(1, 0, 0, 0);
        });
        stops(2, ^{
            return touch(1, 0, Began, 0);
        });
        feelsNative();
    }
}
