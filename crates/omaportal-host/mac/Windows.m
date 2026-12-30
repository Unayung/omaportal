#import "Host.h"
#import "Silence.h"
#import "WindowGeometry.h"
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <libproc.h>
#include <os/lock.h>
#include <stdatomic.h>
#include <time.h>
#include <unistd.h>

// Correlate Accessibility windows with ScreenCaptureKit IDs. If this private
// lookup is unavailable, keep capture read-only rather than guessing by title.
extern AXError _AXUIElementGetWindow(AXUIElementRef, CGWindowID *) __attribute__((weak_import));

// Immutable after startWindow(), except main-queue tracking fields below.
typedef struct {
    CGWindowID selected;
    int layer;
    AXUIElementRef app, window;
    CGRect groupDisplay;
    bool resolving, wasFocused;
    CGWindowID modal;
} MirrorState;

// Accessed across the main queue and serial input thread under @synchronized(owner).
typedef struct {
    CGRect bounds;
    // The size of the viewer's window, once it has asked for that. Then only that
    // resizes the window here.
    CGSize wanted;
    uint8_t blockedState;
    bool blockedByHitTest;
    double blockedUntil;
    CGWindowID blockedCandidate;
} SharedState;

static MirrorState mirror;
static SharedState shared;

// Where the window belongs, and where this session has put it. Guarded by its
// lock, which the end of the session keeps.
static struct {
    NSLock *lock;
    CGDirectDisplayID stage;
    CGRect home, placed;
    // What the app made of the last size that it was given.
    CGSize settled;
} place;
static NSRunningApplication *owner;
static NSSet<NSNumber *> *secondary;
static NSMutableSet<NSNumber *> *seenOnScreen;
static NSMutableDictionary<NSNumber *, NSNumber *> *appearedAt;
static NSMutableSet<NSNumber *> *spawnedChildren;
static NSMutableSet<NSNumber *> *unshareable;
static atomic_uint_least64_t lastPressNs, lastReleaseNs;
static Silence silence;

static uint64_t monotonicNs(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static double monotonicSeconds(void) { return (double)monotonicNs() * 1e-9; }

static bool rowBounds(NSDictionary *row, CGRect *rect) {
    return CGRectMakeWithDictionaryRepresentation(
               (__bridge CFDictionaryRef)row[(__bridge id)kCGWindowBounds], rect) &&
           !CGRectIsEmpty(*rect);
}

static bool windowInfo(CGWindowID wid, bool requireVisible, bool requireNonEmpty, CGRect *rect,
                       int *layerOut, NSString **titleOut) {
    if (!wid || !owner || owner.terminated)
        return false;
    NSArray *rows =
        CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, wid));
    NSDictionary *row = rows.firstObject;
    if (!row || [row[(__bridge id)kCGWindowOwnerPID] intValue] != owner.processIdentifier)
        return false;
    if (requireVisible) {
        NSNumber *onScreen = row[(__bridge id)kCGWindowIsOnscreen];
        if ((onScreen && !onScreen.boolValue) ||
            [row[(__bridge id)kCGWindowAlpha] doubleValue] <= 0)
            return false;
    }
    if (!CGRectMakeWithDictionaryRepresentation(
            (__bridge CFDictionaryRef)row[(__bridge id)kCGWindowBounds], rect) ||
        (requireNonEmpty && CGRectIsEmpty(*rect)))
        return false;
    if (layerOut)
        *layerOut = [row[(__bridge id)kCGWindowLayer] intValue];
    if (titleOut)
        *titleOut = row[(__bridge id)kCGWindowName];
    return true;
}

static NSString *cleanField(NSString *value) {
    NSString *s = cleanTextField(value);
    if (s.length <= 160)
        return s;
    // Half a character would leave nothing of the rest.
    return [s substringToIndex:[s rangeOfComposedCharacterSequenceAtIndex:160].location];
}

static void spawnChildWindow(CGWindowID wid, BOOL floating, NSString *title) {
    if (!wid || !owner || owner.terminated)
        return;
    NSString *appName = cleanField(owner.localizedName ?: @"");
    if (!appName.length)
        appName = @"Mac";
    NSString *cleanTitle = cleanField(title);
    if (!cleanTitle.length)
        cleanTitle = appName;
    NSString *payload = [NSString
        stringWithFormat:@"%u\t%d\t%@\t%@\t%@", wid, owner.processIdentifier,
                         floating ? @"float" : @"tile", appName, cleanTitle];
    NSData *data = [payload dataUsingEncoding:NSUTF8StringEncoding];
    if (data.length > 0 && data.length <= 1024)
        omaportalRecord(RECORD_CHILD_WINDOW, data.bytes, data.length);
}

// What the window is called now. Only a new title goes out.
static void tellTitle(NSString *title) {
    NSData *data = [cleanField(title) dataUsingEncoding:NSUTF8StringEncoding];
    if (data.length)
        omaportalRecord(RECORD_TITLE, data.bytes, data.length);
}

static void publishBlocked(uint8_t state, CGWindowID candidate, bool byHitTest) {
    if (!owner)
        return;
    bool changed = false;
    @synchronized(owner) {
        if (state == 0) {
            candidate = 0;
            byHitTest = false;
            shared.blockedUntil = 0;
        } else if (byHitTest) {
            shared.blockedUntil = monotonicSeconds() + 3.0;
        } else {
            shared.blockedUntil = 0;
        }
        shared.blockedCandidate = candidate;
        shared.blockedByHitTest = byHitTest;
        if (shared.blockedState != state) {
            shared.blockedState = state;
            changed = true;
        }
    }
    if (changed)
        omaportalRecord(RECORD_BLOCKED, &state, sizeof(state));
}

static void refreshWindowsAsync(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (mirror.selected && owner && !owner.terminated)
            trackWindow();
    });
}

// Seconds for one answer of an app: usually, while a click waits, and in passing.
static const float Patience = 1, ClickPatience = 0.5, GlancePatience = 0.05;

