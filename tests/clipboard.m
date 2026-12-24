#define FROSTLIGHT_PASTEBOARD_TEST
#import "../crates/frostlight-mac/mac/Clipboard.m"
#include <assert.h>

int main(void) {
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard pasteboardWithUniqueName];
        bool large;
        NSData *text = [@"Tfrostlight 👋\n" dataUsingEncoding:NSUTF8StringEncoding];
        assert(writePasteboard(pb, text));
        assert([readPasteboard(pb, NO, &large) isEqual:text]);
        assert([pb.types containsObject:FromLinux]);
        assert(!readPasteboard(pb, YES, &large));
        uint8_t bytes[] = {'F', 0, 3, 0, 0, 0, 2, 'a', '.', 'b', 0, 255};
        NSData *file = [NSData dataWithBytes:bytes length:sizeof bytes];
        assert(writePasteboard(pb, file));
        assert([readPasteboard(pb, YES, &large) isEqual:file]);
        NSURL *url = [[pb readObjectsForClasses:@[ NSURL.class ] options:nil] firstObject];
        [NSFileManager.defaultManager removeItemAtURL:url.URLByDeletingLastPathComponent error:nil];
        bytes[7] = '/';
        assert(!writePasteboard(pb, [NSData dataWithBytes:bytes length:sizeof bytes]));
        assert(!writePasteboard(pb, [file subdataWithRange:NSMakeRange(0, 9)]));
        NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                        pixelsWide:4
                                                                        pixelsHigh:4
                                                                     bitsPerSample:8
                                                                   samplesPerPixel:4
                                                                          hasAlpha:YES
                                                                          isPlanar:NO
                                                                    colorSpaceName:NSDeviceRGBColorSpace
                                                                       bytesPerRow:0
                                                                      bitsPerPixel:0];
        NSMutableData *png = [NSMutableData dataWithBytes:"I" length:1];
        [png appendData:[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}]];
        assert(writePasteboard(pb, png));
        assert(((const uint8_t *)readPasteboard(pb, NO, &large).bytes)[0] == 'I');
        // Clipboard managers know what to skip, and so do we.
        NSData *password = [@"Phunter2" dataUsingEncoding:NSUTF8StringEncoding];
        assert(writePasteboard(pb, password));
        assert([[pb stringForType:NSPasteboardTypeString] isEqual:@"hunter2"]);
        assert([pb.types containsObject:Concealed] && !readPasteboard(pb, NO, &large) && !large);
        NSURL *sparse = [NSFileManager.defaultManager.temporaryDirectory
            URLByAppendingPathComponent:NSUUID.UUID.UUIDString];
        assert([NSData.data writeToURL:sparse atomically:NO]);
        assert(!truncate(sparse.fileSystemRepresentation, LIMIT_BYTES + 1));
        [pb clearContents];
        assert([pb writeObjects:@[ sparse ]]);
        assert(!readPasteboard(pb, NO, &large) && large);
        [NSFileManager.defaultManager removeItemAtURL:sparse error:nil];

        // Linux's clipboard is fetched once, when something wants it.
        __block int fetched = 0;
        LinuxClipboard *source = [[LinuxClipboard alloc] initWithSource:^{
            fetched++;
            return text;
        }];
        assert(promise(pb, CLIP_TEXT | CLIP_CONCEALED, source));
        assert([pb.types containsObject:Concealed] && [pb.types containsObject:FromLinux]);
        assert(!fetched);
        for (int i = 0; i < 2; i++)
            assert([[pb stringForType:NSPasteboardTypeString] isEqual:@"frostlight 👋\n"]);
        assert(fetched == 1);
        source = [[LinuxClipboard alloc] initWithSource:^{
            return png;
        }];
        assert(promise(pb, CLIP_IMAGE, source));
        assert([[NSImage alloc] initWithPasteboard:pb].isValid);
        assert([pb dataForType:NSPasteboardTypeTIFF].length > 0);
        // The viewer has gone, or its clipboard was cleared.
        source = [[LinuxClipboard alloc] initWithSource:^NSData * {
            return nil;
        }];
        assert(promise(pb, CLIP_TEXT, source));
        assert(![pb stringForType:NSPasteboardTypeString].length);
        [pb releaseGlobally];
    }
}
