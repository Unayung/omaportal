// The item in the menu bar. The manager starts it and says what there is to show,
// a line of JSON at a time. It ends when the manager does.
#import "Viewer.h"
#import <AppKit/AppKit.h>

// The most important state comes first.
static NSArray<NSString *> *states(void) {
    return @[ @"offline", @"connecting", @"connected", @"idle" ];
}

static NSString *label(NSString *state) {
    return @{
        @"offline" : @"Offline",
        @"connecting" : @"Connecting…",
        @"connected" : @"Connected",
        @"idle" : @"Not connected",
    }[state];
}

// Something comes out of the portal, or doesn't. The menu bar has one color for
// all of them, so their shapes tell the states apart.
static NSImage *portal(NSString *state) {
    BOOL open = [state isEqual:@"connected"] || [state isEqual:@"idle"];
    NSImage *image = [NSImage
         imageWithSize:NSMakeSize(16, 16)
               flipped:YES
        drawingHandler:^BOOL(NSRect all __unused) {
            NSBezierPath *line = [NSBezierPath bezierPath], *area = [NSBezierPath bezierPath];
            NSRect ring = NSMakeRect(2, 2, 5.5, 12);
            [line appendBezierPathWithOvalInRect:ring];
            if (open) {
                [NSGraphicsContext saveGraphicsState];
                // The window covers a part of it.
                NSBezierPath *around = [NSBezierPath bezierPathWithRect:NSMakeRect(0, 0, 16, 16)];
                [around appendBezierPathWithRect:NSMakeRect(5.25, 3.5, 4, 9)];
                around.windingRule = NSWindingRuleEvenOdd;
                [around addClip];
                line.lineWidth = 1.5;
                [line stroke];
                [NSGraphicsContext restoreGraphicsState];
                [line removeAllPoints];
                BOOL full = [state isEqual:@"connected"];
                NSRect window = full ? NSMakeRect(5.25, 5, 9.75, 6) : NSMakeRect(5.25, 5.75, 9, 4.5);
                [full ? area : line appendBezierPathWithRoundedRect:window xRadius:1 yRadius:1];
            } else if ([state isEqual:@"connecting"]) {
                for (CGFloat x = 9.9; x < 15; x += 2.5)
                    [area appendBezierPathWithOvalInRect:NSMakeRect(x - 1, 7, 2, 2)];
            } else {
                [line moveToPoint:NSMakePoint(10, 5.75)];
                [line lineToPoint:NSMakePoint(14.5, 10.25)];
                [line moveToPoint:NSMakePoint(14.5, 5.75)];
                [line lineToPoint:NSMakePoint(10, 10.25)];
            }
            line.lineWidth = 1.5;
            [line stroke];
            [area fill];
            return YES;
        }];
    image.template = YES;
    return image;
}

@interface Tray : NSObject <NSApplicationDelegate>
@property NSString *program;
@property NSMenu *menu;
@property NSString *state;
@property NSString *summary;
@end

@implementation Tray

- (void)open:(NSArray<NSString *> *)arguments {
    NSWorkspaceOpenConfiguration *another = [NSWorkspaceOpenConfiguration configuration];
    // This is a part of the same app, and so is whatever shares a window.
    another.createsNewApplicationInstance = YES;
    another.arguments = arguments;
    [NSWorkspace.sharedWorkspace openApplicationAtURL:NSBundle.mainBundle.bundleURL
                                        configuration:another
                                    completionHandler:nil];
}

- (void)launcher:(id)sender {
    [self open:@[]];
}

- (void)share:(id)sender {
    [self open:@[ @"--share" ]];
}

- (BOOL)applicationShouldHandleReopen:(NSApplication *)app hasVisibleWindows:(BOOL)visible {
    [self open:@[]];
    return NO;
}

- (void)manage:(NSMenuItem *)item {
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:self.program];
    task.arguments = [@[ @"manager" ] arrayByAddingObjectsFromArray:item.representedObject];
    task.standardInput = task.standardOutput = task.standardError =
        NSFileHandle.fileHandleWithNullDevice;
    [task launchAndReturnError:nil];
}

- (NSMenuItem *)add:(NSString *)title action:(SEL)action {
    NSMenuItem *item = [self.menu addItemWithTitle:title action:action keyEquivalent:@""];
    item.target = self;
    return item;
}

// Whether it makes sense.
- (BOOL)show:(NSData *)line {
    NSDictionary *status = [NSJSONSerialization JSONObjectWithData:line options:0 error:nil];
    if (![status isKindOfClass:NSDictionary.class])
        return NO;
    if (!self.menu)
        self.menu = [NSMenu new];
    [self.menu removeAllItems];
    [self add:@"Open Omaportal" action:@selector(launcher:)];
    [self.menu addItem:NSMenuItem.separatorItem];
    NSMutableArray<NSString *> *lines = [NSMutableArray array];
    self.state = @"idle";
    for (NSDictionary *computer in status[@"machines"]) {
        NSString *host = computer[@"host"], *state = computer[@"state"];
        [lines addObject:computer[@"reason"]
                             ?: [NSString stringWithFormat:@"%@ · %@", host, label(state) ?: state]];
        [self add:lines.lastObject action:nil].toolTip = computer[@"hint"];
        [self add:[@"Reconnect " stringByAppendingString:host] action:@selector(manage:)]
            .representedObject = @[ @"reconnect", @"--machine", computer[@"id"] ];
        if ([states() indexOfObject:state] < [states() indexOfObject:self.state])
            self.state = state;
    }
    if (!lines.count) {
        [lines addObject:@"No computers yet"];
        [self add:lines.lastObject action:nil];
    }
    self.summary = [lines componentsJoinedByString:@"\n"];
    [self.menu addItem:NSMenuItem.separatorItem];
    [self add:@"Share this Mac…" action:@selector(share:)];
    BOOL starts = [status[@"autostart"] boolValue];
    NSMenuItem *login = [self add:@"Start at Login" action:@selector(manage:)];
    login.representedObject = @[ @"autostart", starts ? @"off" : @"on" ];
    login.state = starts ? NSControlStateValueOn : NSControlStateValueOff;
    return YES;
}

@end

void omaportal_tray(const char *program) {
    @autoreleasepool {
        Tray *tray = [Tray new];
        tray.program = @(program);
        NSApplication *app = NSApplication.sharedApplication;
        app.activationPolicy = NSApplicationActivationPolicyAccessory;
        app.delegate = tray;
        NSStatusItem *item = [NSStatusBar.systemStatusBar statusItemWithLength:NSSquareStatusItemLength];
        NSMutableData *heard = [NSMutableData data];
        NSFileHandle.fileHandleWithStandardInput.readabilityHandler = ^(NSFileHandle *input) {
            NSData *more = input.availableData;
            if (!more.length)
                exit(0);
            dispatch_async(dispatch_get_main_queue(), ^{
                [heard appendData:more];
                for (;;) {
                    const char *start = heard.bytes, *end = memchr(start, '\n', heard.length);
                    if (!end)
                        break;
                    size_t length = end - start;
                    if ([tray show:[heard subdataWithRange:NSMakeRange(0, length)]]) {
                        item.menu = tray.menu;
                        item.button.image = portal(tray.state);
                        item.button.toolTip = tray.summary;
                        item.button.accessibilityLabel = @"Omaportal";
                    }
                    [heard replaceBytesInRange:NSMakeRange(0, length + 1) withBytes:NULL length:0];
                }
            });
        };
        [app run];
    }
}
