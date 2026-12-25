// Where the viewer meets the desktop of a Mac.
#import "Viewer.h"
#import <AppKit/AppKit.h>

static void add(NSMenu *menu, NSString *title, SEL action) {
    // No shortcuts: whatever is typed belongs to the other computer.
    [menu addItemWithTitle:title action:action keyEquivalent:@""];
}

static NSMenu *submenu(NSMenu *bar, NSString *title) {
    NSMenuItem *item = [NSMenuItem new];
    item.submenu = [[NSMenu alloc] initWithTitle:title];
    [bar addItem:item];
    return item.submenu;
}

// SDL's own menu would take shortcuts away.
void omaportal_menu(void) {
    @autoreleasepool {
        NSMenu *bar = [NSMenu new];
        NSMenu *app = submenu(bar, @"");
        add(app, @"Hide", @selector(hide:));
        add(app, @"Hide Others", @selector(hideOtherApplications:));
        add(app, @"Show All", @selector(unhideAllApplications:));
        [app addItem:NSMenuItem.separatorItem];
        add(app, @"Quit", @selector(terminate:));
        NSMenu *window = submenu(bar, @"Window");
        add(window, @"Minimize", @selector(performMiniaturize:));
        add(window, @"Zoom", @selector(performZoom:));
        add(window, @"Full Screen", @selector(toggleFullScreen:));
        NSApp.mainMenu = bar;
        NSApp.windowsMenu = window;
    }
}

void omaportal_hide(void) {
    @autoreleasepool {
        [NSApp hide:nil];
    }
}

void omaportal_saved(const char *path) {
    @autoreleasepool {
        [NSDistributedNotificationCenter.defaultCenter
            postNotificationName:@"com.apple.DownloadFileFinished"
                          object:@(path)];
    }
}

static uint8_t phase(NSEvent *event) {
    switch (event.phase) {
    case NSEventPhaseBegan:
    case NSEventPhaseChanged:
    case NSEventPhaseStationary:
        return 1;
    case NSEventPhaseEnded:
        return 2;
    case NSEventPhaseMayBegin:
        return 3;
    case NSEventPhaseCancelled:
        return 4;
    default:
        return 0;
    }
}

// SDL doesn't say when fingers touch the trackpad and when they leave. With
// that, apps bounce at the end of a page and coast after a flick.
void *omaportal_scrolls(void *pointer, void *context) {
    @autoreleasepool {
        NSWindow *window = (__bridge NSWindow *)pointer;
        id monitor = [NSEvent
            addLocalMonitorForEventsMatchingMask:NSEventMaskScrollWheel
                                         handler:^NSEvent *(NSEvent *event) {
                                             if (event.window != window ||
                                                 event.momentumPhase != NSEventPhaseNone)
                                                 return event;
                                             // As SDL counts.
                                             double step = event.hasPreciseScrollingDeltas ? 0.1 : 1;
                                             omaportal_scrolled(
                                                 context, phase(event), event.scrollingDeltaY * step,
                                                 -event.scrollingDeltaX * step, event.timestamp);
                                             return event;
                                         }];
        return (void *)CFBridgingRetain(monitor);
    }
}

void omaportal_scrolls_free(void *scrolls) {
    @autoreleasepool {
        [NSEvent removeMonitor:CFBridgingRelease(scrolls)];
    }
}
