// Where a window goes at the end of a session, on displays that aren't there.
#import "../crates/frostlight-mac/mac/Host.h"
#import "../crates/frostlight-mac/mac/WindowGeometry.h"
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <assert.h>

enum { MAIN = 1, SIDE, OWN_STAGE, OTHER_STAGE, DISPLAYS };

static const CGRect displays[] = {{{0, 0}, {0, 0}},
                                  {{0, 0}, {1440, 900}},
                                  {{1440, 0}, {2560, 1440}},
                                  {{0, -1280}, {1920, 1280}},
                                  {{4000, 0}, {1920, 1280}}};
static bool plugged[DISPLAYS];
static CGRect frame;
static int moves;
static bool hangs, closed, staysInside;

@interface Notes : NSObject
@property(class, readonly) Notes *standardUserDefaults;
@end
@implementation Notes
static NSMutableDictionary *notes;

+ (Notes *)standardUserDefaults {
    return [Notes new];
}

- (NSString *)stringForKey:(NSString *)key {
    return notes[key];
}

- (void)setObject:(NSString *)value forKey:(NSString *)key {
    notes[key] = value;
}

- (void)removeObjectForKey:(NSString *)key {
    [notes removeObjectForKey:key];
}

- (BOOL)synchronize {
    return YES;
}

@end

@interface App : NSObject
@property(getter=isTerminated) BOOL terminated;
@property(readonly) pid_t processIdentifier;
@end
@implementation App

- (pid_t)processIdentifier {
    return getpid();
}

@end

static CGError displaysWithRect(CGRect rect, uint32_t max, CGDirectDisplayID *ids, uint32_t *count) {
    *count = 0;
    for (uint32_t i = MAIN; i < DISPLAYS && *count < max; i++)
        if (plugged[i] && CGRectIntersectsRect(rect, displays[i]))
            ids[(*count)++] = i;
    return kCGErrorSuccess;
}

static CGRect displayBounds(CGDirectDisplayID id) { return displays[id]; }

bool isWindowStage(CGDirectDisplayID id) { return id >= OWN_STAGE; }

CGDirectDisplayID onlineMainDisplay(void) { return MAIN; }

CGDirectDisplayID createWindowStage(int w __unused, int h __unused) { return 0; }

NSScreen *screenForDisplay(CGDirectDisplayID id __unused) { return nil; }

static CFArrayRef windowList(CGWindowListOption option __unused, CGWindowID wid) {
    return CFBridgingRetain(closed ? @[] : @[ @{
        (__bridge id)kCGWindowNumber : @(wid),
        (__bridge id)kCGWindowOwnerPID : @(getpid()),
        (__bridge id)kCGWindowBounds : CFBridgingRelease(CGRectCreateDictionaryRepresentation(frame))
    } ]);
}

static AXError copyValue(AXUIElementRef element __unused, CFStringRef key, CFTypeRef *value) {
    if (hangs)
        return kAXErrorCannotComplete;
    if (CFEqual(key, kAXPositionAttribute))
        *value = AXValueCreate(kAXValueCGPointType, &frame.origin);
    else if (CFEqual(key, kAXSizeAttribute))
        *value = AXValueCreate(kAXValueCGSizeType, &frame.size);
    else
        return kAXErrorNoValue;
    return kAXErrorSuccess;
}

// Like macOS, which makes no window larger than the display it is on.
static AXError setValue(AXUIElementRef element __unused, CFStringRef key, CFTypeRef value) {
    moves++;
    if (CFEqual(key, kAXPositionAttribute)) {
        AXValueGetValue(value, kAXValueCGPointType, &frame.origin);
        if (staysInside)
            frame.origin = windowOrigin(frame.origin, frame.size, displays[MAIN]);
        return kAXErrorSuccess;
    }
    CGSize size, room = CGSizeZero;
    AXValueGetValue(value, kAXValueCGSizeType, &size);
    for (int i = MAIN; i < DISPLAYS; i++)
        if (plugged[i] && CGRectIntersectsRect(displays[i], frame))
            room = displays[i].size;
    frame.size = CGSizeMake(MIN(size.width, room.width), MIN(size.height, room.height));
    return kAXErrorSuccess;
}

static AXError allowTime(AXUIElementRef element __unused, float seconds __unused) { return 0; }

#define NSUserDefaults Notes
#define CGGetDisplaysWithRect displaysWithRect
#define CGDisplayBounds displayBounds
#define CGWindowListCopyWindowInfo windowList
#define AXUIElementCopyAttributeValue copyValue
#define AXUIElementSetAttributeValue setValue
#define AXUIElementSetMessagingTimeout allowTime
#include "../crates/frostlight-mac/mac/Windows.m"

