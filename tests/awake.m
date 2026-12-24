#import "../crates/frostlight-mac/mac/Awake.m"
#include <assert.h>

// The viewer hears when the app starts and stops keeping the display on. Music
// and downloads only keep the Mac itself awake, and don't count.
static int records;
static uint8_t last;

void frostlightRecord(uint32_t kind, const uint8_t *bytes, size_t length) {
    assert(kind == RECORD_AWAKE && length == 1);
    last = *bytes;
    records++;
}

static IOPMAssertionID hold(CFStringRef type) {
    IOPMAssertionID held;
    assert(IOPMAssertionCreateWithName(type, kIOPMAssertionLevelOn, CFSTR("frostlight test"), &held) ==
           kIOReturnSuccess);
    return held;
}

int main(void) {
    @autoreleasepool {
        pid_t me = getpid();
        reportAwake(me);
        assert(!records);
        int expected = 0;
        for (id type in @[ @"PreventUserIdleDisplaySleep", @"NoDisplaySleepAssertion" ]) {
            IOPMAssertionID video = hold((__bridge CFStringRef)type);
            reportAwake(me);
            reportAwake(me);
            assert(records == ++expected && last == 1);
            assert(!keepsDisplayOn(getppid()));
            IOPMAssertionRelease(video);
            reportAwake(me);
            assert(records == ++expected && last == 0);
        }
        IOPMAssertionID music = hold(kIOPMAssertPreventUserIdleSystemSleep);
        reportAwake(me);
        assert(records == expected);
        IOPMAssertionRelease(music);
    }
}
