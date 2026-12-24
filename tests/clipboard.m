#define FROSTLIGHT_PASTEBOARD_TEST
#import "../crates/frostlight-mac/mac/Clipboard.m"
#include <assert.h>

// Drags files like Mail does: it writes them once somebody wants them, and
// says when each is done. An older app doesn't.
@interface Mail : NSObject <NSPasteboardItemDataProvider>
@property NSArray<NSString *> *names;
@property bool quiet, broken;
@end

@implementation Mail

- (void)pasteboard:(NSPasteboard *)pb
                  item:(NSPasteboardItem *)item
    provideDataForType:(NSPasteboardType)type {
    PasteboardRef board = NULL;
    CFURLRef location = NULL;
    assert(!PasteboardCreate((__bridge CFStringRef)pb.name, &board));
    PasteboardSynchronize(board);
    assert(!PasteboardCopyPasteLocation(board, &location));
    CFRelease(board);
    NSURL *folder = CFBridgingRelease(location);
    for (NSString *name in self.broken ? @[] : self.names) {
        NSURL *file = [folder URLByAppendingPathComponent:name];
        dispatch_semaphore_t begun = dispatch_semaphore_create(0);
        dispatch_async(dispatch_get_global_queue(0, 0), ^{
            void (^write)(NSURL *) = ^(NSURL *url) {
                FILE *f = fopen(url.fileSystemRepresentation, "w");
                dispatch_semaphore_signal(begun);
                for (int i = 0; i < 5; i++) {
                    fputc('0' + i, f);
                    fflush(f);
                    // Pausing for longer than files that stopped growing get.
                    usleep(self.quiet ? 100000 : 250000);
                }
                fclose(f);
            };
            if (self.quiet)
                write(file);
            else
                [[[NSFileCoordinator alloc] initWithFilePresenter:nil]
                    coordinateWritingItemAtURL:file
                                       options:NSFileCoordinatorWritingForReplacing
                                         error:nil
                                    byAccessor:write];
        });
        dispatch_semaphore_wait(begun, DISPATCH_TIME_FOREVER);
    }
    [item setData:[folder URLByAppendingPathComponent:self.names[0]].dataRepresentation forType:type];
}

- (void)drag:(NSPasteboard *)pb {
    NSMutableArray *items = [NSMutableArray array];
    for (NSString *name in self.names) {
        NSPasteboardItem *item = [NSPasteboardItem new];
        [item setString:@"public.data" forType:Promise];
        [item setString:name forType:PromisedName];
        if (!items.count)
            [item setDataProvider:self forTypes:@[ (__bridge NSString *)kPasteboardTypeFileURLPromise ]];
        [items addObject:item];
    }
    [pb clearContents];
    assert([pb writeObjects:items]);
}

@end

// Reads a drag away from the main thread, which may have to answer meanwhile.
static NSData *taken(NSPasteboard *pb, double patience, uint8_t *why) {
    __block NSData *data;
    __block bool done = false;
    dispatch_async(dispatch_get_global_queue(0, 0), ^{
        data = readDrag(pb, patience, why);
        dispatch_async(dispatch_get_main_queue(), ^{
            done = true;
        });
    });
    while (!done)
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, true);
    return data;
}

static void dragsFiles(NSPasteboard *pb) {
    uint8_t why;
    Mail *mail = [Mail new];
    for (int quiet = 0; quiet < 2; quiet++) {
        mail.quiet = quiet;
        mail.names = @[ @"Angebot.pdf", @"zweites.txt" ];
        [mail drag:pb];
        assert([describeDrag(pb) isEqual:[@"\x02"
                                           "Angebot.pdf" dataUsingEncoding:NSUTF8StringEncoding]]);
        NSData *data = taken(pb, 5, &why);
        assert(data && !why);
        NSString *text = [[NSString alloc] initWithData:data encoding:NSISOLatin1StringEncoding];
        for (NSString *part in @[ @"Angebot.pdf01234", @"zweites.txt01234" ])
            assert([text containsString:part]);
        // Nothing stays behind on the Mac.
        assert(![NSFileManager.defaultManager
            fileExistsAtPath:[NSURL
                                 URLWithDataRepresentation:
                                     [pb.pasteboardItems[0]
                                         dataForType:(__bridge NSString *)kPasteboardTypeFileURLPromise]
                                             relativeToURL:nil]
                                 .path]);
    }
    mail.broken = true;
    mail.names = @[ @"lost" ];
    [mail drag:pb];
    assert(!taken(pb, 0.4, &why) && why == KEPT_HERE);

    // Plain files come right away, by the name Linux would give them.
    NSURL *folder = newFolder();
    NSURL *file = [folder URLByAppendingPathComponent:@"Cafe\u0301.txt"];
    assert([[NSData dataWithBytes:"x" length:1] writeToURL:file atomically:NO]);
    [pb clearContents];
    assert([pb writeObjects:@[ file ]]);
    assert([describeDrag(pb) isEqual:[@"\x01"
                                       "Caf\u00e9.txt" dataUsingEncoding:NSUTF8StringEncoding]]);
    assert([taken(pb, 5, &why) isEqual:[NSData dataWithBytes:"F\0\x09\0\0\0\x01"
                                                             "Caf\xc3\xa9.txt"
                                                             "x"
                                                      length:17]]);
    [pb clearContents];
    assert([pb writeObjects:@[ folder ]]);
    assert(!taken(pb, 5, &why) && why == KEPT_FOLDER);
    [NSFileManager.defaultManager removeItemAtURL:folder error:nil];
    // Nor does selected text get anywhere.
    [pb clearContents];
    assert([pb setString:@"text" forType:NSPasteboardTypeString]);
    assert(!describeDrag(pb) && !taken(pb, 5, &why) && why == KEPT_HERE);
}

int main(void) {
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard pasteboardWithUniqueName];
        uint8_t why;
        NSData *text = [@"Tfrostlight 👋\n" dataUsingEncoding:NSUTF8StringEncoding];
        assert(writePasteboard(pb, text));
        assert([readPasteboard(pb, &why) isEqual:text]);
        assert([pb.types containsObject:FromLinux]);
        uint8_t bytes[] = {'F', 0, 3, 0, 0, 0, 2, 'a', '.', 'b', 0, 255};
        NSData *file = [NSData dataWithBytes:bytes length:sizeof bytes];
        assert(writePasteboard(pb, file));
        assert([readPasteboard(pb, &why) isEqual:file]);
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
        assert(((const uint8_t *)readPasteboard(pb, &why).bytes)[0] == 'I');
        // Clipboard managers know what to skip, and so do we.
        NSData *password = [@"Phunter2" dataUsingEncoding:NSUTF8StringEncoding];
        assert(writePasteboard(pb, password));
        assert([[pb stringForType:NSPasteboardTypeString] isEqual:@"hunter2"]);
        assert([pb.types containsObject:Concealed] && !readPasteboard(pb, &why) && why == KEPT_HERE);
        NSURL *sparse = [NSFileManager.defaultManager.temporaryDirectory
            URLByAppendingPathComponent:NSUUID.UUID.UUIDString];
        assert([NSData.data writeToURL:sparse atomically:NO]);
        assert(!truncate(sparse.fileSystemRepresentation, LIMIT_BYTES + 1));
        [pb clearContents];
        assert([pb writeObjects:@[ sparse ]]);
        assert(!readPasteboard(pb, &why) && why == KEPT_TOO_LARGE);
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
        dragsFiles(pb);
        [pb releaseGlobally];
    }
}
