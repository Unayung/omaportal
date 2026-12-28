#import "../crates/omaportal-host/mac/Input.m"
#import "../crates/omaportal-host/mac/Scroll.m"
#include <assert.h>

// A text field takes what an input method on Linux composed, all of it and as
// one insertion, the way AppKit hands events to apps. Nothing shows up on screen.
static NSTextView *view;
static int events;

InputAction mainInputAction(uint8_t kind __unused, int down __unused) { return PostInput; }

CGRect inputBounds(CGDirectDisplayID display __unused) { return CGRectMake(0, 0, 100, 100); }
CGPoint keepOffEdges(CGPoint point) { return point; }

bool deliverInput(CGEventRef event, uint8_t kind, bool down) {
    NSEvent *key = [NSEvent eventWithCGEvent:event];
    assert(kind == 'K' && key.type == (down ? NSEventTypeKeyDown : NSEventTypeKeyUp));
    assert(!(key.modifierFlags & NSEventModifierFlagDeviceIndependentFlagsMask));
    if (down)
        [view interpretKeyEvents:@[ key ]];
    events++;
    return true;
}

static bool type(NSString *text) {
    NSData *bytes = [text dataUsingEncoding:NSUTF8StringEncoding];
    return postText(0, bytes.bytes, bytes.length);
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 400, 100)
                                                       styleMask:NSWindowStyleMaskTitled
                                                         backing:NSBackingStoreBuffered
                                                           defer:YES];
        view = [[NSTextView alloc] initWithFrame:window.contentView.bounds];
        [window.contentView addSubview:view];
        [window makeFirstResponder:view];
        NSString *longest = [@"" stringByPaddingToLength:20
                                              withString:@"嘸蝦米輸入法"
                                         startingAtIndex:0];
        for (NSString *text in @[ @"對", @"中文輸入", @"é", @"@", @"？", @"👩‍💻", longest ]) {
            view.string = @"before ";
            view.selectedRange = NSMakeRange(7, 0);
            assert(type(text));
            assert([view.string isEqual:[@"before " stringByAppendingString:text]]);
        }
        events = 0;
        assert(!type(@"") && !type([longest stringByAppendingString:@"字"]));
        assert(!postText(0, (const uint8_t *)"\xe4\xb8", 2) && !events);
    }
}
