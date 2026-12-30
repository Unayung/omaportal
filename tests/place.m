// The windows of an app that isn't there, on displays that aren't there: where
// one goes at the end of a session, and what happens while the app is busy.
#import "../crates/omaportal-host/mac/Host.h"
#import "../crates/omaportal-host/mac/WindowGeometry.h"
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
static int moves, posted, pressed, blocked;
static bool closed, staysInside, mute, waits, tires, covered;

// This clock only runs while someone waits. The app is busy until it is back,
// and it can have a dialog in front of the window. It can be slow to come
// forward, and then the dialog still has the keys for a moment.
static double clockNow = 100, back, slow, arrival;
static float usual, limit[2000];

enum { MIRRORED = 7, DIALOG };

static CGWindowID focus, above;
static NSString *title, *told;

static uint64_t readClock(clockid_t kind __unused) { return (uint64_t)(clockNow * 1e9); }

static AXError answers(float patience) {
    if (mute)
        return kAXErrorCannotComplete;
    if (tires) {
        tires = false;
        back = clockNow + 5;
        return kAXErrorSuccess;
    }
    bool late = clockNow + patience < back;
    clockNow = late ? clockNow + patience : MAX(clockNow, back);
    return late ? kAXErrorCannotComplete : kAXErrorSuccess;
}

// An app has its process ID, and a window its number after 1000.
static pid_t whose(AXUIElementRef element) {
    pid_t pid = 0;
    AXUIElementGetPid(element, &pid);
    return pid;
}

static float patience(AXUIElementRef element) {
    pid_t pid = whose(element);
    float own = pid == getpid() ? limit[0] : limit[pid % 2000];
    return own ?: usual;
}

static AXUIElementRef elementOf(CGWindowID wid) { return AXUIElementCreateApplication(1000 + wid); }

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
@property(nonatomic, getter=isActive) BOOL active;
@property(readonly) pid_t processIdentifier;
@end
@implementation App

- (pid_t)processIdentifier {
    return getpid();
}

- (BOOL)isActive {
    return _active && clockNow >= arrival;
}

- (BOOL)activateWithOptions:(NSUInteger)options {
    arrival = clockNow + slow;
    return self.active = !options;
}

@end

@interface Sleeper : NSObject
@end
@implementation Sleeper

+ (void)sleepForTimeInterval:(NSTimeInterval)seconds {
    clockNow += seconds;
}

@end

// Never ask for the real windows of this Mac.
@interface Content : NSObject
@property NSArray *windows, *displays;
@end
@implementation Content

