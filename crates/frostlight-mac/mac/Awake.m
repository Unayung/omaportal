#import "Host.h"
#import <IOKit/pwr_mgt/IOPMLib.h>

// Players and calls keep the display on through a power assertion of the app.
static bool keepsDisplayOn(pid_t app) {
    CFDictionaryRef copied = NULL;
    if (IOPMCopyAssertionsByProcess(&copied) != kIOReturnSuccess || !copied)
        return false;
    NSDictionary<NSNumber *, NSArray<NSDictionary *> *> *held = CFBridgingRelease(copied);
    NSArray *types = @[
        (__bridge id)kIOPMAssertPreventUserIdleDisplaySleep,
        (__bridge id)kIOPMAssertionTypeNoDisplaySleep
    ];
    for (NSDictionary *assertion in held[@(app)])
        if ([assertion[(__bridge id)kIOPMAssertionLevelKey] intValue] != kIOPMAssertionLevelOff &&
            [types containsObject:assertion[(__bridge id)kIOPMAssertionTypeKey]])
            return true;
    return false;
}

static void reportAwake(pid_t app) {
    static bool reported;
    if (!app)
        app = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    uint8_t awake = app > 0 && keepsDisplayOn(app);
    if (awake == reported)
        return;
    reported = awake;
    frostlightRecord(RECORD_AWAKE, &awake, sizeof awake);
}

// Tools in the background keep a Mac awake for their own reasons, so a desktop
// only counts the app in front.
void watchAwake(pid_t app) {
    [NSTimer scheduledTimerWithTimeInterval:2
                                    repeats:YES
                                      block:^(NSTimer *timer __unused) {
                                          reportAwake(app);
                                      }];
}