// For all elements that have no limit of their own. macOS would allow six
// seconds, but a stream ends after five without acknowledgments.
static void limitAnswers(float seconds) {
    AXUIElementRef system = AXUIElementCreateSystemWide();
    AXUIElementSetMessagingTimeout(system, seconds);
    CFRelease(system);
}

static AXError heed(AXError error) {
    if (error == kAXErrorCannotComplete)
        unanswered(&silence, monotonicSeconds());
    return error;
}

static bool isQuiet(void) { return quiet(&silence, monotonicSeconds()); }

static id attribute(AXUIElementRef element, CFStringRef key) {
    CFTypeRef value = NULL;
    if (!element || heed(AXUIElementCopyAttributeValue(element, key, &value)) != kAXErrorSuccess)
        return nil;
    return CFBridgingRelease(value);
}

// Apps can answer with anything.
static bool unpack(id value, AXValueType type, void *data) {
    return value && CFGetTypeID((__bridge CFTypeRef)value) == AXValueGetTypeID() &&
           AXValueGetValue((__bridge AXValueRef)value, type, data);
}

static CGWindowID identifier(AXUIElementRef element) {
    CGWindowID wid = 0;
    if (!element || !_AXUIElementGetWindow ||
        heed(_AXUIElementGetWindow(element, &wid)) != kAXErrorSuccess)
        return 0;
    return wid;
}

static AXUIElementRef findWindow(void) {
    for (id candidate in attribute(mirror.app, kAXWindowsAttribute)) {
        AXUIElementRef element = (__bridge AXUIElementRef)candidate;
        if (identifier(element) == mirror.selected)
            return CFRetain(element);
    }
    // Floating panels (e.g. QLPreviewPanel) can be omitted from AXWindows.
    for (id key in @[ (__bridge id)kAXFocusedWindowAttribute,
                      (__bridge id)kAXMainWindowAttribute ]) {
        id candidate = attribute(mirror.app, (__bridge CFStringRef)key);
        AXUIElementRef element = (__bridge AXUIElementRef)candidate;
        if (identifier(element) == mirror.selected)
            return CFRetain(element);
    }
    return NULL;
}

static void attachInput(void) {
    mirror.app = AXUIElementCreateApplication(owner.processIdentifier);
    AXUIElementSetMessagingTimeout(mirror.app, 0.2);
    // Without the window, the whole session has no input. So give a busy app
    // two seconds. Those that never answer say so at once.
    double start = monotonicSeconds(), now = start, asked;
    do {
        asked = now;
        answered(&silence);
        mirror.window = findWindow();
        now = monotonicSeconds();
    } while (!mirror.window && quiet(&silence, now) && now - asked > 0.1 && now - start < 2);
}

// The window with the keyboard, or nil. False if the app doesn't say.
static bool askKeyWindow(id *window) {
    CFTypeRef value = NULL;
    if (isQuiet() || heed(AXUIElementCopyAttributeValue(mirror.app, kAXFocusedWindowAttribute,
                                                        &value)) == kAXErrorCannotComplete)
        return false;
    answered(&silence);
    *window = CFBridgingRelease(value);
    return true;
}

static bool included(AXUIElementRef element) {
    CGWindowID wid = identifier(element);
    @synchronized(owner) {
        if (wid == mirror.selected || [secondary containsObject:@(wid)])
            return true;
    }
    // An attached sheet has its own AX window ID, even when it is drawn
    // inline by ScreenCaptureKit and has no separate shareable window.
    if ([attribute(element, kAXRoleAttribute) isEqual:@"AXSheet"])
        return identifier((__bridge AXUIElementRef)attribute(element, kAXParentAttribute)) ==
               mirror.selected;
    return false;
}

static bool acceptsKeys(void) {
    // A busy app can't say, but it can't change that either. One that waits for
    // the Linux clipboard isn't even asked.
    static _Atomic(bool) before;
    if (!mirror.window || owner.terminated)
        return false;
    id window = nil;
    if (!linuxWanted() && askKeyWindow(&window)) {
        bool now = included((__bridge AXUIElementRef)window);
        if (now || !isQuiet())
            before = now;
    }
    return before;
}

static bool focused(void) { return owner.active && acceptsKeys(); }

bool inputFocused(void) { return !mirror.selected || focused(); }

pid_t mirroredApp(void) {
    NSRunningApplication *app =
        mirror.selected ? owner : NSWorkspace.sharedWorkspace.frontmostApplication;
    return app.processIdentifier;
}

bool openedByMirror(int32_t pid) {
    if (!mirror.selected)
        return false;
    if (pid == owner.processIdentifier)
        return true;
    // Apps keep their helpers inside.
    char path[PROC_PIDPATHINFO_MAXSIZE];
    NSString *app = [owner.bundleURL.path stringByAppendingString:@"/"];
    return app && proc_pidpath(pid, path, sizeof path) > 0 && [@(path) hasPrefix:app];
}

static AXUIElementRef elementAtPoint(CGPoint point, float patience) {
    // This question has no other limit than the one for all of them. So take
    // turns, and leave the usual one behind.
    static os_unfair_lock turn = OS_UNFAIR_LOCK_INIT;
    os_unfair_lock_lock(&turn);
    limitAnswers(patience);
    AXUIElementRef system = AXUIElementCreateSystemWide(), hit = NULL;
    AXError err = AXUIElementCopyElementAtPosition(system, point.x, point.y, &hit);
    CFRelease(system);
    limitAnswers(Patience);
    os_unfair_lock_unlock(&turn);
    // Many need longer than a glance.
    if (patience >= ClickPatience)
        heed(err);
    return err == kAXErrorSuccess ? hit : NULL;
}

static bool candidateAdmittable(CGWindowID wid, int *layerOut, NSString **titleOut) {
    CGRect rect;
    int layer = 0;
    if (!wid || wid == mirror.selected || !windowInfo(wid, true, true, &rect, &layer, titleOut))
        return false;
    if (layer != 0 && !companionIsFloatingLayer(layer))
        return false;
    if (layerOut)
        *layerOut = layer;
    return true;
}