+ (void)getShareableContentExcludingDesktopWindows:(BOOL)desktop
                               onScreenWindowsOnly:(BOOL)visible
                                 completionHandler:(void (^)(Content *, NSError *))done {
    (void)desktop, (void)visible, (void)done;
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

static CFArrayRef windowList(CGWindowListOption option, CGWindowID wid) {
    NSMutableArray *rows = [NSMutableArray array];
    for (NSNumber *number in option &kCGWindowListOptionIncludingWindow ? @[ @(wid) ]
                                                                        : @[ @(above), @(MIRRORED) ])
        if (!closed && number.intValue) {
            NSMutableDictionary *row = [NSMutableDictionary dictionaryWithDictionary:@{
                (__bridge id)kCGWindowNumber : number,
                (__bridge id)kCGWindowOwnerPID : @(getpid()),
                (__bridge id)kCGWindowAlpha : @1,
                (__bridge id)
                kCGWindowBounds : CFBridgingRelease(CGRectCreateDictionaryRepresentation(frame))
            }];
            row[(__bridge id)kCGWindowName] = title;
            [rows addObject:row];
        }
    return CFBridgingRetain(rows);
}

static AXError copyValue(AXUIElementRef element, CFStringRef key, CFTypeRef *value) {
    AXError error = answers(patience(element));
    if (error)
        return error;
    if (CFEqual(key, kAXPositionAttribute))
        *value = AXValueCreate(kAXValueCGPointType, &frame.origin);
    else if (CFEqual(key, kAXSizeAttribute))
        *value = AXValueCreate(kAXValueCGSizeType, &frame.size);
    else if (CFEqual(key, kAXFocusedWindowAttribute) && focus)
        *value = elementOf(clockNow < arrival + slow / 4 ? DIALOG : focus);
    else if (CFEqual(key, kAXWindowsAttribute))
        *value = CFBridgingRetain(@[ CFBridgingRelease(elementOf(MIRRORED)) ]);
    else if (CFEqual(key, kAXSubroleAttribute) && whose(element) == 1000 + DIALOG)
        *value = CFSTR("AXDialog");
    else
        return kAXErrorNoValue;
    return kAXErrorSuccess;
}

static AXError copyElement(AXUIElementRef system __unused, float x __unused, float y __unused,
                           AXUIElementRef *element) {
    if (covered) {
        clockNow += usual;
        return kAXErrorCannotComplete;
    }
    AXError error = answers(usual);
    if (!error)
        *element = elementOf(MIRRORED);
    return error;
}

static AXError perform(AXUIElementRef element, CFStringRef action) {
    pressed += CFEqual(action, kAXPressAction) || CFEqual(action, CFSTR("AXCancel"));
    return answers(patience(element));
}

static void post(CGEventRef event) { posted += event != NULL; }

// One thing after the other, so that nothing depends on the threads. Only one
// test is about them.
static bool threads;

static void hand(dispatch_queue_t queue, dispatch_block_t work) {
    if (threads)
        dispatch_async(queue, work);
    else
        work();
}

// Like macOS, which makes no window larger than the display it is on.
static AXError setValue(AXUIElementRef element, CFStringRef key, CFTypeRef value) {
    AXError error = answers(patience(element));
    if (error || CFGetTypeID(value) != AXValueGetTypeID())
        return error;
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

static AXError canSet(AXUIElementRef element, CFStringRef key __unused, Boolean *settable) {
    *settable = true;
    return answers(patience(element));
}

static AXError allowTime(AXUIElementRef element, float seconds) {
    pid_t pid = whose(element);
    if (pid)
        limit[pid == getpid() ? 0 : pid % 2000] = seconds;
    else
        usual = seconds ?: 6;
    return kAXErrorSuccess;
}

#define NSUserDefaults Notes
#define NSThread Sleeper
#define SCShareableContent Content
#define clock_gettime_nsec_np readClock
#define CGEventPost(tap, event) post(event)
#define CGEventPostToPid(pid, event) post(event)
#define AXUIElementCopyElementAtPosition copyElement
#define AXUIElementPerformAction perform
#define _AXUIElementGetWindow windowNumber
#define CGGetDisplaysWithRect displaysWithRect
#define CGDisplayBounds displayBounds
#define CGWindowListCopyWindowInfo windowList
#define AXUIElementCopyAttributeValue copyValue
#define AXUIElementSetAttributeValue setValue
#define AXUIElementIsAttributeSettable canSet
#define AXUIElementSetMessagingTimeout allowTime
#define dispatch_async hand
#include "../crates/omaportal-host/mac/Windows.m"
#undef dispatch_async

AXError windowNumber(AXUIElementRef element, CGWindowID *wid) {
    pid_t pid = whose(element);
    *wid = pid > 1000 && pid < 2000 ? pid - 1000 : 0;
    return answers(patience(element));
}

// The rest of the host has no part in this.
_Noreturn void omaportalExit(int32_t code) { exit(code); }

_Noreturn void fail(NSString *message __unused) { abort(); }

void omaportalGeometryChanged(void) {}

void omaportalReconnect(void) {}

void omaportalRecord(uint32_t kind, const uint8_t *data, size_t len) {
    if (kind == RECORD_BLOCKED)
        blocked = *data;
    else if (kind == RECORD_TITLE)
        told = [[NSString alloc] initWithBytes:data length:len encoding:NSUTF8StringEncoding];
}

NSString *cleanTextField(NSString *value) { return value; }

void sendGreeting(int w __unused, int h __unused, bool allowed __unused, CGSize points __unused) {}

void startReader(CGDirectDisplayID id __unused, bool allowed __unused) {}

bool sessionLocked(void) { return false; }

bool linuxWanted(void) { return waits; }

void refuseClipboard(void) { waits = false; }

void resizeCapture(int w __unused, int h __unused) {}

void updateGroup(SCContentFilter *filter __unused, CGRect source __unused) {}

void startWindowVideo(SCWindow *target __unused, int w __unused, int h __unused, int rate __unused,
                      bool cursor __unused) {}

void watchCursor(BOOL benchmark __unused, CGDirectDisplayID id __unused) {}

void watchAwake(pid_t app __unused) {}

// Who gets the front after that has a test of its own.
static int uses;
static pid_t restored;

void takeFront(pid_t app) {
    assert(app == getpid());
    [(App *)owner activateWithOptions:0];
}

void useFront(void) { uses++; }

void shareFront(pid_t app __unused) {}

void restoreFront(pid_t app) { restored = app; }

static void begin(CGRect at, CGDirectDisplayID stage) {
    for (int i = MAIN; i < DISPLAYS; i++)
        plugged[i] = i != OWN_STAGE;
    closed = staysInside = false;
    back = moves = 0;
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

static CGEventRef event;

// How late the input is in the end if it comes that often.
static double delay(uint8_t kind, double interval, int count) {
    double start = clockNow;
    posted = 0;
    for (int i = 0; i < count; i++) {
        clockNow = MAX(clockNow, start + i * interval);
        deliverInput(event, kind, true);
    }
    return clockNow - start - count * interval;
}

// In front of the app, nothing keeps the input waiting for long.
static void testBusyApp(App *app) {
    app.active = true;
    focus = MIRRORED;
    assert(deliverInput(event, 'K', true) && posted == 1 && uses == 1);
    // What is typed into a busy app arrives later.
    back = INFINITY;
    assert(delay('K', 0.1, 100) < 0.5 && posted == 100);
    assert(delay('M', 0.01, 1000) < 0.5 && posted == 1000);
    assert(delay('W', 0.01, 1000) < 0.5 && !posted);
    int before = uses;
    assert(delay('B', 0.2, 100) < 1 && !posted && blocked == 2 && uses == before);
    clockNow += 0.4;
    back = 0;
    assert(deliverInput(event, 'B', true) && posted == 1 && !blocked && usual == Patience);
    assert(deliverInput(event, 'W', true) && posted == 2);
    // A click waits for one that is busy for a moment.
    back = clockNow + 0.6;
    assert(deliverInput(event, 'B', true) && posted == 3);
    // Neither does it matter if it becomes busy between two answers.
    tires = true;
    assert(deliverInput(event, 'K', true) && posted == 4 && clockNow < back);
    back = 0;
    clockNow += 0.4;
    // Something else is in front that gives no answer.
    covered = true;
    assert(delay('W', 0.01, 1000) < 0.5 && !posted);
    covered = false;
    clockNow += 0.4;
    // Keys belong to another window now.
    focus = DIALOG;
    assert(!deliverInput(event, 'K', true) && !posted);
    focus = MIRRORED;

    // It isn't in front, and it can't come forward either.
    app.active = false;
    back = INFINITY;
    assert(delay('B', 0.3, 50) < 1.5 && !posted && !app.active);
    clockNow += 0.4;
    back = 0;
    assert(deliverInput(event, 'B', true) && app.active);
    // One that only takes its time gets the click.
    app.active = false;
    slow = 0.3;
    posted = 0;
    assert(deliverInput(event, 'B', true) && app.active && posted == 1 && !blocked);
    // There is nothing to wait for if another of its windows has the keys, and
    // no end to it if macOS doesn't let the app come forward.
    app.active = false;
    slow = 0;
    focus = DIALOG;
    assert(delay('B', 0.3, 10) < 0.1 && !posted && app.active && blocked);
    focus = MIRRORED;
    app.active = false;
    slow = INFINITY;
    double start = clockNow;
    assert(!deliverInput(event, 'B', true) && !app.active && blocked == 2 && clockNow - start < 1.5);
    slow = arrival = 0;
    app.active = true;
}

static void testDialogs(void) {
    assert(!companions(frame).count);
    // It opens one, and only then has time to say so.
    above = focus = DIALOG;
    back = clockNow + 1;
    for (double last = clockNow; clockNow < back; last = clockNow) {
        assert(!companions(frame).count);
        clockNow = MAX(clockNow, last + 0.1);
    }
    clockNow += 0.4;
    assert(companions(frame)[@(DIALOG)]);
    // It stays there when the app is busy again.
    back = INFINITY;
    for (int i = 0; i < 10; i++) {
        clockNow += 0.1;
        assert(companions(frame)[@(DIALOG)]);
    }
    clockNow += 0.4;
    back = above = 0;
    focus = MIRRORED;
    assert(!companions(frame).count);
}

static void testAttach(void) {
    mirror.window = NULL;
    back = clockNow + 1.5;
    attachInput();
    assert(mirror.window && whose(mirror.window) == 1000 + MIRRORED && clockNow < back + 0.5);
    double start = clockNow;
    back = INFINITY;
    attachInput();
    assert(!mirror.window && clockNow - start < 3);
    // Some have no Accessibility at all.
    start = clockNow;
    mute = true;
    attachInput();
    assert(!mirror.window && clockNow == start);
    mute = false;
    back = 0;
    attachInput();
    assert(mirror.window);
}

static void testTitle(void) {
    // Not every window has one.
    trackWindow();
    assert(!told);
    for (NSString *next in @[ @"Untitled", @"note.txt" ]) {
        title = next;
        trackWindow();
        assert([told isEqualToString:next]);
    }
    // One that is too long ends before a character that doesn't fit.
    NSString *start = [@"" stringByPaddingToLength:159 withString:@"a" startingAtIndex:0];
    title = [start stringByAppendingString:@"😀"];
    trackWindow();
    assert([told isEqualToString:start]);
}

// AppKit waits for the reader to bring the Linux clipboard, and that for AppKit
// to close the window. After that, the session is over.
static void testClose(void) {
    __block int before = -1;
    mirror.layer = 3;
    pressed = 0;
    threads = waits = true;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        closeWindow();
        before = pressed;
    });
    for (int i = 0; waits && i < 3000; i++)
        usleep(1000);
    assert(!waits);
    for (int i = 0; before < 0 && i < 300; i++)
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, true);
    assert(before == 1);
    threads = false;
    mirror.layer = 0;
}

