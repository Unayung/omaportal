#import <Cocoa/Cocoa.h>
#include <assert.h>

@interface NSAlert (SetupTest)
- (NSModalResponse)checkLayout;
@end

@interface NSWorkspace (SetupTest)
- (void)checkApplicationAtURL:(NSURL *)url
                configuration:(NSWorkspaceOpenConfiguration *)configuration
            completionHandler:(void (^)(NSRunningApplication *, NSError *))handler;
@end

// Lay out the real setup alert without showing it, and open nothing.
#define runModal checkLayout
#define openApplicationAtURL checkApplicationAtURL
#import "../crates/omaportal-host/mac/Setup.m"
#undef openApplicationAtURL
#undef runModal

static int controls, opened;

uint32_t omaportalStatus(void) { return 0; }

static void checkClear(NSView *view, NSView *accessory) {
    if (view.hidden || view == accessory)
        return;
    if ([view isKindOfClass:NSTextField.class] || [view isKindOfClass:NSButton.class]) {
        controls++;
        NSRect frame = NSInsetRect([accessory convertRect:view.bounds fromView:view], 1, 1);
        assert(!NSIntersectsRect(frame, accessory.bounds));
    }
    for (NSView *child in view.subviews)
        checkClear(child, accessory);
}

@implementation NSAlert (SetupTest)

- (NSModalResponse)checkLayout {
    [self layout];
    [self.window.contentView layoutSubtreeIfNeeded];
    checkClear(self.window.contentView, self.accessoryView);
    return NSModalResponseOK;
}

@end

@implementation NSWorkspace (SetupTest)

- (void)checkApplicationAtURL:(NSURL *)url
                configuration:(NSWorkspaceOpenConfiguration *)configuration
            completionHandler:(void (^)(NSRunningApplication *, NSError *))handler {
    assert([url isEqual:NSBundle.mainBundle.bundleURL]);
    assert(configuration.createsNewApplicationInstance);
    opened++;
}

@end

int main(void) {
    omaportalSetup();
    // The alert's title, description and Done button.
    assert(controls >= 3);
    // A process that shares something is not what somebody wants who opens the app.
    becomeApp();
    assert(![NSApp.delegate applicationShouldHandleReopen:NSApp hasVisibleWindows:NO]);
    assert(opened == 1);
}