// The rest of the host has no part in this.
_Noreturn void frostlightExit(int32_t code) { exit(code); }

_Noreturn void fail(NSString *message __unused) { abort(); }

void frostlightGeometryChanged(void) {}

void frostlightReconnect(void) {}

void frostlightRecord(uint32_t kind __unused, const uint8_t *data __unused, size_t len __unused) {}

NSString *cleanTextField(NSString *value) { return value; }

void sendGreeting(int w __unused, int h __unused, bool allowed __unused, CGSize points __unused) {}

void startReader(CGDirectDisplayID id __unused, bool allowed __unused) {}

bool sessionLocked(void) { return false; }

bool linuxWanted(void) { return false; }

void resizeCapture(int w __unused, int h __unused) {}

void updateGroup(SCContentFilter *filter __unused, CGRect source __unused) {}

void startWindowVideo(SCWindow *target __unused, int w __unused, int h __unused, int rate __unused,
                      bool cursor __unused) {}

void watchCursor(BOOL benchmark __unused, CGDirectDisplayID id __unused) {}

void watchAwake(pid_t app __unused) {}

static void begin(CGRect at, CGDirectDisplayID stage) {
    for (int i = MAIN; i < DISPLAYS; i++)
        plugged[i] = i != OWN_STAGE;
    hangs = closed = staysInside = false;
    moves = 0;
    [notes removeAllObjects];
    frame = at;
    place.stage = 0;
    place.home = place.placed = CGRectZero;
    rememberHome(frame);
    if (stage) {
        plugged[stage] = true;
        place.stage = stage;
        frame = CGRectMake(displays[stage].origin.x + 20, displays[stage].origin.y + 20, 1200, 800);
    }
}

static bool home(CGRect rect) { return bringHome() && CGRectEqualToRect(frame, rect); }

int main(void) {
    @autoreleasepool {
        notes = [NSMutableDictionary new];
        owner = (id)[App new];
        mirror.selected = 7;
        mirror.window = AXUIElementCreateApplication(getpid());
        // Larger than the stage, and on another display than the main one.
        const CGRect wide = {{1500, 100}, {2400, 1200}}, small = {{-100, 40}, {500, 300}};
        begin(wide, OWN_STAGE);
        assert(home(wide));
        begin(small, OWN_STAGE);
        assert(home(small));

        // There is only room for it once it has its size again.
        const CGRect low = {{1000, 700}, {400, 150}};
        begin(low, OWN_STAGE);
        staysInside = true;
        assert(home(low));

        // Its display is gone, and the stage may even have taken its place.
        begin(wide, OWN_STAGE);
        plugged[SIDE] = false;
        assert(home(CGRectMake(0, 100, 1440, 720)));
        begin(CGRectMake(4100, 50, 600, 400), OWN_STAGE);
        assert(CGRectIsEmpty(place.home) && !bringHome() && !moves);

        // No stage. Only undo what the session did.
        begin(small, 0);
        frame.size = CGSizeMake(800, 600);
        assert(!bringHome() && frame.size.width == 800);
        place.placed = frame;
        assert(home(small));
        moves = 0;
        assert(!bringHome() && !moves);

        // The next session starts before this one has ended.
        begin(wide, OWN_STAGE);
        frame.origin = CGPointMake(4020, 20);
        assert(!bringHome());
        const CGRect there = frame;
        rememberHome(there);
        assert(CGRectEqualToRect(place.home, wide));
        place.stage = OTHER_STAGE;
        assert(home(wide));

        // Its app gives no answer. The next session knows it by the size it
        // was left with, and nobody has given it another one.
        begin(small, OWN_STAGE);
        place.placed = frame;
        hangs = true;
        assert(!bringHome() && !moves && notes.count == 1);
        frame.origin = CGPointMake(30, 30);
        rememberHome(frame);
        assert(CGRectEqualToRect(place.home, small));
        frame.size.width++;
        rememberHome(frame);
        assert(CGRectEqualToRect(place.home, frame));

        begin(small, OWN_STAGE);
        closed = true;
        assert(bringHome() && !moves);

        // In the end, all of it, once.
        begin(small, OWN_STAGE);
        assert(notes.count == 1);
        restoreWindow();
        assert(CGRectEqualToRect(frame, small) && !notes.count);
        frame.origin.x = 10;
        restoreWindow();
        assert(frame.origin.x == 10);
    }
    return 0;
}
