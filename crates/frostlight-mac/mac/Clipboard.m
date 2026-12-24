#import "Host.h"
#include <libproc.h>
#include <stdatomic.h>
#include <sys/stat.h>
#include <time.h>

#define LIMIT_BYTES (64 * 1024 * 1024)
#define MAX_FILES 64

static NSPasteboardType const Concealed = @"org.nspasteboard.ConcealedType";
// Marks what came from Linux, so that no mirror sends it back there.
static NSPasteboardType const FromLinux = @"com.bgub.beam.from-linux";

static bool replace(NSPasteboard *pb, NSArray<id<NSPasteboardWriting>> *items) {
    [pb clearContents];
    return [pb writeObjects:items] && [pb addTypes:@[ FromLinux ] owner:nil] &&
           [pb setString:@"" forType:FromLinux];
}

static NSURL *newFolder(void) {
    NSURL *folder = [[NSFileManager.defaultManager.temporaryDirectory
        URLByAppendingPathComponent:@"frostlight"] URLByAppendingPathComponent:NSUUID.UUID.UUIDString];
    return [NSFileManager.defaultManager createDirectoryAtURL:folder
                                  withIntermediateDirectories:YES
                                                   attributes:@{
                                                       NSFilePosixPermissions : @0700
                                                   }
                                                        error:nil]
               ? folder
               : nil;
}

// Payloads contain UTF-8 text, a password, PNG, or a sequence of (name length,
// data length, basename, contents). No remote path is ever used as a
// destination.
static bool writePasteboard(NSPasteboard *pb, NSData *packet) {
    if (!packet.length || packet.length > LIMIT_BYTES)
        return false;
    const uint8_t *p = packet.bytes, *end = p + packet.length;
    uint8_t type = *p++;
    if (type == 'T' || type == 'I') {
        NSData *data = [packet subdataWithRange:NSMakeRange(1, packet.length - 1)];
        id item = type == 'T' ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding]
                              : (id)[[NSImage alloc] initWithData:data];
        return item && replace(pb, @[ item ]);
    }
    if (type == 'P') {
        NSPasteboardItem *item = [NSPasteboardItem new];
        [item setData:[packet subdataWithRange:NSMakeRange(1, packet.length - 1)]
              forType:NSPasteboardTypeString];
        [item setString:@"" forType:Concealed];
        return replace(pb, @[ item ]);
    }
    if (type != 'F' || p == end)
        return false;
    NSURL *folder = newFolder();
    if (!folder)
        return false;
    NSMutableArray *urls = [NSMutableArray array];
    while (end - p >= 6 && urls.count < MAX_FILES) {
        uint16_t n;
        uint32_t len;
        memcpy(&n, p, 2);
        memcpy(&len, p + 2, 4);
        p += 6;
        n = ntohs(n);
        len = ntohl(len);
        if (!n || n > 255 || end - p < n || end - p - n < len || memchr(p, 0, n))
            break;
        NSString *name = [[NSString alloc] initWithBytes:p length:n encoding:NSUTF8StringEncoding];
        if (!name || [name containsString:@"/"] || [name containsString:@":"] || [name isEqual:@"."] ||
            [name isEqual:@".."])
            break;
        NSURL *file = [folder URLByAppendingPathComponent:name];
        NSData *data = [NSData dataWithBytesNoCopy:(void *)(p + n) length:len freeWhenDone:NO];
        if (![data writeToURL:file options:NSDataWritingWithoutOverwriting error:nil])
            break;
        [urls addObject:file];
        p += n + len;
    }
    if (p == end && urls.count && replace(pb, urls))
        return true;
    [NSFileManager.defaultManager removeItemAtURL:folder error:nil];
    return false;
}

static NSData *packFiles(NSArray<NSURL *> *files, uint8_t *why) {
    if (!files.count || files.count > MAX_FILES)
        return nil;
    NSMutableData *data = [NSMutableData dataWithBytes:"F" length:1];
    for (NSURL *url in files) {
        struct stat st;
        // Linux takes a letter and its accent apart for a different name.
        NSData *name = [url.lastPathComponent.precomposedStringWithCanonicalMapping
            dataUsingEncoding:NSUTF8StringEncoding];
        if (!url.isFileURL || !name.length || name.length > 255 ||
            lstat(url.fileSystemRepresentation, &st))
            return nil;
        if (S_ISDIR(st.st_mode))
            *why = KEPT_FOLDER;
        if (!S_ISREG(st.st_mode) || st.st_size < 0)
            return nil;
        if (st.st_size > LIMIT_BYTES || data.length + 6 + name.length + st.st_size > LIMIT_BYTES) {
            *why = KEPT_TOO_LARGE;
            return nil;
        }
        NSData *bytes = [NSData dataWithContentsOfURL:url options:NSDataReadingMappedIfSafe error:nil];
        if (!bytes || bytes.length != (NSUInteger)st.st_size)
            return nil;
        uint16_t n = htons(name.length);
        uint32_t len = htonl(bytes.length);
        [data appendBytes:&n length:2];
        [data appendBytes:&len length:4];
        [data appendData:name];
        [data appendData:bytes];
    }
    return data;
}

