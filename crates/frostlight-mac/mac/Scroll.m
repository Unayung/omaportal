// Scrolling with fingers on a touchpad. Apps bounce at the end of a page and
// coast after a flick, if the events tell when the fingers came and left. After
// a flick, a touchpad goes on sending events for a moment. Here, this does it,
// so that they come evenly whatever the network is like.
#import "Host.h"

enum {
    Began = kCGScrollPhaseBegan,
    Moved = kCGScrollPhaseChanged,
    Ended = kCGScrollPhaseEnded,
    Rests = kCGScrollPhaseMayBegin
};

enum { BEATS = 120, FASTEST = 20000 };

// How long an app coasts, in seconds, and how far it has come by then. Scroll
// views do this by themselves. These are their numbers on macOS 27, measured
// from 250 to 8000 points per second, so that all other apps feel the same.
static double coastTime(double speed) { return cbrt(speed) / 16.5; }

static double coasted(double speed, double time) {
    double whole = coastTime(speed), left = 1 - MIN(time / whole, 1);
    return speed * whole / 4 * (1 - left * left * left * left);
}

static bool postScroll(uint8_t kind, CGPoint point, CGEventFlags flags, int up, int left, int phase,
                       int momentum) {
    CGEventRef e = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitPixel, 2, up, left);
    if (!e)
        return false;
    CGEventSetIntegerValueField(e, kCGScrollWheelEventScrollPhase, phase);
    CGEventSetIntegerValueField(e, kCGScrollWheelEventMomentumPhase, momentum);
    CGEventSetLocation(e, point);
    CGEventSetFlags(e, flags);
    bool posted = deliverInput(e, kind, true);
    CFRelease(e);
    return posted;
}

// What coasts, and this, belong to one queue.
static dispatch_source_t coasting;
static void (^finish)(void);

static dispatch_queue_t coastQueue(void) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        queue = dispatch_queue_create(
            "coasting", dispatch_queue_attr_make_with_qos_class(NULL, QOS_CLASS_USER_INTERACTIVE, 0));
    });
    return queue;
}

static void stop(void) {
    if (!coasting)
        return;
    dispatch_source_cancel(coasting);
    coasting = nil;
    finish();
    finish = nil;
}

void stopCoasting(void) {
    dispatch_sync(coastQueue(), ^{
        stop();
    });
}

static void coast(CGPoint point, CGEventFlags flags, int up, int left) {
    double speed = hypot(up, left), y = up / speed, x = left / speed;
    if (speed > FASTEST)
        speed = FASTEST;
    coasting =
        dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, DISPATCH_TIMER_STRICT, coastQueue());
    uint64_t beat = NSEC_PER_SEC / BEATS, start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    dispatch_source_set_timer(coasting, dispatch_time(DISPATCH_TIME_NOW, beat), beat, 0);
    __block int sentUp = 0, sentLeft = 0, momentum = kCGMomentumScrollPhaseBegin;
    dispatch_source_set_event_handler(coasting, ^{
        double time = (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - start) / NSEC_PER_SEC;
        double way = coasted(speed, time);
        int nextUp = (int)lround(y * way) - sentUp, nextLeft = (int)lround(x * way) - sentLeft;
        if (nextUp || nextLeft) {
            postScroll('w', point, flags, nextUp, nextLeft, 0, momentum);
            momentum = kCGMomentumScrollPhaseContinue;
            sentUp += nextUp;
            sentLeft += nextLeft;
        }
        if (time >= coastTime(speed))
            stop();
    });
    finish = ^{
        postScroll('w', point, flags, 0, 0, 0, kCGMomentumScrollPhaseEnd);
    };
    dispatch_resume(coasting);
}

bool scroll(CGPoint point, int up, int left, int phase, CGEventFlags flags) {
    // The rest of a gesture goes where it began. Checking the window again and
    // again would make it wait for an app that is busy drawing.
    static bool active;
    static CGPoint start;
    if (phase == Ended) {
        if (!active)
            return false;
        active = false;
        postScroll('w', start, flags, 0, 0, Ended, 0);
        dispatch_sync(coastQueue(), ^{
            if (up || left)
                coast(start, flags, up, left);
            else
                // A scroll view that got no such event would coast anyway.
                postScroll('w', start, flags, 0, 0, 0, kCGMomentumScrollPhaseEnd);
        });
        return true;
    }
    stopCoasting();
    if (phase == Rests)
        return true;
    if (phase != Began && phase != Moved)
        return postScroll('W', point, flags, up, left, 0, 0);
    if (phase == Moved && active)
        return postScroll('w', start, flags, up, left, Moved, 0);
    // The window may take the gesture only now.
    scroll(point, 0, 0, Ended, flags);
    start = point;
    return active = postScroll('W', point, flags, up, left, Began, 0);
}
