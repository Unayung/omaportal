#define OMAPORTAL_PASTEBOARD_TEST
#import "../crates/omaportal-host/mac/Clipboard.m"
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
                    usleep(250000);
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
    // Some of the files would look like all of them.
    mail.quiet = false;
    mail.names = @[ @"first" ];
    [mail drag:pb];
    NSPasteboardItem *missing = [NSPasteboardItem new];
    [missing setString:@"public.data" forType:Promise];
    [pb writeObjects:@[ missing ]];
    assert(!taken(pb, 0.8, &why) && why == KEPT_HERE);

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

static NSData *packed(NSDictionary<NSString *, NSData *> *files) {
    NSMutableData *packet = [NSMutableData dataWithBytes:"F" length:1];
    for (NSString *name in files) {
        uint16_t n = htons(name.length);
        uint32_t length = htonl(files[name].length);
        [packet appendBytes:&n length:2];
        [packet appendBytes:&length length:4];
        [packet appendData:[name dataUsingEncoding:NSUTF8StringEncoding]];
        [packet appendData:files[name]];
    }
    return packet;
}

static bool staysBehind(NSString *name) {
    NSFileManager *files = NSFileManager.defaultManager;
    NSURL *folder = newFolder(), *all = folder.URLByDeletingLastPathComponent;
    [files removeItemAtURL:folder error:nil];
    for (NSString *one in [files contentsOfDirectoryAtPath:all.path error:nil])
        if ([files fileExistsAtPath:[NSString pathWithComponents:@[ all.path, one, name ]]])
            return true;
    return false;
}

// For apps that would paste a file as its address.
static void pastesImages(NSPasteboard *pb, NSBitmapImageRep *rep) {
    // Phones store what was taken upright like this: lying, with a note to turn it.
    NSMutableData *photo = [NSMutableData data];
    NSDictionary *turned = @{(id)kCGImagePropertyOrientation : @6};
    CGImageDestinationRef to = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)photo,
                                                                CFSTR("public.jpeg"), 1, NULL);
    CGImageDestinationAddImage(to, rep.CGImage, (__bridge CFDictionaryRef)turned);
    assert(CGImageDestinationFinalize(to));
    CFRelease(to);
    NSString *name = [NSUUID.UUID.UUIDString stringByAppendingString:@".jpg"];
    assert(writePasteboard(pb, packed(@{name : photo}), true));
    // An image doesn't need its file.
    assert(!staysBehind(name));
    assert(pb.pasteboardItems.count == 1 && [pb.types containsObject:FromLinux]);
    assert(![pb.types containsObject:NSPasteboardTypeFileURL]);
    // Not every app knows about that note.
    NSData *tiff = [pb dataForType:NSPasteboardTypeTIFF];
    CGImageSourceRef from = CGImageSourceCreateWithData((__bridge CFDataRef)tiff, NULL);
    CGImageRef pasted = CGImageSourceCreateImageAtIndex(from, 0, NULL);
    assert(CGImageGetWidth(pasted) == (size_t)rep.pixelsHigh);
    assert(CGImageGetHeight(pasted) == (size_t)rep.pixelsWide);
    CGImageRelease(pasted);
    CFRelease(from);
    assert(writePasteboard(pb, packed(@{@"a.jpg" : photo, @"b.jpg" : photo}), true));
    assert(pb.pasteboardItems.count == 2 && !filesOn(pb).count);

    // Everything else is still a file, and so is all that comes with it.
    NSView *page = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 20, 30)];
    NSData *pdf = [page dataWithPDFInsideRect:page.bounds];
    for (NSDictionary *files in @[
             @{@"text.txt" : [@"text" dataUsingEncoding:NSUTF8StringEncoding]}, @{@"page.pdf" : pdf},
             @{@"Photo.jpg" : photo, @"page.pdf" : pdf}
         ]) {
        assert(writePasteboard(pb, packed(files), true));
        NSArray<NSURL *> *there = filesOn(pb);
        assert(there.count == files.count);
        for (NSURL *file in there)
            assert([[NSData dataWithContentsOfURL:file] isEqual:files[file.lastPathComponent]]);
        [NSFileManager.defaultManager removeItemAtURL:there[0].URLByDeletingLastPathComponent error:nil];
    }
    assert(writePasteboard(pb, packed(@{name : photo}), false));
    assert(filesOn(pb).count == 1 && staysBehind(name));
    [NSFileManager.defaultManager removeItemAtURL:filesOn(pb)[0].URLByDeletingLastPathComponent
                                            error:nil];
}

