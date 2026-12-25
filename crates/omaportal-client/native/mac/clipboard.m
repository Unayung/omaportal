// The Mac's clipboard. Reading its contents may ask the user first, so that only
// happens when they paste.
#import "Viewer.h"
#import <AppKit/AppKit.h>

static NSPasteboard *on(void *board) { return (__bridge NSPasteboard *)board; }

static uint8_t *give(NSData *data, size_t *length) {
    uint8_t *bytes = malloc(data.length + 1);
    if (bytes) {
        memcpy(bytes, data.bytes, data.length);
        *length = data.length;
    }
    return bytes;
}

void *omaportal_board(bool everybody) {
    @autoreleasepool {
        NSPasteboard *pb =
            everybody ? NSPasteboard.generalPasteboard : NSPasteboard.pasteboardWithUniqueName;
        return (void *)CFBridgingRetain(pb);
    }
}

void omaportal_board_free(void *board) {
    @autoreleasepool {
        NSPasteboard *pb = CFBridgingRelease(board);
        if (![pb.name isEqual:NSPasteboardNameGeneral])
            [pb releaseGlobally];
    }
}

int64_t omaportal_board_changes(void *board) {
    @autoreleasepool {
        return on(board).changeCount;
    }
}

uint8_t *omaportal_board_formats(void *board, size_t *length) {
    @autoreleasepool {
        NSString *all = [on(board).types componentsJoinedByString:@"\n"] ?: @"";
        return give([all dataUsingEncoding:NSUTF8StringEncoding], length);
    }
}

static NSData *paths(NSPasteboard *pb) {
    NSArray<NSURL *> *files = [pb readObjectsForClasses:@[ NSURL.class ]
                                                options:@{
                                                    NSPasteboardURLReadingFileURLsOnlyKey : @YES
                                                }];
    NSMutableData *all = [NSMutableData data];
    for (NSURL *file in files) {
        // Some apps name a file by its number.
        const char *path = file.filePathURL.fileSystemRepresentation;
        if (path)
            [all appendBytes:path length:strlen(path) + 1];
    }
    return all.length ? all : nil;
}

static NSData *image(NSPasteboard *pb) {
    NSData *png = [pb dataForType:NSPasteboardTypePNG];
    if (png || ![pb.types containsObject:NSPasteboardTypeTIFF])
        return png;
    NSBitmapImageRep *rep = [NSBitmapImageRep imageRepWithData:[pb dataForType:NSPasteboardTypeTIFF]];
    return [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
}

uint8_t *omaportal_board_read(void *board, uint8_t *kind, size_t *length) {
    @autoreleasepool {
        NSPasteboard *pb = on(board);
        NSData *data = paths(pb);
        *kind = 'F';
        if (!data) {
            data = image(pb);
            *kind = 'I';
        }
        if (!data) {
            data = [[pb stringForType:NSPasteboardTypeString] dataUsingEncoding:NSUTF8StringEncoding];
            *kind = 'T';
        }
        return data ? give(data, length) : NULL;
    }
}

static NSArray<id<NSPasteboardWriting>> *items(uint8_t kind, NSData *data) {
    if (kind == 'F') {
        NSMutableArray *files = [NSMutableArray array];
        const char *path = data.bytes, *end = path + data.length;
        for (; path < end; path += strlen(path) + 1)
            [files addObject:[NSURL fileURLWithFileSystemRepresentation:path
                                                            isDirectory:NO
                                                          relativeToURL:nil]];
        return files;
    }
    if (kind == 'I') {
        NSPasteboardItem *item = [NSPasteboardItem new];
        [item setData:data forType:NSPasteboardTypePNG];
        return @[ item ];
    }
    NSString *text = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return text ? @[ text ] : @[];
}

bool omaportal_board_write(void *board, uint8_t kind, const uint8_t *bytes, size_t length,
                           const char *mark) {
    @autoreleasepool {
        NSPasteboard *pb = on(board);
        NSArray *all = items(kind, [NSData dataWithBytes:bytes length:length]);
        if (!all.count)
            return false;
        [pb clearContents];
        return [pb writeObjects:all] && (!*mark || [pb addTypes:@[ @(mark) ] owner:nil] > 0) &&
               (!*mark || [pb setData:[NSData data] forType:@(mark)]);
    }
}