static NSArray<NSURL *> *filesOn(NSPasteboard *pb) {
    return [pb readObjectsForClasses:@[ NSURL.class ]
                             options:@{
                                 NSPasteboardURLReadingFileURLsOnlyKey : @YES
                             }];
}

static NSData *readPasteboard(NSPasteboard *pb, uint8_t *why) {
    *why = KEPT_HERE;
    for (NSString *type in
         @[ Concealed, @"org.nspasteboard.TransientType", @"org.nspasteboard.AutoGeneratedType" ])
        if ([pb.types containsObject:type])
            return nil;
    NSArray *files = filesOn(pb);
    if (files.count)
        return packFiles(files, why);
    NSData *bytes = [pb dataForType:NSPasteboardTypePNG];
    if (!bytes && [pb.types containsObject:NSPasteboardTypeTIFF]) {
        NSBitmapImageRep *rep =
            [NSBitmapImageRep imageRepWithData:[pb dataForType:NSPasteboardTypeTIFF]];
        bytes = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    }
    BOOL image = bytes != nil;
    if (!bytes)
        bytes = [[pb stringForType:NSPasteboardTypeString] dataUsingEncoding:NSUTF8StringEncoding];
    if (bytes.length >= LIMIT_BYTES)
        *why = KEPT_TOO_LARGE;
    if (!bytes || *why)
        return nil;
    NSMutableData *data = [NSMutableData dataWithBytes:image ? "I" : "T" length:1];
    [data appendData:bytes];
    return data;
}

// Mail, browsers and others drag files that don't exist yet, and write them
// when somebody wants them.
static NSPasteboardType const Promise = @"com.apple.pasteboard.promised-file-content-type";
static NSPasteboardType const PromisedName = @"com.apple.pasteboard.promised-suggested-file-name";

static NSUInteger promises(NSPasteboard *pb) {
    NSUInteger count = 0;
    for (NSPasteboardItem *item in pb.pasteboardItems)
        if ([item.types containsObject:Promise] ||
            [item.types containsObject:(__bridge NSString *)kPasteboardTypeFileURLPromise])
            count++;
    return count;
}

// AppKit only lets the window that a drag ends on ask for them, but there is no
// such window. This does what AppKit would. The app answers at once and writes
// later, all files at the first question or one for each.
static bool keepPromises(NSPasteboard *pb, NSURL *folder) {
    PasteboardRef board = NULL;
    if (PasteboardCreate((__bridge CFStringRef)pb.name, &board))
        return false;
    PasteboardSynchronize(board);
    ItemCount count = 0;
    bool kept = false;
    if (!PasteboardSetPasteLocation(board, (__bridge CFURLRef)folder))
        PasteboardGetItemCount(board, &count);
    for (ItemCount i = 1; i <= count; i++) {
        PasteboardItemID item;
        CFDataRef url = NULL;
        if (PasteboardGetItemIdentifier(board, i, &item) ||
            PasteboardCopyItemFlavorData(board, item, kPasteboardTypeFileURLPromise, &url))
            continue;
        kept = true;
        CFRelease(url);
    }
    CFRelease(board);
    return kept;
}

static bool inUse(NSArray<NSURL *> *files) {
    pid_t pid;
    for (NSURL *file in files)
        if (proc_listpidspath(PROC_ALL_PIDS, 0, file.fileSystemRepresentation, 0, &pid, sizeof pid) > 0)
            return true;
    return false;
}

// Coordinated reading waits for an app that says when it is done. Others are
// done once the files stopped growing and nobody has them open. Patience is
// counted from the last sign of life.
static NSArray<NSURL *> *awaitFiles(NSURL *folder, NSUInteger count, double patience) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSDate *news = NSDate.date;
    unsigned long long before = 0;
    NSArray<NSURL *> *files = nil;
    while (-news.timeIntervalSinceNow < patience) {
        NSUInteger known = files.count;
        files = [fm contentsOfDirectoryAtURL:folder
                  includingPropertiesForKeys:nil
                                     options:NSDirectoryEnumerationSkipsHiddenFiles
                                       error:nil];
        __block unsigned long long size = 0;
        for (NSURL *file in files)
            [[[NSFileCoordinator alloc] initWithFilePresenter:nil]
                coordinateReadingItemAtURL:file
                                   options:NSFileCoordinatorReadingWithoutChanges
                                     error:nil
                                byAccessor:^(NSURL *url) {
                                    size += [fm attributesOfItemAtPath:url.path error:nil].fileSize;
                                }];
        if (files.count != known || size != before)
            news = NSDate.date;
        else if (files.count >= count && !inUse(files))
            return files;
        before = size;
        usleep(150000);
    }
    return files;
}