static int fetched;
static NSData *linux;

static NSData * (^fetch)(void) = ^NSData * {
    fetched++;
    return linux;
};

// Gives the promises their turn on the main thread.
static void settle(void) { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, false); }

static NSData *utf8(NSString *text) { return [text dataUsingEncoding:NSUTF8StringEncoding]; }

// What an app on this Mac copied, in more than one way.
static void copyHere(NSPasteboard *pb) {
    NSPasteboardItem *one = [NSPasteboardItem new], *two = [NSPasteboardItem new];
    [one setString:@"rich" forType:NSPasteboardTypeRTF];
    [one setString:@"plain" forType:NSPasteboardTypeString];
    [one setData:utf8(@"its own") forType:@"com.example.document"];
    [two setString:@"file:///etc/hosts" forType:NSPasteboardTypeFileURL];
    [pb clearContents];
    assert(([pb writeObjects:@[ one, two ]]));
    assert(![pb.types containsObject:FromLinux]);
}

static bool isHere(NSPasteboard *pb) {
    NSArray<NSPasteboardItem *> *items = pb.pasteboardItems;
    return items.count == 2 && [[items[0] stringForType:NSPasteboardTypeRTF] isEqual:@"rich"] &&
           [[items[0] stringForType:NSPasteboardTypeString] isEqual:@"plain"] &&
           [[items[0] dataForType:@"com.example.document"] isEqual:utf8(@"its own")] &&
           [[items[1] stringForType:NSPasteboardTypeFileURL] isEqual:@"file:///etc/hosts"];
}