static void reportFocusBlocked(void) {
    if (!owner || owner.terminated)
        return;
    id key = nil;
    if (owner.active && mirror.app && askKeyWindow(&key)) {
        CGWindowID wid = identifier((__bridge AXUIElementRef)key);
        if (candidateAdmittable(wid, NULL, NULL)) {
            publishBlocked(1, wid, false);
            return;
        }
    }
    publishBlocked(2, 0, false);
}

static CGWindowID elementWindowID(AXUIElementRef element) {
    CGWindowID wid = identifier(element);
    if (!wid)
        wid = identifier((__bridge AXUIElementRef)attribute(element, kAXWindowAttribute));
    if (!wid)
        wid = identifier((__bridge AXUIElementRef)attribute(element, kAXTopLevelUIElementAttribute));
    return wid;
}

static void reportHitBlocked(AXUIElementRef element) {
    if (!owner || owner.terminated)
        return;
    pid_t pid = 0;
    if (element && AXUIElementGetPid(element, &pid) == kAXErrorSuccess &&
        pid == owner.processIdentifier && pid != getpid()) {
        CGWindowID wid = elementWindowID(element);
        if (candidateAdmittable(wid, NULL, NULL)) {
            publishBlocked(1, wid, true);
            return;
        }
    }
    publishBlocked(2, 0, true);
}

// The AppKit thread may be waiting for the Linux clipboard, which only this
// thread can bring. Then it does the work later, and nobody waits for that. The
// last work of a session has no later, so there the clipboard has to give way.
static bool onMain(bool last, dispatch_block_t work) {
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_main_queue(), ^{
        work();
        dispatch_semaphore_signal(done);
    });
    while (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_MSEC)))
        if (last)
            refuseClipboard();
        else if (linuxWanted())
            return false;
    return true;
}

static bool keysElsewhere(void) {
    id key = nil;
    return owner.active && askKeyWindow(&key) && key && !included((__bridge AXUIElementRef)key);
}

void focusWindow(void) {
    if (!mirror.window)
        return;
    // An app that hangs doesn't come forward. Trying would only hold up the rest.
    id key = nil;
    if (hangs(&silence, monotonicSeconds()) && !askKeyWindow(&key))
        return publishBlocked(2, 0, false);
    bool raised = onMain(false, ^{
        if (owner.terminated || identifier(mirror.window) != mirror.selected)
            return;
        takeFront(owner.processIdentifier);
        AXUIElementSetAttributeValue(mirror.window, kAXMainAttribute, kCFBooleanTrue);
        AXUIElementSetAttributeValue(mirror.app, kAXFocusedWindowAttribute, mirror.window);
        AXUIElementSetAttributeValue(mirror.window, kAXFocusedAttribute, kCFBooleanTrue);
        AXUIElementPerformAction(mirror.window, kAXRaiseAction);
    });
    if (!raised)
        return;
    // AppKit completes activation asynchronously. Wait on the input queue
    // so a drop followed immediately by paste reaches the intended window.
    // Some apps need most of a second, but none if another window keeps the keys.
    for (int i = 0, lost = 0; i < 100 && lost < 12 && !focused(); i++) {
        [NSThread sleepForTimeInterval:0.01];
        lost = keysElsewhere() ? lost + 1 : 0;
    }
    if (focused())
        publishBlocked(0, 0, false);
    else
        reportFocusBlocked();
}

void admitBlockedWindow(void) {
    if (!mirror.window)
        return;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (owner.terminated)
            return;
        CGWindowID wid = 0;
        @synchronized(owner) {
            wid = shared.blockedCandidate;
        }
        int layer = 0;
        NSString *title = nil;
        if (!candidateAdmittable(wid, &layer, &title)) {
            publishBlocked(2, 0, false);
            return;
        }
        [spawnedChildren addObject:@(wid)];
        publishBlocked(0, 0, false);
        spawnChildWindow(wid, companionIsFloatingLayer(layer), title);
    });
}

void closeWindow(void) {
    if (!mirror.window || mirror.layer <= 0)
        return;
    onMain(true, ^{
        if (owner.terminated || identifier(mirror.window) != mirror.selected)
            return;
        id closeBtn = attribute(mirror.window, kAXCloseButtonAttribute);
        if (closeBtn)
            AXUIElementPerformAction((__bridge AXUIElementRef)closeBtn, kAXPressAction);
        else
            AXUIElementPerformAction(mirror.window, CFSTR("AXCancel"));
    });
}

static bool serverFrame(CGRect *rect) {
    return windowInfo(mirror.selected, mirror.layer > 0, false, rect, NULL, NULL);
}

static CGRect windowArea(CGRect current) {
    CGDirectDisplayID displays[32], chosen = 0;
    uint32_t count = 0;
    if (CGGetDisplaysWithRect(current, 32, displays, &count) != kCGErrorSuccess)
        return CGRectZero;
    CGRect area = CGRectZero;
    CGFloat best = 0;
    for (uint32_t i = 0; i < count; i++) {
        CGRect display = CGDisplayBounds(displays[i]);
        CGRect overlap = CGRectIntersection(current, display);
        if (CGRectIsEmpty(overlap))
            continue;
        CGFloat score = overlap.size.width * overlap.size.height;
        if (score > best) {
            best = score;
            chosen = displays[i];
            area = display;
        }
    }
    NSScreen *screen = screenForDisplay(chosen);
    return screen ? windowWorkArea(area, screen.frame, screen.visibleFrame) : area;
}

static bool elementFrame(AXUIElementRef element, CGRect *frame) {
    return unpack(attribute(element, kAXPositionAttribute), kAXValueCGPointType, &frame->origin) &&
           unpack(attribute(element, kAXSizeAttribute), kAXValueCGSizeType, &frame->size) &&
           !CGRectIsEmpty(*frame);
}