static NSData *readDrag(NSPasteboard *pb, double patience, uint8_t *why) {
    *why = KEPT_HERE;
    NSArray *files = filesOn(pb);
    if (files.count)
        return packFiles(files, why);
    NSUInteger count = promises(pb);
    NSURL *folder = count ? newFolder() : nil;
    if (!folder)
        return nil;
    NSData *data = keepPromises(pb, folder) ? packFiles(awaitFiles(folder, count, patience), why) : nil;
    [NSFileManager.defaultManager removeItemAtURL:folder error:nil];
    return data;
}

// What RECORD_FILES says about a drag, or nil if it holds no files.
static NSData *describeDrag(NSPasteboard *pb) {
    NSArray<NSURL *> *files = filesOn(pb);
    NSUInteger count = files.count ?: promises(pb);
    if (!count)
        return nil;
    NSString *name = files.firstObject.lastPathComponent ?: [pb stringForType:PromisedName];
    uint8_t shown = MIN(count, UINT8_MAX);
    NSMutableData *record = [NSMutableData dataWithBytes:&shown length:1];
    NSData *text = [name.precomposedStringWithCanonicalMapping dataUsingEncoding:NSUTF8StringEncoding];
    if (text.length <= 255)
        [record appendData:text ?: NSData.data];
    return record;
}

// The Linux clipboard. It crosses the network when an app here pastes it, and
// every app after that gets the same answer.
@interface LinuxClipboard : NSObject <NSPasteboardItemDataProvider>
- (instancetype)initWithSource:(NSData * (^)(void))source;
@end

@implementation LinuxClipboard {
    NSData * (^_source)(void);
    NSData *_packet;
}

- (instancetype)initWithSource:(NSData * (^)(void))source {
    if ((self = [super init]))
        _source = source;
    return self;
}

- (void)pasteboard:(NSPasteboard *)pb
                  item:(NSPasteboardItem *)item
    provideDataForType:(NSPasteboardType)type {
    if (_source) {
        _packet = _source();
        _source = nil;
    }
    if (_packet.length < 2)
        return;
    char kind = *(const char *)_packet.bytes;
    NSData *data = [_packet subdataWithRange:NSMakeRange(1, _packet.length - 1)];
    bool text = [type isEqual:NSPasteboardTypeString];
    if (text != (kind == 'T' || kind == 'P') || (!text && kind != 'I'))
        return;
    if ([type isEqual:NSPasteboardTypeTIFF])
        data = [NSBitmapImageRep imageRepWithData:data].TIFFRepresentation;
    if (data)
        [item setData:data forType:type];
}

@end

static bool promise(NSPasteboard *pb, uint32_t kinds, LinuxClipboard *source) {
    NSPasteboardItem *item = [NSPasteboardItem new];
    [item setDataProvider:source
                 forTypes:kinds & CLIP_TEXT ? @[ NSPasteboardTypeString ]
                                            : @[ NSPasteboardTypePNG, NSPasteboardTypeTIFF ]];
    if (kinds & CLIP_CONCEALED)
        [item setString:@"" forType:Concealed];
    return replace(pb, @[ item ]);
}

#ifndef FROSTLIGHT_PASTEBOARD_TEST
// Linux hears about every change of the clipboard. It only gets the content if
// the viewer's user copied it, be it with a shortcut, a menu or a button in
// the app. Their input shortly before the change tells.
#define SOON (2 * NSEC_PER_SEC)
static _Atomic(uint64_t) inputAt;
static _Atomic(NSInteger) before; // The clipboard when that input began.
static _Atomic(NSInteger) known;  // The last change Linux heard of or made.
static dispatch_source_t watch;   // AppKit thread only.

static uint64_t uptime(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }

static void pace(uint64_t interval) {
    dispatch_source_set_timer(watch, dispatch_time(DISPATCH_TIME_NOW, interval), interval, interval / 4);
}

static void publish(NSPasteboard *pb) {
    uint8_t why;
    NSData *data = readPasteboard(pb, &why);
    if (data) {
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            frostlightClipboard(data.bytes, data.length, false);
        });
    } else {
        frostlightRecord(RECORD_KEPT, &why, 1);
    }
}