static void offers(NSPasteboard *pb, NSData *text, NSData *png) {
    uint8_t why;
    linux = text;
    fetched = 0;
    copyHere(pb);
    known = pb.changeCount;
    // It is only fetched when something wants it, and once.
    offer(pb, CLIP_TEXT | CLIP_CONCEALED, 5, 0, fetch);
    NSInteger change = pb.changeCount;
    assert(change != known - 1 && known == change);
    assert([pb.types containsObject:Concealed] && [pb.types containsObject:FromLinux]);
    offer(pb, CLIP_TEXT | CLIP_CONCEALED, 5, 0, fetch);
    settle();
    assert(!fetched && pb.changeCount == change);
    for (int i = 0; i < 2; i++)
        assert([[pb stringForType:NSPasteboardTypeString] isEqual:@"omaportal 👋\n"]);
    settle();
    offer(pb, CLIP_TEXT | CLIP_CONCEALED, 5, 0, fetch);
    assert(fetched == 1 && pb.changeCount == change);
    // Now it is what this Mac has.
    withdraw(pb);
    assert(pb.changeCount == change && ![pb dataForType:Before].length);
    assert([[pb stringForType:NSPasteboardTypeString] isEqual:@"omaportal 👋\n"]);

    // Nothing wanted it, so everything is as it was, however many mirrors
    // there were in between. No mirror takes that for something new.
    copyHere(pb);
    known = pb.changeCount;
    offer(pb, CLIP_TEXT, 6, 0, fetch);
    withdraw(pb);
    assert(fetched == 1 && isHere(pb) && [pb.types containsObject:FromLinux]);
    offer(pb, CLIP_TEXT, 6, 0, fetch);
    offered = nil;
    offer(pb, CLIP_IMAGE, 7, 0, fetch);
    // Something else was copied on Linux.
    offer(pb, CLIP_TEXT, 6, 0, fetch);
    assert([pb.types containsObject:NSPasteboardTypeString]);
    withdraw(pb);
    assert(isHere(pb));
    // Not even a promise that failed stays behind.
    linux = nil;
    offer(pb, CLIP_TEXT, 8, 0, fetch);
    assert(![pb stringForType:NSPasteboardTypeString].length && fetched == 2);
    change = pb.changeCount;
    // macOS won't ask for that one again.
    offer(pb, CLIP_TEXT, 8, 0, fetch);
    assert(pb.changeCount != change);
    assert(![pb stringForType:NSPasteboardTypeString].length && fetched == 3);
    withdraw(pb);
    assert(isHere(pb));
    // Too late for the app that asked, but not for the next one.
    offer(pb, CLIP_TEXT, 8, 0, fetch);
    assert(![pb stringForType:NSPasteboardTypeString].length && fetched == 4);
    deliverLate(pb, 7, text);
    assert(![pb stringForType:NSPasteboardTypeString].length);
    deliverLate(pb, 8, text);
    change = pb.changeCount;
    offer(pb, CLIP_TEXT, 8, 0, fetch);
    deliverLate(pb, 8, utf8(@"Ttwice"));
    assert(pb.changeCount == change && [readPasteboard(pb, &why) isEqual:text] && fetched == 4);
    withdraw(pb);
    assert(pb.changeCount == change);

    // Linux doesn't know yet that something was copied here.
    copyHere(pb);
    change = pb.changeCount;
    offer(pb, CLIP_TEXT, 9, 0, fetch);
    assert(pb.changeCount == change);
    known = change;
    told = (uint32_t)change;
    offer(pb, CLIP_TEXT, 9, 0, fetch);
    assert(pb.changeCount == change);
    offer(pb, CLIP_TEXT, 9, told, fetch);
    assert(pb.changeCount != change);
    // Someone copies something at the Mac.
    copyHere(pb);
    change = pb.changeCount;
    withdraw(pb);
    assert(pb.changeCount == change);
    // Another mirror brings something from Linux, so it doesn't matter anymore
    // that this one's viewer hasn't heard of the copy.
    known = change;
    told = (uint32_t)change;
    assert(writePasteboard(pb, text, false));
    change = pb.changeCount;
    for (int seen = 0; seen < 2; seen++) {
        offer(pb, CLIP_TEXT, 9 + seen, told - 1, fetch);
        assert(pb.changeCount != change);
        change = pb.changeCount;
    }
    withdraw(pb);
    known = pb.changeCount;

    // A password must not come back later, when its manager has cleared it.
    NSPasteboardItem *password = [NSPasteboardItem new];
    [password setString:@"hunter2" forType:NSPasteboardTypeString];
    [password setString:@"" forType:Concealed];
    [pb clearContents];
    [pb writeObjects:@[ password ]];
    known = pb.changeCount;
    offer(pb, CLIP_TEXT, 10, told, fetch);
    assert(![[pb dataForType:Before] isEqual:NSData.data]);
    withdraw(pb);
    assert(!pb.types.count);

    // An image has two types, and the other one doesn't need another fetch.
    linux = png;
    fetched = 0;
    offer(pb, CLIP_IMAGE, 11, told, fetch);
    assert([pb dataForType:NSPasteboardTypePNG].length);
    // From here on, it is there without the promise.
    settle();
    assert(!offered.packet);
    withdraw(pb);
    assert([[NSImage alloc] initWithPasteboard:pb].isValid && fetched == 1);
    // macOS would make a different one from the PNG.
    NSData *image = [png subdataWithRange:NSMakeRange(1, png.length - 1)];
    assert([[pb dataForType:NSPasteboardTypeTIFF]
        isEqual:[NSBitmapImageRep imageRepWithData:image].TIFFRepresentation]);
    // Not what was offered.
    offer(pb, CLIP_TEXT, 12, told, fetch);
    assert(![pb stringForType:NSPasteboardTypeString].length && fetched == 2);
    withdraw(pb);
    assert([[NSImage alloc] initWithPasteboard:pb].isValid);
    // The session ends right after a paste.
    offer(pb, CLIP_IMAGE, 13, told, fetch);
    assert([pb dataForType:Before].length);
    assert([pb dataForType:NSPasteboardTypePNG].length && fetched == 3);
    change = pb.changeCount;
    withdraw(pb);
    assert(pb.changeCount == change && ![pb dataForType:Before].length);
    assert([[pb dataForType:NSPasteboardTypeTIFF]
        isEqual:[NSBitmapImageRep imageRepWithData:image].TIFFRepresentation]);
    settle();
    assert([[pb dataForType:NSPasteboardTypePNG] isEqual:image]);
    told = 0;
}