static bool windowFrame(CGRect *frame) { return elementFrame(mirror.window, frame); }

static CGRect popupRect(CGRect server) {
    if (!mirror.window)
        return server;
    AXUIElementRef hit =
        elementAtPoint(CGPointMake(CGRectGetMidX(server), CGRectGetMidY(server)), GlancePatience);
    if (!hit)
        return server;
    CGRect best = CGRectZero;
    AXUIElementRef current = hit;
    for (int depth = 0; current && depth < 8; depth++) {
        pid_t pid = 0;
        if (AXUIElementGetPid(current, &pid) == kAXErrorSuccess &&
            pid == owner.processIdentifier) {
            NSString *role = attribute(current, kAXRoleAttribute);
            CGRect frame;
            if (([role isEqual:@"AXMenu"] || [role isEqual:@"AXPopover"]) &&
                elementFrame(current, &frame) &&
                CGRectContainsRect(CGRectInset(server, -1, -1), frame))
                best = frame;
        }
        id next = attribute(current, kAXParentAttribute);
        CFRelease(current);
        current = next ? (AXUIElementRef)CFRetain((__bridge CFTypeRef)next) : NULL;
    }
    if (current)
        CFRelease(current);
    return popupBounds(server, best);
}

static void setWindowValue(CFStringRef key, AXValueType type, const void *data) {
    AXValueRef value = AXValueCreate(type, data);
    if (value) {
        AXUIElementSetAttributeValue(mirror.window, key, value);
        CFRelease(value);
    }
}

static bool onStage(CGRect rect) {
    CGDirectDisplayID displays[32];
    uint32_t count = 0;
    CGGetDisplaysWithRect(rect, 32, displays, &count);
    for (uint32_t i = 0; i < count; i++)
        if (!isWindowStage(displays[i]))
            return false;
    return true;
}

static NSString *homeKey(void) { return [NSString stringWithFormat:@"home of %u", mirror.selected]; }

// Where the window belongs, whose it is, and the size it has if it couldn't be
// put back.
static void leaveNote(CGSize left) {
    NSString *note =
        [@[ NSStringFromRect(place.home), @(owner.processIdentifier), NSStringFromSize(left) ]
            componentsJoinedByString:@"|"];
    [NSUserDefaults.standardUserDefaults setObject:note forKey:homeKey()];
}

// Another session may have the window already, such as the one before a
// reconnect. Then only that one saw where it was, and left a note. So did one
// whose app gave no answer in the end.
static void rememberHome(CGRect rect) {
    NSArray *note =
        [[NSUserDefaults.standardUserDefaults stringForKey:homeKey()] componentsSeparatedByString:@"|"];
    bool astray = note.count == 3 && [note[1] intValue] == owner.processIdentifier &&
                  CGSizeEqualToSize(NSSizeFromString(note[2]), rect.size);
    if (astray || onStage(rect)) {
        place.home = NSRectFromString(note.firstObject ?: @"");
        return;
    }
    place.home = rect;
    leaveNote(CGSizeZero);
}

// Whether the note has served its purpose. It hasn't if the window is no longer
// this session's to move, since a newer one or a person at the Mac has.
static bool bringHome(void) {
    CGRect server, current, home = place.home;
    if (CGRectIsEmpty(home))
        return false;
    if (!serverFrame(&server))
        return true;
    // Don't wait long for an app that hangs.
    AXUIElementSetMessagingTimeout(mirror.window, 0.5);
    if (!windowFrame(&current) || [attribute(mirror.window, CFSTR("AXFullScreen")) boolValue]) {
        // The next session may have more luck.
        leaveNote(server.size);
        return false;
    }
    bool staged = place.stage && CGRectIntersectsRect(server, CGDisplayBounds(place.stage));
    if (!staged && !CGRectEqualToRect(current, place.placed))
        return false;
    if (onStage(home)) {
        // Its display is gone.
        CGRect area = windowArea(CGDisplayBounds(onlineMainDisplay()));
        home.size = fitWindow(home.size, area);
        home.origin = windowOrigin(home.origin, home.size, area);
    }
    home = accessibilityArea(home, server, current);
    // The display a window is on can limit its size, and that its place.
    for (int pass = 0; pass < 2 && !CGRectEqualToRect(home, current); pass++) {
        setWindowValue(kAXPositionAttribute, kAXValueCGPointType, &home.origin);
        setWindowValue(kAXSizeAttribute, kAXValueCGSizeType, &home.size);
        if (!windowFrame(&current))
            break;
    }
    return true;
}

// At the end of the session, whatever the reason.
void restoreWindow(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        if (owner)
            restoreFront(owner.processIdentifier);
        [place.lock lock];
        NSUserDefaults *notes = NSUserDefaults.standardUserDefaults;
        if (bringHome())
            [notes removeObjectForKey:homeKey()];
        // Exiting right away would lose that.
        [notes synchronize];
    });
}

static void resizeMirror(CGSize requested) {
    Boolean resizable = false;
    CGRect current;
    if (identifier(mirror.window) != mirror.selected ||
        [attribute(mirror.window, CFSTR("AXFullScreen")) boolValue] ||
        AXUIElementIsAttributeSettable(mirror.window, kAXSizeAttribute, &resizable) !=
            kAXErrorSuccess ||
        !resizable || !windowFrame(&current))
        return;
    CGRect server;
    if (!serverFrame(&server) || CGRectIsEmpty(server))
        return;
    // It may not have got to the stage, or a session before this one ended late and
    // took it home from there. Another display limits its size.
    CGRect stage = place.stage && !onStage(server) ? CGDisplayBounds(place.stage) : CGRectZero;
    CGRect area = accessibilityArea(windowArea(CGRectIsEmpty(stage) ? server : stage), server, current);
    if (CGRectIsEmpty(area))
        return;
    CGSize wanted = fitWindow(requested, area);
    CGSize size = wanted;
    for (int pass = 0; pass < 2; pass++) {
        // macOS can limit growth to the space below and right of the origin.
        CGPoint origin = windowOrigin(current.origin, size, area);
        if (!CGPointEqualToPoint(origin, current.origin))
            setWindowValue(kAXPositionAttribute, kAXValueCGPointType, &origin);
        if (CGSizeEqualToSize(current.size, size))
            return;
        setWindowValue(kAXSizeAttribute, kAXValueCGSizeType, &size);
        if (!windowFrame(&current))
            return;
        size = constrainedWindow(wanted, current.size, area);
    }
}