static void checkClipboard(void) {
    static NSInteger pending;
    static bool copied;
    static int waited;
    NSPasteboard *pb = NSPasteboard.generalPasteboard;
    NSInteger change = pb.changeCount;
    bool active = uptime() - inputAt < SOON;
    if (change == known) {
        if (!active)
            pace(NSEC_PER_SEC);
        return;
    }
    // Apps empty the clipboard before they fill it.
    if (change != pending) {
        pending = change;
        copied = active && change > before;
        waited = 0;
        pace(NSEC_PER_SEC / 20);
        return;
    }
    bool empty = !pb.types.count;
    if (empty && ++waited < 20)
        return;
    known = change;
    if (empty || [pb.types containsObject:FromLinux])
        return;
    if (copied && inputFocused()) {
        publish(pb);
    } else {
        uint8_t why = 0;
        frostlightRecord(RECORD_KEPT, &why, 1);
    }
}

void watchClipboard(void) {
    known = NSPasteboard.generalPasteboard.changeCount;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (watch)
            return;
        watch = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
        dispatch_source_set_event_handler(watch, ^{
            @autoreleasepool {
                checkClipboard();
            }
        });
        pace(NSEC_PER_SEC);
        dispatch_resume(watch);
    });
}

void beginCopy(void) {
    @autoreleasepool {
        uint64_t now = uptime();
        if (now - inputAt >= SOON) {
            before = NSPasteboard.generalPasteboard.changeCount;
            dispatch_async(dispatch_get_main_queue(), ^{
                if (watch)
                    pace(NSEC_PER_SEC / 20);
            });
        }
        inputAt = now;
    }
}

// Apps fill this pasteboard when a drag begins, not when the button goes down.
static _Atomic(uint32_t) press; // Counts how often the button moved.
static _Atomic(bool) held;
static _Atomic(NSInteger) dragStart;

static NSPasteboard *dragged(void) { return [NSPasteboard pasteboardWithName:NSPasteboardNameDrag]; }

static void awaitDrag(uint32_t mine) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC / 20),
                   dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                       @autoreleasepool {
                           if (press != mine)
                               return;
                           NSPasteboard *pb = dragged();
                           if (pb.changeCount == dragStart || !pb.types.count)
                               return awaitDrag(mine);
                           NSData *record = inputFocused() ? describeDrag(pb) : nil;
                           if (record && press == mine)
                               frostlightRecord(RECORD_FILES, record.bytes, record.length);
                       }
                   });
}

void followDrag(bool down) {
    @autoreleasepool {
        uint32_t mine = ++press;
        held = down;
        if (!down)
            return;
        dragStart = dragged().changeCount;
        awaitDrag(mine);
    }
}

void exportDrag(void) {
    // Reading takes a while, and promised files are yet to be written.
    bool files = held && inputFocused();
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            NSPasteboard *pb = dragged();
            uint8_t why[] = {0, KEPT_HERE};
            NSData *data = files && pb.changeCount != dragStart ? readDrag(pb, 30, why + 1) : nil;
            if (data)
                frostlightClipboard(data.bytes, data.length, true);
            else
                frostlightRecord(RECORD_FILES, why, sizeof why);
        }
    });
}

bool importClipboard(const uint8_t *data, size_t length) {
    @autoreleasepool {
        if (!inputFocused())
            return false;
        NSPasteboard *pb = NSPasteboard.generalPasteboard;
        bool written = writePasteboard(pb, [NSData dataWithBytesNoCopy:(void *)data
                                                                length:length
                                                          freeWhenDone:NO]);
        known = pb.changeCount;
        return written;
    }
}

static NSData *answer; // Guarded by its semaphore.
static dispatch_semaphore_t answered;

static NSData *askLinux(void) {
    // A late answer to an earlier question.
    while (!dispatch_semaphore_wait(answered, DISPATCH_TIME_NOW))
        ;
    uint8_t one = 1;
    frostlightRecord(RECORD_WANTED, &one, 1);
    if (dispatch_semaphore_wait(answered, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC)))
        return nil;
    return answer;
}

void offerClipboard(uint32_t kinds) {
    @autoreleasepool {
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            answered = dispatch_semaphore_create(0);
        });
        static LinuxClipboard *source;
        source = [[LinuxClipboard alloc] initWithSource:^{
            return askLinux();
        }];
        NSPasteboard *pb = NSPasteboard.generalPasteboard;
        promise(pb, kinds, source);
        known = pb.changeCount;
    }
}

void provideClipboard(const uint8_t *data, size_t length) {
    @autoreleasepool {
        if (!answered)
            return;
        answer = length ? [NSData dataWithBytes:data length:length] : nil;
        dispatch_semaphore_signal(answered);
    }
}
#endif