int main(void) {
    @autoreleasepool {
        notes = [NSMutableDictionary new];
        owner = (id)[App new];
        mirror.selected = MIRRORED;
        seenOnScreen = [NSMutableSet set];
        appearedAt = [NSMutableDictionary dictionary];
        spawnedChildren = [NSMutableSet set];
        unshareable = [NSMutableSet set];
        event = CGEventCreateMouseEvent(NULL, kCGEventMouseMoved, CGPointMake(10, 10), 0);
        limitAnswers(Patience);
        begin(CGRectMake(100, 100, 800, 600), 0);
        testAttach();
        testBusyApp((App *)owner);
        testDialogs();
        testTitle();
        testClose();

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

        // The one before may even take it home after that. Then it is back on the
        // stage with the next size, for which the main display has no room.
        begin(small, OWN_STAGE);
        frame = small;
        fitMirror(CGSizeMake(700, 1200));
        assert(CGSizeEqualToSize(frame.size, CGSizeMake(700, 1200)));
        assert(CGRectContainsRect(displays[OWN_STAGE], frame) && home(small));
        // The one of another viewer leaves it to that.
        begin(small, OWN_STAGE);
        frame.origin = CGPointMake(4020, 20);
        fitMirror(CGSizeMake(700, 1200));
        assert(frame.origin.x == 4020 && frame.size.height == 1200);

        // Its app gives no answer. The next session knows it by the size it
        // was left with, and nobody has given it another one.
        begin(small, OWN_STAGE);
        back = INFINITY;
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
        assert(CGRectEqualToRect(frame, small) && !notes.count && restored == getpid());
        frame.origin.x = 10;
        restoreWindow();
        assert(frame.origin.x == 10);
    }
    return 0;
}
