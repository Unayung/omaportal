#import "../crates/omaportal-client/native/mac/desktop.m"
#include <assert.h>

// Whether a window that just opened asks for the front, and when it stops. Nothing here
// gets there: this app and its window only pretend.
static int asked, after;
static bool shown, seen;

@interface App : NSApplication
@end
@implementation App

- (BOOL)isActive {
    return asked >= after;
}

- (void)activateIgnoringOtherApps:(BOOL)flag {
    assert(flag);
    asked++;
}

@end

@interface Mirror : NSWindow
@end
@implementation Mirror

- (BOOL)isVisible {
    return shown;
}

- (void)makeKeyAndOrderFront:(id)sender {
    // This is behind the window with the keyboard.
    seen = false;
}

- (void)orderFrontRegardless {
    seen = true;
}

@end

void omaportal_scrolled(void *context __unused, uint8_t phase __unused, double up __unused,
                        double right __unused, double seconds __unused) {}

// How often it asks if macOS agrees after this many times. A busy Mac takes longer.
static int asks(int agrees, bool first) {
    Mirror *window = [[Mirror alloc] initWithContentRect:NSMakeRect(0, 0, 9, 9)
                                               styleMask:NSWindowStyleMaskBorderless
                                                 backing:NSBackingStoreBuffered
                                                   defer:YES];
    window.releasedWhenClosed = NO;
    asked = 0;
    after = agrees;
    seen = false;
    omaportal_front((__bridge void *)window, first);
    int before;
    do {
        before = asked;
        [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.5]];
    } while (asked != before);
    return asked;
}

int main(void) {
    @autoreleasepool {
        assert([App.sharedApplication isKindOfClass:App.class]);
        shown = true;
        // It is there already, or it takes a moment.
        assert(asks(0, true) == 0);
        assert(asks(3, true) == 3 && seen);
        // Whoever started this test isn't in front.
        assert(asks(1, false) == 0 && !seen);
        // macOS has its reasons.
        assert(asks(99, true) == 10 && seen);
        // Closed again.
        shown = false;
        assert(asks(1, true) == 0 && !seen);
    }
    return 0;
}