static void fitMirror(CGSize requested) {
    [place.lock lock];
    CGRect before, after;
    bool known = windowFrame(&before);
    resizeMirror(requested);
    if (known && windowFrame(&after)) {
        place.settled = after.size;
        if (!CGRectEqualToRect(before, after))
            place.placed = after;
    }
    [place.lock unlock];
}

static CGSize wantedSize(void) {
    @synchronized(owner) {
        return shared.wanted;
    }
}

CGPoint keepOffEdges(CGPoint point) {
    if (!mirror.selected)
        return point;
    @synchronized(owner) {
        // With a menu or a dialog, these are the bounds of all of them.
        if (CGSizeEqualToSize(shared.wanted, CGSizeZero) || secondary.count)
            return point;
        return insideWindow(point, shared.bounds);
    }
}

// A double click on the title and some buttons resize a window, too. Give it back
// the size that it has on the viewer's side, once macOS has animated the change.
static void keepSize(CGSize before) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 500 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        CGSize wanted = wantedSize();
        CGRect current;
        if (CGSizeEqualToSize(wanted, CGSizeZero) || !mirror.window || isQuiet() ||
            CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, kCGMouseButtonLeft) ||
            !windowFrame(&current) || CGSizeEqualToSize(current.size, place.settled))
            return;
        if (CGSizeEqualToSize(current.size, before))
            fitMirror(wanted);
        else
            keepSize(current.size);
    });
}

// Pixels of a point on the viewer's screen. Only for the main thread.
static double viewerDensity = 2;
static CGSize pixels(CGRect window);

bool resizeWindow(int w, int h, double density) {
    if (!mirror.selected)
        return false;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (viewerDensity != density) {
            // The window may keep its size, so this doesn't follow from it.
            viewerDensity = density;
            CGSize size = pixels(inputBounds(0));
            resizeCapture(size.width, size.height);
        }
        if (mirror.window) {
            CGSize wanted = CGSizeMake(w / density, h / density);
            @synchronized(owner) {
                shared.wanted = wanted;
            }
            fitMirror(wanted);
        }
    });
    return true;
}

CGRect inputBounds(CGDirectDisplayID display) {
    if (!mirror.selected)
        return CGDisplayBounds(display);
    @synchronized(owner) {
        return shared.bounds;
    }
}

static CGRect textBounds(AXUIElementRef element, CFStringRef key, CFTypeRef range) {
    CFTypeRef value = NULL;
    CGRect rect = CGRectNull;
    if (!range ||
        AXUIElementCopyParameterizedAttributeValue(element, key, range, &value) != kAXErrorSuccess)
        return rect;
    return unpack(CFBridgingRelease(value), kAXValueCGRectType, &rect) ? rect : CGRectNull;
}

static CGRect characterBounds(AXUIElementRef element, CFIndex start, CFIndex length) {
    CFRange range = CFRangeMake(start, length);
    id value = CFBridgingRelease(AXValueCreate(kAXValueCFRangeType, &range));
    return textBounds(element, kAXBoundsForRangeParameterizedAttribute, (__bridge CFTypeRef)value);
}

// Where the focused app types next, in screen points. Null if it doesn't say.
static CGRect caretRect(AXUIElementRef app) {
    id focus = attribute(app, kAXFocusedUIElementAttribute);
    AXUIElementRef element = (__bridge AXUIElementRef)focus;
    if (!element)
        return CGRectNull;
    AXUIElementSetMessagingTimeout(element, 0.2);
    CFRange range;
    if (unpack(attribute(element, kAXSelectedTextRangeAttribute), kAXValueCFRangeType, &range)) {
        CGRect caret = characterBounds(element, range.location, 0);
        if (caret.size.height > 0) {
            CGRect field;
            if (!elementFrame(element, &field))
                field = caret;
            return caretBounds(caret, characterBounds(element, 0, 0), characterBounds(element, 0, 1),
                               field);
        }
        // Others have no bounds for an empty range, just for characters.
        caret = range.location > 0 ? characterBounds(element, range.location - 1, 1) : CGRectNull;
        if (caret.size.height > 0)
            return CGRectMake(CGRectGetMaxX(caret), caret.origin.y, 0, caret.size.height);
    }
    // Parts of web pages have a different kind of range.
    id marker = attribute(element, CFSTR("AXSelectedTextMarkerRange"));
    return textBounds(element, CFSTR("AXBoundsForTextMarkerRange"), (__bridge CFTypeRef)marker);
}

void reportCaret(CGDirectDisplayID screen, int waitMs) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    static atomic_uint newest;
    dispatch_once(&once, ^{
        queue = dispatch_queue_create("io.github.unayung.omaportal.caret", DISPATCH_QUEUE_SERIAL);
    });
    unsigned request = atomic_fetch_add(&newest, 1) + 1;
    // A slow app must not hold up the input thread.
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, waitMs * (int64_t)NSEC_PER_MSEC), queue, ^{
        if (atomic_load(&newest) != request)
            return;
        AXUIElementRef app = mirror.selected ? mirror.app : NULL;
        app = app ? (AXUIElementRef)CFRetain(app) : AXUIElementCreateSystemWide();
        uint16_t units[4] = {0};
        pointerRect(caretRect(app), inputBounds(screen), units);
        CFRelease(app);
        uint8_t record[sizeof units];
        for (size_t i = 0; i < sizeof record; i++)
            record[i] = i % 2 ? units[i / 2] & 0xff : units[i / 2] >> 8;
        omaportalRecord(RECORD_CARET, record, sizeof record);
    });
}

