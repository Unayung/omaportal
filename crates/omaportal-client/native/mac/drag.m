// Carries files that are dragged out of an app of the other computer on to
// other windows here.
//
// The pointer there can't leave the picture. When ours does, a drag on this
// Mac takes over. The files are still on their way then, so whatever they are
// dropped on has to wait for them.
#import "Viewer.h"
#import <AppKit/AppKit.h>

@interface Carrier : NSObject <NSDraggingSource, NSPasteboardItemDataProvider> {
  @public
    void *context;
    NSWindow *window;
    // Once somebody asked.
    NSArray<NSURL *> *files;
    // What to show once they are here.
    NSImage *bright;
}
@end

@implementation Carrier

- (void)dealloc {
    omaportal_drag_gone(context);
}

- (NSArray<NSURL *> *)files {
    if (files)
        return files;
    NSMutableArray *found = [NSMutableArray array];
    size_t length = 0;
    uint8_t *lines = omaportal_dragged(context, &length);
    if (lines) {
        NSString *all = [[NSString alloc] initWithBytesNoCopy:lines
                                                       length:length
                                                     encoding:NSUTF8StringEncoding
                                                 freeWhenDone:YES];
        for (NSString *line in [all componentsSeparatedByString:@"\r\n"]) {
            NSURL *file = line.length ? [NSURL URLWithString:line] : nil;
            if (file)
                [found addObject:file];
        }
    }
    return files = found;
}

- (void)pasteboard:(NSPasteboard *)pasteboard
                  item:(NSPasteboardItem *)item
    provideDataForType:(NSPasteboardType)type {
    if ([type isEqual:NSPasteboardTypeFileURL])
        [item setString:self.files.firstObject.absoluteString ?: @"" forType:type];
    else
        [item setPropertyList:[self.files valueForKey:@"path"] forType:type];
}

- (NSDragOperation)draggingSession:(NSDraggingSession *)session
    sourceOperationMaskForDraggingContext:(NSDraggingContext)place {
    // This window is where they come from.
    return place == NSDraggingContextWithinApplication ? NSDragOperationNone : NSDragOperationCopy;
}

- (void)draggingSession:(NSDraggingSession *)session movedToPoint:(NSPoint)point {
    NSImage *picture = bright;
    if (!picture || !omaportal_drag_ready(context))
        return;
    bright = nil;
    void (^show)(NSDraggingItem *, NSInteger, BOOL *) =
        ^(NSDraggingItem *item, NSInteger i __unused, BOOL *stop __unused) {
            [item setDraggingFrame:item.draggingFrame contents:picture];
        };
    [session enumerateDraggingItemsWithOptions:0
                                       forView:nil
                                       classes:@[ NSPasteboardItem.class ]
                                 searchOptions:@{}
                                    usingBlock:show];
}

- (void)draggingSession:(NSDraggingSession *)session
           endedAtPoint:(NSPoint)point
              operation:(NSDragOperation)operation {
    omaportal_dropped(context, !operation && NSPointInRect(point, window.frame));
    // The drag kept the release of the button for itself.
    NSEvent *up = [NSEvent mouseEventWithType:NSEventTypeLeftMouseUp
                                     location:[window convertPointFromScreen:point]
                                modifierFlags:NSEvent.modifierFlags
                                    timestamp:NSProcessInfo.processInfo.systemUptime
                                 windowNumber:window.windowNumber
                                      context:nil
                                  eventNumber:0
                                   clickCount:1
                                     pressure:0];
    [NSApp postEvent:up atStart:NO];
}

@end

static NSImage *image(const uint8_t *pixels, int32_t width, int32_t height, int32_t stride) {
    CFDataRef data = CFDataCreate(NULL, pixels, (CFIndex)stride * height);
    CGDataProviderRef provider = CGDataProviderCreateWithCFData(data);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGImageRef drawn =
        CGImageCreate(width, height, 8, 32, stride, space,
                      kCGImageAlphaPremultipliedFirst | (CGBitmapInfo)kCGBitmapByteOrder32Little,
                      provider, NULL, false, kCGRenderingIntentDefault);
    // Two pixels for each point.
    NSImage *image = [[NSImage alloc] initWithCGImage:drawn size:NSMakeSize(width / 2.0, height / 2.0)];
    CGImageRelease(drawn);
    CGColorSpaceRelease(space);
    CGDataProviderRelease(provider);
    CFRelease(data);
    return image;
}

static NSImage *pale(NSImage *picture) {
    return [NSImage imageWithSize:picture.size
                          flipped:NO
                   drawingHandler:^BOOL(NSRect area) {
                       [picture drawInRect:area
                                  fromRect:NSZeroRect
                                 operation:NSCompositingOperationSourceOver
                                  fraction:0.5];
                       return YES;
                   }];
}

bool omaportal_drag(void *pointer, const uint8_t *pixels, int32_t width, int32_t height, int32_t stride,
                    void *context) {
    @autoreleasepool {
        NSWindow *window = (__bridge NSWindow *)pointer;
        if (!(NSEvent.pressedMouseButtons & 1))
            return false;
        Carrier *carrier = [Carrier new];
        carrier->context = context;
        carrier->window = window;
        NSPasteboardItem *item = [NSPasteboardItem new];
        // The second is older, but it names more than one file.
        NSPasteboardType names = @"NSFilenamesPboardType";
        [item setDataProvider:carrier forTypes:@[ NSPasteboardTypeFileURL, names ]];
        NSDraggingItem *shown = [[NSDraggingItem alloc] initWithPasteboardWriter:item];
        carrier->bright = image(pixels, width, height, stride);
        NSImage *picture = pale(carrier->bright);
        NSPoint at = window.mouseLocationOutsideOfEventStream;
        NSSize size = picture.size;
        [shown setDraggingFrame:NSMakeRect(at.x, at.y - size.height, size.width, size.height)
                       contents:picture];
        NSEvent *drag = [NSEvent mouseEventWithType:NSEventTypeLeftMouseDragged
                                           location:at
                                      modifierFlags:NSEvent.modifierFlags
                                          timestamp:NSProcessInfo.processInfo.systemUptime
                                       windowNumber:window.windowNumber
                                            context:nil
                                        eventNumber:0
                                         clickCount:1
                                           pressure:1];
        [window.contentView beginDraggingSessionWithItems:@[ shown ] event:drag source:carrier];
        return true;
    }
}
