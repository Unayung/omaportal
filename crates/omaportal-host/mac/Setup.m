#import "Host.h"
#import <SystemConfiguration/SystemConfiguration.h>

static void openSettings(NSString *pane) {
    NSString *url = [@"x-apple.systempreferences:" stringByAppendingString:pane];
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:url]];
}

@interface HostSetupController : NSObject
@end

@implementation HostSetupController

+ (void)screenSettings:(id)sender {
    if (!(omaportalStatus() & 1))
        CGRequestScreenCaptureAccess();
    openSettings(@"com.apple.preference.security?Privacy_ScreenCapture");
}

+ (void)controlSettings:(id)sender {
    if (!AXIsProcessTrusted())
        AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)
                                          @{(__bridge id)kAXTrustedCheckOptionPrompt : @YES});
    openSettings(@"com.apple.preference.security?Privacy_Accessibility");
}

+ (void)sharingSettings:(id)sender {
    openSettings(@"com.apple.Sharing-Settings.extension");
}

+ (void)show {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Share this Mac";
    alert.informativeText =
        @"Your other computers can open its windows once you allow Screen Recording, "
         "and use them once you allow Accessibility. Come back here after a change.";
    [alert addButtonWithTitle:@"Done"];

    NSTextField *capture = [NSTextField labelWithString:@""];
    NSTextField *control = [NSTextField labelWithString:@""];
    void (^refresh)(NSNotification *) = ^(NSNotification *note __unused) {
        unsigned status = omaportalStatus();
        capture.stringValue = (status & 1) ? @"Allowed" : @"Required";
        control.stringValue = (status & 6) == 6 ? @"Allowed" : @"View only";
    };
    refresh(nil);
    NSGridView *permissions = [NSGridView gridViewWithViews:@[
        @[
            [NSTextField labelWithString:@"Screen Recording"], capture,
            [NSButton buttonWithTitle:@"Settings…" target:self action:@selector(screenSettings:)]
        ],
        @[
            [NSTextField labelWithString:@"Accessibility"], control,
            [NSButton buttonWithTitle:@"Settings…" target:self action:@selector(controlSettings:)]
        ]
    ]];
    permissions.rowAlignment = NSGridRowAlignmentFirstBaseline;
    permissions.columnSpacing = 18;

    NSString *local = CFBridgingRelease(SCDynamicStoreCopyLocalHostName(NULL));
    NSString *host =
        local.length ? [local stringByAppendingString:@".local"] : NSProcessInfo.processInfo.hostName;
    NSTextField *address =
        [NSTextField labelWithString:[NSString stringWithFormat:@"%@@%@", NSUserName(), host]];
    address.selectable = YES;
    address.font = [NSFont monospacedSystemFontOfSize:13 weight:NSFontWeightMedium];
    address.lineBreakMode = NSLineBreakByTruncatingMiddle;

    NSTextField *steps = [NSTextField
        wrappingLabelWithString:
            @"In General → Sharing, turn on Remote Login and allow your account. Keep this Mac logged "
            @"in. "
             "On the other computer, choose Add a computer in Omaportal and enter this address:"];
    NSTextField *hint = [NSTextField
        wrappingLabelWithString:@"Outside this network, take a hostname or VPN address that can be "
                                @"reached from there instead of "
                                 "the .local name. Others stay connected when you close this."];
    hint.textColor = NSColor.secondaryLabelColor;
    NSButton *sharing = [NSButton buttonWithTitle:@"Open Sharing Settings…"
                                           target:self
                                           action:@selector(sharingSettings:)];
    NSStackView *stack =
        [NSStackView stackViewWithViews:@[ permissions, steps, sharing, address, hint ]];
    stack.orientation = NSUserInterfaceLayoutOrientationVertical;
    stack.alignment = NSLayoutAttributeLeading;
    stack.spacing = 12;
    [stack.widthAnchor constraintEqualToConstant:380].active = YES;
    for (NSView *view in @[ steps, address, hint ])
        [view.widthAnchor constraintEqualToAnchor:stack.widthAnchor].active = YES;
    // Wrapping labels report their full height only after layout.
    [stack layoutSubtreeIfNeeded];
    stack.frame = (NSRect){NSZeroPoint, stack.fittingSize};
    alert.accessoryView = stack;

    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    id observer = [center addObserverForName:NSApplicationDidBecomeActiveNotification
                                      object:NSApp
                                       queue:nil
                                  usingBlock:refresh];
    [NSApp activate];
    [alert runModal];
    [center removeObserver:observer];
}

@end

@interface AppProcess : NSObject <NSApplicationDelegate>
@end

@implementation AppProcess

// Somebody opened the app. macOS takes whichever of its processes runs already, even one that
// shares a window with another computer.
- (BOOL)applicationShouldHandleReopen:(NSApplication *)app hasVisibleWindows:(BOOL)visible {
    NSWorkspaceOpenConfiguration *another = [NSWorkspaceOpenConfiguration configuration];
    another.createsNewApplicationInstance = YES;
    [NSWorkspace.sharedWorkspace openApplicationAtURL:NSBundle.mainBundle.bundleURL
                                        configuration:another
                                    completionHandler:nil];
    return NO;
}

@end

void becomeApp(void) {
    static AppProcess *process;
    process = [AppProcess new];
    NSApplication.sharedApplication.delegate = process;
}

bool linksComeHere(void) {
    NSURL *app = [NSWorkspace.sharedWorkspace
        URLForApplicationToOpenURL:[NSURL URLWithString:@"https://example.com"]];
    return app &&
           [[NSBundle bundleWithURL:app].bundleIdentifier isEqual:@"io.github.unayung.omaportal.links"];
}

void omaportalSetup(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [HostSetupController show];
    }
}