// Keys go directly to the verified process. Pointer clicks need macOS hit
// testing, so verify the actual topmost AX window before posting a press.
bool deliverInput(CGEventRef event, uint8_t kind, bool down) {
    if (!mirror.selected || (kind == 'w' && !owner.terminated)) {
        if (mirror.selected)
            useFront();
        CGEventPost(kCGHIDEventTap, event);
        return true;
    }
    if (!mirror.window || owner.terminated)
        return false;
    // An app that waits for the Linux clipboard sees no pointer. Asking it
    // about every move would hold up what it waits for.
    if (linuxWanted() && (kind == 'M' || kind == 'W'))
        return false;
    bool release = (kind == 'K' || kind == 'B') && !down;
    if (!release && kind == 'K') {
        if (!acceptsKeys()) {
            reportFocusBlocked();
            refreshWindowsAsync();
            return false;
        }
    } else if (!release && !focused()) {
        // Only an intentional press may bring the Mac window forward.
        if (kind != 'B' || !down)
            return false;
        focusWindow();
        if (!focused()) {
            refreshWindowsAsync();
            return false;
        }
    }
    // A wheel turns on and on. There is no point in asking a busy app each time.
    if (kind == 'W' && isQuiet())
        return false;
    if ((kind == 'B' && down) || kind == 'W') {
        float patience = hangs(&silence, monotonicSeconds()) ? GlancePatience : ClickPatience;
        AXUIElementRef element = elementAtPoint(CGEventGetLocation(event), patience);
        if (element)
            AXUIElementSetMessagingTimeout(element, ClickPatience);
        bool hit = included(element) ||
                   included((__bridge AXUIElementRef)attribute(element, kAXWindowAttribute)) ||
                   included((__bridge AXUIElementRef)attribute(element, kAXTopLevelUIElementAttribute));
        pid_t pid = 0;
        if (element && AXUIElementGetPid(element, &pid) == kAXErrorSuccess &&
            pid == owner.processIdentifier) {
            NSString *role = attribute(element, kAXRoleAttribute);
            if ([role isEqual:@"AXMenuItem"] || [role isEqual:@"AXMenu"])
                hit = true;
        }
        if (!hit) {
            reportHitBlocked(element);
            if (element)
                CFRelease(element);
            refreshWindowsAsync();
            return false;
        }
        if (element)
            CFRelease(element);
    }
    if (kind == 'K' || kind == 'B')
        atomic_store(down ? &lastPressNs : &lastReleaseNs, monotonicNs());
    if ((!release && (kind == 'K' || kind == 'B')) || kind == 'W')
        publishBlocked(0, 0, false);
    useFront();
    if (kind == 'K')
        CGEventPostToPid(owner.processIdentifier, event);
    else
        CGEventPost(kCGHIDEventTap, event);
    if (kind == 'B' && release)
        keepSize(CGSizeZero);
    return true;
}

static CGSize pixels(CGRect window) {
    CGDirectDisplayID display;
    uint32_t count = 0;
    CGPoint middle = CGPointMake(CGRectGetMidX(window), CGRectGetMidY(window));
    CGDisplayModeRef mode = NULL;
    if (!CGGetDisplaysWithPoint(middle, 1, &display, &count) && count)
        mode = CGDisplayCopyDisplayMode(display);
    CGFloat density = 2;
    if (mode && CGDisplayModeGetWidth(mode))
        density = (CGFloat)CGDisplayModeGetPixelWidth(mode) / CGDisplayModeGetWidth(mode);
    CGDisplayModeRelease(mode);
    return pictureSize(window.size, density, MAX_DIMENSION, viewerDensity);
}

// Scan on-screen windows of the owning app in front-to-back order, updating
// visibility provenance and returning visible rows strictly above `mirror.selected`.
static NSArray<NSDictionary *> *scanOwnerWindowsAbove(BOOL recordAppeared, double now) {
    NSArray *allRows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    NSMutableSet<NSNumber *> *current = [NSMutableSet set];
    NSMutableArray<NSDictionary *> *above = [NSMutableArray array];
    bool seenSelected = false;
    for (NSDictionary *row in allRows) {
        NSNumber *number = row[(__bridge id)kCGWindowNumber];
        if (!number)
            continue;
        if (number.unsignedIntValue == mirror.selected) {
            seenSelected = true;
            continue;
        }
        if ([row[(__bridge id)kCGWindowOwnerPID] intValue] != owner.processIdentifier)
            continue;
        CGRect rect;
        if (!rowBounds(row, &rect) || [row[(__bridge id)kCGWindowAlpha] doubleValue] <= 0)
            continue;
        [current addObject:number];
        if (![seenOnScreen containsObject:number]) {
            [seenOnScreen addObject:number];
            if (recordAppeared)
                appearedAt[number] = @(now);
        }
        if (!seenSelected)
            [above addObject:row];
    }
    NSMutableSet<NSNumber *> *gone = [seenOnScreen mutableCopy];
    [gone minusSet:current];
    for (NSNumber *old in gone) {
        [seenOnScreen removeObject:old];
        [appearedAt removeObjectForKey:old];
        [spawnedChildren removeObject:old];
        [unshareable removeObject:old];
    }
    return above;
}

