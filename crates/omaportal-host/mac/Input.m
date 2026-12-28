#import "Host.h"
#import "DisplayPolicy.h"

static CGEventFlags modifiers(int mask) {
    return ((mask & SHIFT) ? kCGEventFlagMaskShift : 0) |
           ((mask & CONTROL) ? kCGEventFlagMaskControl : 0) |
           ((mask & OPTION) ? kCGEventFlagMaskAlternate : 0) |
           ((mask & COMMAND) ? kCGEventFlagMaskCommand : 0);
}

// Called on the session's serial input thread.
bool postInput(CGDirectDisplayID screen, uint8_t kind, int a, int b, int c, int m) {
    @autoreleasepool {
        // Never redirect a press from a stale frame to another monitor.
        // Allow releases through, including the reader's disconnect reset.
        static int drag = -1;
        static CGPoint point;
        // What began has to end, whatever the display does.
        if (kind == 'W' && (c == kCGScrollPhaseEnded || c == kCGScrollPhaseMayBegin))
            return scroll(point, a, b, c, modifiers(m));
        InputAction action = mainInputAction(kind, b);
        if (action == IgnoreInput)
            return false;
        if (action == ReleaseInPlace && kind == 'B') {
            // The old point may now hit an unrelated display. Release where
            // macOS currently has the pointer, without warping it back.
            CGEventRef current = CGEventCreate(NULL);
            if (!current)
                return false;
            point = CGEventGetLocation(current);
            CFRelease(current);
        }
        if ((kind == 'K' || kind == 'B') && b)
            stopCoasting();
        const CGEventType press[] = {kCGEventLeftMouseDown, kCGEventRightMouseDown,
                                     kCGEventOtherMouseDown};
        const CGEventType release[] = {kCGEventLeftMouseUp, kCGEventRightMouseUp, kCGEventOtherMouseUp};
        const CGEventType move[] = {kCGEventLeftMouseDragged, kCGEventRightMouseDragged,
                                    kCGEventOtherMouseDragged};
        CGEventRef e = NULL;
        if (kind == 'K' && a >= 0 && a < 128) {
            e = CGEventCreateKeyboardEvent(NULL, a, b);
            if (e && c)
                CGEventSetIntegerValueField(e, kCGKeyboardEventAutorepeat, 1);
        } else if (kind == 'M' && (unsigned)a <= 65535 && (unsigned)b <= 65535) {
            CGRect bounds = inputBounds(screen);
            point = CGPointMake(bounds.origin.x + a * (bounds.size.width - 1) / 65535.,
                                bounds.origin.y + b * (bounds.size.height - 1) / 65535.);
            // What has begun may go to the edge, such as selecting text.
            if (drag < 0)
                point = keepOffEdges(point);
            e = CGEventCreateMouseEvent(NULL, drag < 0 ? kCGEventMouseMoved : move[drag], point,
                                        MAX(0, drag));
        } else if (kind == 'B' && a >= 0 && a < 3) {
            e = CGEventCreateMouseEvent(NULL, b ? press[a] : release[a], point, a);
            if (e)
                CGEventSetIntegerValueField(e, kCGMouseEventClickState, c);
        } else if (kind == 'W') {
            return scroll(point, a, b, c, modifiers(m));
        }
        if (!e)
            return false;
        CGEventSetFlags(e, modifiers(m));
        bool posted = deliverInput(e, kind, b != 0);
        CFRelease(e);
        if (posted && kind == 'B') {
            if (b)
                drag = a;
            else if (drag == a)
                drag = -1;
        }
        return posted;
    }
}

bool postText(CGDirectDisplayID screen __unused, const uint8_t *text, size_t length) {
    @autoreleasepool {
        NSString *string = [[NSString alloc] initWithBytes:text
                                                    length:length
                                                  encoding:NSUTF8StringEncoding];
        UniChar units[20];
        if (!string.length || string.length > sizeof units / sizeof *units)
            return false;
        [string getCharacters:units range:NSMakeRange(0, string.length)];
        stopCoasting();
        bool posted = false;
        for (int down = 1; down >= 0; down--) {
            CGEventRef e = CGEventCreateKeyboardEvent(NULL, 0, down);
            if (!e)
                return false;
            // The text already has what Shift or Option made of it.
            CGEventSetFlags(e, 0);
            CGEventKeyboardSetUnicodeString(e, string.length, units);
            posted = deliverInput(e, 'K', down);
            CFRelease(e);
            if (!posted)
                break;
        }
        return posted;
    }
}

bool testInput(void) {
    CGEventRef e = CGEventCreateKeyboardEvent(NULL, 8, true);
    CGEventSetFlags(e, modifiers(8));
    BOOL ok = CGEventGetFlags(e) == kCGEventFlagMaskCommand &&
              CGEventGetIntegerValueField(e, kCGKeyboardEventKeycode) == 8;
    CFRelease(e);
    return ok;
}