// It was copied on another device, and macOS fetches it for whoever wants it.
@interface Phone : NSObject <NSPasteboardItemDataProvider>
@property int asked;
@end

@implementation Phone

- (void)pasteboard:(NSPasteboard *)pb
                  item:(NSPasteboardItem *)item
    provideDataForType:(NSPasteboardType)type {
    self.asked++;
    [item setString:@"on the phone" forType:type];
}

@end

static void leavesVisitorsAlone(void) {
    NSPasteboard *pb = [NSPasteboard pasteboardWithUniqueName];
    Phone *phone = [Phone new];
    NSPasteboardItem *item = [NSPasteboardItem new];
    [item setDataProvider:phone forTypes:@[ NSPasteboardTypeString ]];
    [item setString:@"" forType:Visitor];
    assert([pb clearContents] && [pb writeObjects:@[ item ]]);
    uint8_t why;
    assert(!readPasteboard(pb, &why) && why == KEPT_VISITOR);
    whatIsThere(pb);
    assert(!phone.asked);
    assert([[pb stringForType:NSPasteboardTypeString] isEqual:@"on the phone"] && phone.asked == 1);
    [pb releaseGlobally];
}

// As if another app kept macOS from answering anybody.
static void waitsOnlyOnce(void) {
    __block int count = 0;
    void (^work)(void) = ^{
        count++;
    };
    assert(briefly(work) && count == 1);
    dispatch_semaphore_t answer = dispatch_semaphore_create(0);
    NSDate *begin = NSDate.date;
    assert(!briefly(^{
        dispatch_semaphore_wait(answer, DISPATCH_TIME_FOREVER);
    }));
    for (int i = 0; i < 100; i++)
        assert(!briefly(work));
    assert(count == 1 && -begin.timeIntervalSinceNow < 1);
    // Nothing is lost, and all of it happens in turn.
    dispatch_semaphore_signal(answer);
    assert(within(5, work) && count == 102);
    assert(briefly(work) && count == 103);
}

int main(void) {
    @autoreleasepool {
        leavesVisitorsAlone();
        waitsOnlyOnce();
        NSPasteboard *pb = [NSPasteboard pasteboardWithUniqueName];
        uint8_t why;
        NSData *text = [@"Tomaportal 👋\n" dataUsingEncoding:NSUTF8StringEncoding];
        assert(writePasteboard(pb, text, false));
        assert([readPasteboard(pb, &why) isEqual:text]);
        assert([pb.types containsObject:FromLinux]);
        uint8_t bytes[] = {'F', 0, 3, 0, 0, 0, 2, 'a', '.', 'b', 0, 255};
        NSData *file = [NSData dataWithBytes:bytes length:sizeof bytes];
        assert(writePasteboard(pb, file, false));
        assert([readPasteboard(pb, &why) isEqual:file]);
        NSURL *url = [[pb readObjectsForClasses:@[ NSURL.class ] options:nil] firstObject];
        [NSFileManager.defaultManager removeItemAtURL:url.URLByDeletingLastPathComponent error:nil];
        bytes[7] = '/';
        assert(!writePasteboard(pb, [NSData dataWithBytes:bytes length:sizeof bytes], false));
        assert(!writePasteboard(pb, [file subdataWithRange:NSMakeRange(0, 9)], false));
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
        assert(writePasteboard(pb, png, false));
        assert(((const uint8_t *)readPasteboard(pb, &why).bytes)[0] == 'I');
        // Clipboard managers know what to skip, and so do we.
        NSData *password = [@"Phunter2" dataUsingEncoding:NSUTF8StringEncoding];
        assert(writePasteboard(pb, password, false));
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

        NSBitmapImageRep *wide = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                         pixelsWide:6
                                                                         pixelsHigh:4
                                                                      bitsPerSample:8
                                                                    samplesPerPixel:4
                                                                           hasAlpha:YES
                                                                           isPlanar:NO
                                                                     colorSpaceName:NSDeviceRGBColorSpace
                                                                        bytesPerRow:0
                                                                       bitsPerPixel:0];
        pastesImages(pb, wide);
        offers(pb, text, png);
        dragsFiles(pb);
        [pb releaseGlobally];
    }
}