// Resolve inline attached UI (sheets, dialogs, popups) while spawning separate
// viewer windows for floating panels (layer 3..100) and remote-triggered child
// windows (layer 0) via the pure `classifyCompanion` policy.
static NSDictionary<NSNumber *, NSValue *> *companions(CGRect parent) {
    static NSDictionary *latest;
    if (!mirror.window || owner.terminated) {
        mirror.wasFocused = false;
        mirror.modal = 0;
        return latest = @{};
    }
    double now = monotonicSeconds();
    NSArray<NSDictionary *> *above = scanOwnerWindowsAbove(owner.active, now);
    if (!owner.active) {
        mirror.wasFocused = false;
        mirror.modal = 0;
        return latest = @{};
    }
    id window = nil;
    bool said = askKeyWindow(&window);
    AXUIElementRef key = (__bridge AXUIElementRef)window;
    CGWindowID focusedWid = identifier(key);
    bool modal = focusedWid && focusedWid != mirror.selected && mirror.wasFocused &&
                 ([attribute(key, kAXModalAttribute) boolValue] ||
                  [attribute(key, kAXRoleAttribute) isEqual:@"AXSheet"] ||
                  [attribute(key, kAXSubroleAttribute) isEqual:@"AXDialog"]);
    // Many apps are busy when they open a dialog. It must not get lost.
    if (!said || isQuiet())
        return latest ?: @{};
    if (focusedWid == mirror.selected)
        mirror.modal = 0;
    else if (modal)
        mirror.modal = focusedWid;

    double lastPress = (double)atomic_load(&lastPressNs) * 1e-9;
    double lastRelease = (double)atomic_load(&lastReleaseNs) * 1e-9;
    NSMutableDictionary *result = [NSMutableDictionary dictionary];
    for (NSDictionary *row in above) {
        NSNumber *number = row[(__bridge id)kCGWindowNumber];
        CGRect rect;
        if (!rowBounds(row, &rect))
            continue;
        int layer = [row[(__bridge id)kCGWindowLayer] intValue];
        rect = companionRect(layer, rect, parent);
        if (CGRectIsEmpty(rect))
            continue;
        CGRect chosen = companionIsPopupLayer(layer) ? popupRect(rect) : rect;
        CompanionCandidate candidate = {
            .wid = number.unsignedIntValue,
            .layer = layer,
            .rect = chosen,
            .alreadySpawned = [spawnedChildren containsObject:number],
            .unshareable = [unshareable containsObject:number],
            .appearedAt = [appearedAt[number] doubleValue],
        };
        CompanionAction decision = classifyCompanion(
            candidate, parent, mirror.selected, mirror.layer, focusedWid, mirror.modal,
            mirror.wasFocused, lastPress, lastRelease, now);
        switch (decision) {
        case CompanionIgnore:
            break;
        case CompanionComposite:
            result[number] = [NSValue valueWithRect:chosen];
            break;
        case CompanionSpawnFloat:
        case CompanionSpawnTile:
            [spawnedChildren addObject:number];
            spawnChildWindow(candidate.wid, decision == CompanionSpawnFloat,
                             row[(__bridge id)kCGWindowName]);
            break;
        }
    }
    mirror.wasFocused = (focusedWid == mirror.selected) ||
                        (mirror.modal != 0 && focusedWid == mirror.modal);
    return latest = mirror.wasFocused ? result : @{};
}

static void setGeometry(CGRect rect, SCContentFilter *filter) {
    if (filter || !CGRectEqualToRect(rect, shared.bounds))
        omaportalGeometryChanged();
    CGSize prior = shared.bounds.size;
    @synchronized(owner) {
        shared.bounds = rect;
    }
    CGRect crop = CGRectIsEmpty(mirror.groupDisplay)
                      ? CGRectZero
                      : CGRectOffset(rect, -mirror.groupDisplay.origin.x,
                                     -mirror.groupDisplay.origin.y);
    updateGroup(filter, crop);
    if (!CGSizeEqualToSize(prior, rect.size)) {
        CGSize size = pixels(rect);
        resizeCapture(size.width, size.height);
    }
}

static void trackGroup(CGRect parent) {
    NSDictionary *extras = companions(parent);
    NSSet *ids = [NSSet setWithArray:extras.allKeys];
    if (mirror.resolving)
        return;
    if ([ids isEqualToSet:secondary]) {
        CGRect rect = parent;
        for (NSValue *value in extras.allValues)
            rect = CGRectUnion(rect, value.rectValue);
        if (!CGRectIsEmpty(mirror.groupDisplay))
            rect = groupCaptureRect(rect, mirror.groupDisplay);
        setGeometry(rect, nil);
        return;
    }
    mirror.resolving = true;
    [SCShareableContent
        getShareableContentExcludingDesktopWindows:YES
                               onScreenWindowsOnly:YES
                                 completionHandler:^(SCShareableContent *content, NSError *error) {
                                     dispatch_async(dispatch_get_main_queue(), ^{
                                         mirror.resolving = false;
                                         if (error || owner.terminated)
                                             return;
                                         SCWindow *base = nil;
                                         NSMutableArray *windows = [NSMutableArray array];
                                         NSMutableSet<NSNumber *> *foundIds = [NSMutableSet set];
                                         for (SCWindow *w in content.windows) {
                                             if (w.owningApplication.processID !=
                                                 owner.processIdentifier)
                                                 continue;
                                             if (w.windowID == mirror.selected)
                                                 base = w;
                                             else if ([ids containsObject:@(w.windowID)]) {
                                                 [windows addObject:w];
                                                 [foundIds addObject:@(w.windowID)];
                                             }
                                         }
                                         if (!base)
                                             return;
                                         if (foundIds.count != ids.count) {
                                             NSMutableSet *missing = [ids mutableCopy];
                                             [missing minusSet:foundIds];
                                             [unshareable unionSet:missing];
                                             if ([foundIds isEqualToSet:secondary])
                                                 return;
                                         }
                                         CGRect rect = base.frame;
                                         SCContentFilter *filter = nil;
                                         if (!foundIds.count) {
                                             mirror.groupDisplay = CGRectZero;
                                             filter = [[SCContentFilter alloc]
                                                 initWithDesktopIndependentWindow:base];
                                         } else {
                                             for (SCWindow *w in windows) {
                                                 NSValue *tight = extras[@(w.windowID)];
                                                 rect = CGRectUnion(
                                                     rect, tight ? tight.rectValue : w.frame);
                                             }
                                             [windows addObject:base];
                                             SCDisplay *bestDisplay = nil;
                                             CGFloat bestOverlap = 0;
                                             for (SCDisplay *display in content.displays) {
                                                 if (CGRectContainsRect(display.frame, rect)) {
                                                     bestDisplay = display;
                                                     break;
                                                 }
                                                 CGRect overlap =
                                                     CGRectIntersection(display.frame, base.frame);
                                                 CGFloat area = CGRectIsEmpty(overlap)
                                                                    ? 0
                                                                    : overlap.size.width *
                                                                          overlap.size.height;
                                                 if (area > bestOverlap) {
                                                     bestOverlap = area;
                                                     bestDisplay = display;
                                                 }
                                             }
                                             if (bestDisplay) {
                                                 mirror.groupDisplay = bestDisplay.frame;
                                                 rect = groupCaptureRect(rect, mirror.groupDisplay);
                                                 filter = [[SCContentFilter alloc]
                                                      initWithDisplay:bestDisplay
                                                     includingWindows:windows];
                                                 filter.includeMenuBar = NO;
                                             }
                                         }
                                         if (!filter)
                                             return;
                                         @synchronized(owner) {
                                             secondary = [foundIds copy];
                                         }
                                         setGeometry(rect, filter);
                                     });
                                 }];
}

void trackWindow(void) {
    CGRect rect;
    NSString *title = nil;
    if (!windowInfo(mirror.selected, mirror.layer > 0, false, &rect, NULL, &title)) {
        omaportalRecord(RECORD_END, NULL, 0);
        omaportalExit(0);
    }
    tellTitle(title);
    if (CGRectIsEmpty(rect))
        return;
    trackGroup(rect);
    SharedState snap;
    bool candJoined = false;
    @synchronized(owner) {
        snap = shared;
        candJoined = snap.blockedState == 1 && snap.blockedCandidate != 0 &&
                     [secondary containsObject:@(snap.blockedCandidate)];
    }
    if (snap.blockedState != 0 &&
        (candJoined || (!snap.blockedByHitTest && focused()) ||
         (snap.blockedByHitTest && monotonicSeconds() >= snap.blockedUntil))) {
        publishBlocked(0, 0, false);
    }
}

// Stage controllable layer-0 app windows onto a secondary 4096x3072 (2048x1536 @2x)
// virtual display so they can resize freely at Retina scale without hitting the
// primary screen's Dock/visibleFrame ceiling or being occluded by desktop windows.
// That is tall enough for a tile on a display with 1440 lines. A window that doesn't
// fit is smaller than its tile, and gets blurry as the viewer enlarges it.
static void stageWindowIfEligible(void) {
    if (!mirror.window || mirror.layer != 0 ||
        [attribute(mirror.window, CFSTR("AXFullScreen")) boolValue])
        return;
    CGRect current, server;
    if (!windowFrame(&current) || !serverFrame(&server) || CGRectIsEmpty(server))
        return;
    rememberHome(server);
    CGDirectDisplayID stageID = place.stage = createWindowStage(4096, 3072);
    if (!stageID)
        return;
    CGRect stageBounds = CGRectZero;
    for (int i = 0; i < 20; i++) {
        if (CGDisplayIsOnline(stageID) && CGDisplayIsActive(stageID)) {
            stageBounds = CGDisplayBounds(stageID);
            if (!CGRectIsEmpty(stageBounds))
                break;
        }
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.015]];
    }
    if (CGRectIsEmpty(stageBounds))
        return;
    NSScreen *stageScreen = screenForDisplay(stageID);
    CGRect area = stageScreen
                      ? windowWorkArea(stageBounds, stageScreen.frame, stageScreen.visibleFrame)
                      : CGRectMake(stageBounds.origin.x, stageBounds.origin.y + 30.,
                                   stageBounds.size.width, MAX(1., stageBounds.size.height - 30.));
    CGRect axArea = accessibilityArea(area, server, current);
    CGPoint targetOrigin = CGPointMake(axArea.origin.x + 20., axArea.origin.y + 20.);
    setWindowValue(kAXPositionAttribute, kAXValueCGPointType, &targetOrigin);
    for (int i = 0; i < 12; i++) {
        CGRect moved;
        if (serverFrame(&moved) && CGRectIntersectsRect(moved, stageBounds)) {
            shared.bounds = moved;
            return;
        }
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.015]];
    }
}

void startWindow(SCWindow *target, int rate, bool allowed) {
    mirror = (MirrorState){.selected = target.windowID, .layer = (int)target.windowLayer};
    place.lock = [NSLock new];
    shared = (SharedState){.bounds = target.frame};
    owner = [NSRunningApplication
        runningApplicationWithProcessIdentifier:target.owningApplication.processID];
    if (!owner)
        fail(@"Application closed");
    secondary = [NSSet set];
    seenOnScreen = [NSMutableSet set];
    appearedAt = [NSMutableDictionary dictionary];
    spawnedChildren = [NSMutableSet set];
    unshareable = [NSMutableSet set];
    scanOwnerWindowsAbove(NO, monotonicSeconds());
    limitAnswers(Patience);
    if (allowed) {
        attachInput();
        stageWindowIfEligible();
    }
    CGSize size = pixels(shared.bounds);
    bool control = mirror.window != NULL;
    sendGreeting(size.width, size.height, control, shared.bounds.size);
    startWindowVideo(target, size.width, size.height, rate, !control);
    if (control) {
        shareFront(owner.processIdentifier);
        watchCursor(NO, UINT32_MAX);
    }
    watchAwake(owner.processIdentifier);
    [NSTimer scheduledTimerWithTimeInterval:0.1
                                    repeats:YES
                                      block:^(NSTimer *timer __unused) {
                                          // Pongs and audio can continue indefinitely after a lock
                                          // has stopped ScreenCaptureKit from delivering pictures.
                                          if (sessionLocked()) {
                                              [timer invalidate];
                                              omaportalReconnect();
                                              return;
                                          }
                                          trackWindow();
                                      }];
    startReader(0, control);
}
