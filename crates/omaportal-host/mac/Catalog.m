#import "Host.h"
#import "WindowGeometry.h"
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <fcntl.h>
#import <os/log.h>
#include <sys/stat.h>
#include <unistd.h>

bool shareable(NSString *name, NSString *bundle) {
    // Neither are the small apps around windows of other computers.
    if (!bundle.length || [bundle hasPrefix:@"io.github.unayung.omaportal"])
        return false;
    NSString *identity = [NSString stringWithFormat:@"%@ %@", name, bundle];
    for (NSString *name in @[
             @"1password", @"bitwarden", @"keychain access", @"passwords", @"keepass", @"lastpass",
             @"dashlane", @"proton pass", @"loginwindow", @"securityagent"
         ])
        if ([identity localizedCaseInsensitiveContainsString:name])
            return false;
    return true;
}

// Direct window requests may also target a companion floating/panel window
// (e.g. QuickLook preview or Picture-in-Picture), which can sit at layer 3..100
// or carry an empty window title.
static bool eligible(SCWindow *w, bool direct) {
    SCRunningApplication *a = w.owningApplication;
    if (!a || !w.isOnScreen || !a.applicationName.length)
        return false;
    if (direct) {
        if (w.frame.size.width < 60 || w.frame.size.height < 40 ||
            (w.windowLayer != 0 && !companionIsFloatingLayer((int)w.windowLayer)))
            return false;
    } else {
        if (w.windowLayer != 0 || w.frame.size.width < 100 || w.frame.size.height < 60 ||
            !w.title.length)
            return false;
    }
    if (!shareable(a.applicationName, a.bundleIdentifier ?: @"unknown"))
        return false;
    return [NSRunningApplication runningApplicationWithProcessIdentifier:a.processID].activationPolicy ==
           NSApplicationActivationPolicyRegular;
}

static void addApps(NSMutableDictionary<NSString *, NSURL *> *apps, NSURL *root, bool folders) {
    for (NSURL *url in [[NSFileManager defaultManager]
               contentsOfDirectoryAtURL:root
             includingPropertiesForKeys:nil
                                options:NSDirectoryEnumerationSkipsHiddenFiles
                                  error:nil]) {
        if (![url.pathExtension isEqual:@"app"]) {
            if (folders)
                addApps(apps, url, false);
            continue;
        }
        NSBundle *bundle = [NSBundle bundleWithURL:url];
        NSString *bid = bundle.bundleIdentifier;
        if (!shareable(url.lastPathComponent, bid) ||
            [bundle.infoDictionary[@"LSUIElement"] boolValue] ||
            [bundle.infoDictionary[@"LSBackgroundOnly"] boolValue])
            continue;
        // A copy in a folder is an old one more often than the one to open.
        if (folders || !apps[bid])
            apps[bid] = url;
    }
}

// Only launch bundles found in normal applications directories and the folders
// in them. Never accept a file path or an open(1) argument from the viewer.
static NSDictionary<NSString *, NSURL *> *installedApps(void) {
    NSMutableDictionary *apps = [NSMutableDictionary dictionary];
    for (NSString *root in @[
             @"/System/Applications", @"/Applications",
             [@"~/Applications" stringByExpandingTildeInPath]
         ])
        addApps(apps, [NSURL fileURLWithPath:root], true);
    return apps;
}

// Apple's own apps have a name in every language.
static NSString *translatedName(NSURL *app) {
    if (![app.path hasPrefix:@"/System/"])
        return nil;
    NSString *path = [app.path stringByAppendingPathComponent:@"Contents/Resources/InfoPlist.loctable"];
    NSDictionary *table = [NSDictionary dictionaryWithContentsOfFile:path];
    NSString *language = [NSBundle preferredLocalizationsFromArray:table.allKeys ?: @[]
                                                    forPreferences:NSLocale.preferredLanguages]
                             .firstObject;
    NSDictionary *texts = table[language ?: @""];
    return texts[@"CFBundleDisplayName"] ?: texts[@"CFBundleName"];
}

NSDictionary<NSString *, NSString *> *appNames(bool installed) {
    NSMutableDictionary *names = [NSMutableDictionary dictionary];
    if (installed)
        [installedApps()
            enumerateKeysAndObjectsUsingBlock:^(NSString *bid, NSURL *url, BOOL *stop __unused) {
                names[url.lastPathComponent.stringByDeletingPathExtension] = bid;
                NSString *name = translatedName(url);
                if (name.length)
                    names[name] = bid;
            }];
    for (NSRunningApplication *app in NSWorkspace.sharedWorkspace.runningApplications) {
        if (!app.bundleIdentifier.length)
            continue;
        bool regular = app.activationPolicy == NSApplicationActivationPolicyRegular;
        for (NSString *name in @[
                 app.bundleURL.lastPathComponent.stringByDeletingPathExtension ?: @"",
                 app.localizedName ?: @""
             ])
            if (name.length && (regular || !names[name]))
                names[name] = app.bundleIdentifier;
    }
    return names;
}

static NSData *readSmallFile(NSString *path) {
    if (!path.length)
        return nil;
    int fd = open(path.fileSystemRepresentation, O_RDONLY);
    if (fd < 0)
        return nil;
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode) || st.st_size <= 0 ||
        st.st_size > 16 * 1024 * 1024) {
        close(fd);
        return nil;
    }
    NSMutableData *data = [NSMutableData dataWithLength:(NSUInteger)st.st_size];
    uint8_t *buf = data.mutableBytes;
    size_t got = 0;
    while (got < (size_t)st.st_size) {
        ssize_t n = read(fd, buf + got, (size_t)st.st_size - got);
        if (n <= 0) {
            close(fd);
            return nil;
        }
        got += (size_t)n;
    }
    close(fd);
    return data;
}

// Load bundle icons directly from Info.plist resources instead of calling
// -[NSWorkspace iconForFile:] or -[NSImage initWithContentsOfURL:]. Those call
// CFURLCopyResourcePropertyForKey -> getattrlist on third-party app bundles,
// which can stall for 10s in the macOS Sandbox for kTCCServiceSystemPolicyAppBundles.
static NSImage *bundleIcon(NSURL *url) {
    NSBundle *bundle = [NSBundle bundleWithURL:url];
    if (!bundle)
        return nil;
    NSDictionary *info = bundle.infoDictionary;
    NSMutableArray<NSString *> *names = [NSMutableArray array];
    for (NSString *key in @[ @"CFBundleIconFile", @"CFBundleIconName" ]) {
        id val = info[key];
        if ([val isKindOfClass:NSString.class] && [(NSString *)val length])
            [names addObject:val];
    }
    id iconsDict = info[@"CFBundleIcons"];
    if ([iconsDict isKindOfClass:NSDictionary.class]) {
        id primary = iconsDict[@"CFBundlePrimaryIcon"];
        if ([primary isKindOfClass:NSDictionary.class]) {
            id name = primary[@"CFBundleIconName"];
            if ([name isKindOfClass:NSString.class] && [(NSString *)name length])
                [names addObject:name];
        }
    }
    NSString *resources = [url.path stringByAppendingPathComponent:@"Contents/Resources"];
    for (NSString *raw in names) {
        NSString *base = [raw.pathExtension.lowercaseString isEqualToString:@"icns"]
                             ? raw.stringByDeletingPathExtension
                             : raw;
        NSString *icnsPath =
            [resources stringByAppendingPathComponent:[base stringByAppendingPathExtension:@"icns"]];
        NSData *data = readSmallFile(icnsPath);
        if (data) {
            NSImage *image = [[NSImage alloc] initWithData:data];
            if (image)
                return image;
        }
    }
    return nil;
}

static NSString *iconData(NSURL *url) {
    if (!url)
        return @"";
    static NSCache *icons;
    if (!icons) {
        icons = [NSCache new];
        icons.totalCostLimit = 8 * 1024 * 1024;
        icons.countLimit = 512;
    }
    struct stat st;
    NSString *path = url.path;
    NSString *stamp = @"";
    if (path.length && stat(path.fileSystemRepresentation, &st) == 0) {
        stamp = [NSString
            stringWithFormat:@"%ld.%ld", (long)st.st_mtimespec.tv_sec, st.st_mtimespec.tv_nsec];
    }
    NSArray *key = @[ path ?: @"", stamp ];
    NSString *cached = [icons objectForKey:key];
    if (cached)
        return cached;
    // The files of Apple's own apps have some odd pictures in macOS 27: an empty one for
    // Books, a square one for Phone. For these apps, the system answers at once.
    NSImage *icon = [path hasPrefix:@"/System/"] ? [NSWorkspace.sharedWorkspace iconForFile:path]
                                                 : bundleIcon(url);
    if (!icon) {
        [icons setObject:@"" forKey:key cost:1];
        return @"";
    }
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                    pixelsWide:64
                                                                    pixelsHigh:64
                                                                 bitsPerSample:8
                                                               samplesPerPixel:4
                                                                      hasAlpha:YES
                                                                      isPlanar:NO
                                                                colorSpaceName:NSDeviceRGBColorSpace
                                                                   bytesPerRow:0
                                                                  bitsPerPixel:0];
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
    [icon drawInRect:NSMakeRect(0, 0, 64, 64)];
    [NSGraphicsContext restoreGraphicsState];
    NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    NSString *encoded = [png base64EncodedStringWithOptions:0];
    if (encoded)
        [icons setObject:encoded forKey:key cost:encoded.length];
    return encoded ?: @"";
}

typedef void (^Reply)(NSData *);

static NSData *queryError(NSString *reason) {
    return [[NSString stringWithFormat:@"ERROR %@\n", reason] dataUsingEncoding:NSUTF8StringEncoding];
}

// Whether it came with macOS. Only a link to Safari is in /Applications.
// JSON would have 1 for @(a || b), and launchers of 0.4.1 only take true or false.
static NSNumber *included(NSString *bid, NSURL *app) {
    return [app.path hasPrefix:@"/System/"] || [bid isEqualToString:@"com.apple.Safari"] ? @YES : @NO;
}

static NSData *catalog(SCShareableContent *content) {
    NSMutableDictionary *apps = [NSMutableDictionary dictionary];
    [installedApps()
        enumerateKeysAndObjectsUsingBlock:^(NSString *bid, NSURL *url, BOOL *stop __unused) {
            apps[bid] = @{
                @"name" : url.lastPathComponent.stringByDeletingPathExtension,
                @"icon" : iconData(url),
                @"running" : @NO,
                @"system" : included(bid, url)
            };
        }];
    for (NSRunningApplication *running in NSWorkspace.sharedWorkspace.runningApplications) {
        NSString *bid = running.bundleIdentifier;
        if (running.activationPolicy != NSApplicationActivationPolicyRegular ||
            !shareable(running.localizedName, bid))
            continue;
        apps[bid] = @{
            @"name" : running.localizedName ?: bid,
            @"icon" : apps[bid][@"icon"] ?: iconData(running.bundleURL),
            @"running" : @YES,
            @"system" : apps[bid][@"system"] ?: included(bid, running.bundleURL)
        };
    }
    NSMutableArray *windows = [NSMutableArray array];
    for (SCWindow *w in content.windows) {
        SCRunningApplication *a = w.owningApplication;
        if (!eligible(w, false) || !a.bundleIdentifier || !apps[a.bundleIdentifier])
            continue;
        [windows addObject:@{
            @"id" : @(w.windowID),
            @"pid" : @(a.processID),
            @"bundle" : a.bundleIdentifier,
            @"title" : cleanTextField(w.title)
        }];
    }
    NSData *data = [NSJSONSerialization dataWithJSONObject:@{@"apps" : apps, @"windows" : windows}
                                                   options:0
                                                     error:nil];
    return data ?: queryError(@"Could not read application list");
}

// Owned by the serial query host on the main queue. Keep the selected
// filter, never a screenshot or a continuously recording background stream.
static SCShareableContent *snapshot;
static NSTimeInterval snapshotTime;
static SCWindow *previewWindow;
static SCContentFilter *previewFilter;

static void clearSnapshot(void) {
    snapshot = nil;
    previewWindow = nil;
    previewFilter = nil;
}

static void preview(SCWindow *w, Reply reply) {
    if (!previewFilter || w.windowID != previewWindow.windowID ||
        w.owningApplication.processID != previewWindow.owningApplication.processID) {
        previewWindow = w;
        previewFilter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:w];
        os_log_debug(OS_LOG_DEFAULT, "omaportal query created preview filter");
    } else {
        os_log_debug(OS_LOG_DEFAULT, "omaportal query reused preview filter");
    }
    SCStreamConfiguration *c = [SCStreamConfiguration new];
    CGFloat scale = MIN(560. / w.frame.size.width, 360. / w.frame.size.height);
    c.width = MAX(1, round(w.frame.size.width * scale));
    c.height = MAX(1, round(w.frame.size.height * scale));
    c.ignoreShadowsSingleWindow = YES;
    c.showsCursor = NO;
    [SCScreenshotManager
        captureImageWithFilter:previewFilter
                 configuration:c
             completionHandler:^(CGImageRef image, NSError *error __unused) {
                 NSData *png = nil;
                 if (image) {
                     NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:image];
                     png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
                 }
                 dispatch_async(dispatch_get_main_queue(), ^{
                     if (!png)
                         clearSnapshot();
                     reply(png ?: queryError(@"Preview unavailable"));
                 });
             }];
}

static void openBundle(NSString *bid, void (^ready)(NSString *)) {
    NSURL *url = installedApps()[bid];
    if (!url) {
        ready(@"Application no longer installed");
        return;
    }
    pid_t before = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    [NSWorkspace.sharedWorkspace
        openApplicationAtURL:url
               configuration:[NSWorkspaceOpenConfiguration configuration]
           completionHandler:^(NSRunningApplication *app, NSError *error) {
               dispatch_async(dispatch_get_main_queue(), ^{
                   noteFront(app.processIdentifier, before);
                   ready(app ? nil : (error.localizedDescription ?: @"Application could not open"));
               });
           }];
}

// ScreenCaptureKit completes on a background queue. Resolve and launch on the AppKit thread.
static void fetchWindows(void (^ready)(SCShareableContent *, NSError *)) {
    [SCShareableContent
        getShareableContentExcludingDesktopWindows:YES
                               onScreenWindowsOnly:YES
                                 completionHandler:^(SCShareableContent *content, NSError *error) {
                                     dispatch_async(dispatch_get_main_queue(), ^{
                                         ready(content, error);
                                     });
                                 }];
}

static SCWindow *findWindow(SCShareableContent *content, CGWindowID wid, int pid, bool direct) {
    for (SCWindow *w in content.windows)
        if (w.windowID == wid && w.owningApplication.processID == pid && eligible(w, direct))
            return w;
    return nil;
}

static NSString *windowRow(SCWindow *w) {
    SCRunningApplication *a = w.owningApplication;
    return [NSString stringWithFormat:@"%u\t%d\t%@\t%@\n", w.windowID, a.processID,
                                      cleanTextField(a.applicationName), cleanTextField(w.title)];
}

static void runApplication(void (^start)(void)) {
    @autoreleasepool {
        becomeApp();
        start();
        [NSApp run];
    }
}

static NSData *windowList(SCShareableContent *content) {
    NSMutableData *rows = [NSMutableData data];
    NSMutableDictionary *icons = [NSMutableDictionary dictionary];
    for (SCWindow *w in content.windows) {
        if (!eligible(w, false))
            continue;
        NSString *row = windowRow(w);
        SCRunningApplication *a = w.owningApplication;
        NSNumber *key = @(a.processID);
        if (!icons[key]) {
            NSRunningApplication *app =
                [NSRunningApplication runningApplicationWithProcessIdentifier:a.processID];
            icons[key] = iconData(app.bundleURL);
        }
        row = [NSString
            stringWithFormat:@"%@\t%@\t%@", cleanTextField(a.bundleIdentifier ?: @""), icons[key], row];
        [rows appendData:[row dataUsingEncoding:NSUTF8StringEncoding]];
    }
    return rows;
}

static void withWindows(void (^ready)(SCShareableContent *)) {
    // A locked session can still list windows but deliver no video or AX window.
    // Check before opening an app or announcing a successful stream. Keep the
    // transient capture-error prefix understood by already running viewers.
    if (sessionLocked()) {
        fail(@"macOS could not start display capture. Wake and unlock the Mac to mirror windows.");
    }
    fetchWindows(^(SCShareableContent *content, NSError *error) {
        if (!content || error)
            fail(error.localizedDescription ?: @"Could not list windows");
        ready(content);
    });
}

void omaportalWindow(CGWindowID wid, int pid, int rate, bool allowed) {
    runApplication(^{
        withWindows(^(SCShareableContent *content) {
            SCWindow *target = findWindow(content, wid, pid, true);
            if (target) {
                startWindow(target, rate, allowed);
                return;
            }
            CGDirectDisplayID main = onlineMainDisplay();
            if (main && CGDisplayIsAsleep(main))
                fail(@"Mac display is asleep. Wake it to resume the mirror.");
            fail(@"Window no longer available. Reopen the picker.");
        });
    });
}

// Resolve and capture in the same signed process. Open the app at most once.
// ScreenCaptureKit lists windows in no particular order.
static SCWindow *inFront(NSArray<SCWindow *> *windows) {
    NSArray *order = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    for (NSDictionary *info in order)
        for (SCWindow *w in windows)
            if ([info[(__bridge NSString *)kCGWindowNumber] isEqual:@(w.windowID)])
                return w;
    return windows.firstObject;
}

static void resolveMirror(NSString *bid, int rate, bool allowed, bool front, int attempt) {
    withWindows(^(SCShareableContent *content) {
        NSMutableArray<SCWindow *> *windows = [NSMutableArray array];
        for (SCWindow *w in content.windows)
            if ([w.owningApplication.bundleIdentifier isEqual:bid] && eligible(w, false))
                [windows addObject:w];
        if (windows.count > 1 && !front) {
            sendPacket([@"CHOOSE\n" dataUsingEncoding:NSUTF8StringEncoding]);
            omaportalExit(0);
        }
        SCWindow *target = inFront(windows);
        if (target) {
            NSString *row = [@"TARGET\t" stringByAppendingString:windowRow(target)];
            sendPacket([row dataUsingEncoding:NSUTF8StringEncoding]);
            startWindow(target, rate, allowed);
        } else if (!attempt) {
            openBundle(bid, ^(NSString *error) {
                if (error)
                    fail(error);
                resolveMirror(bid, rate, allowed, front, 1);
            });
        } else if (attempt >= 40) {
            fail(@"App opened without a shareable window. Try Desktop.");
        } else {
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 125 * NSEC_PER_MSEC),
                           dispatch_get_main_queue(), ^{
                               resolveMirror(bid, rate, allowed, front, attempt + 1);
                           });
        }
    });
}

void omaportalMirror(const char *bundle, int rate, bool allowed, bool front) {
    runApplication(^{
        resolveMirror([NSString stringWithUTF8String:bundle], rate, allowed, front, 0);
    });
}

// A cached SCWindow is a snapshot. Recheck the one live WindowServer entry
// before reusing its filter, including owner, visibility and geometry.
static bool stillVisible(SCWindow *w) {
    NSArray *rows =
        CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, w.windowID));
    NSDictionary *row = rows.firstObject;
    NSDictionary *bounds = row[(__bridge id)kCGWindowBounds];
    CGRect rect;
    return bounds && [row[(__bridge id)kCGWindowNumber] unsignedIntValue] == w.windowID &&
           [row[(__bridge id)kCGWindowOwnerPID] intValue] == w.owningApplication.processID &&
           [row[(__bridge id)kCGWindowIsOnscreen] boolValue] &&
           [row[(__bridge id)kCGWindowLayer] intValue] == 0 &&
           CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)bounds, &rect) &&
           CGRectEqualToRect(rect, w.frame);
}

static void answer(NSString *kind, CGWindowID wid, int pid, Reply reply) {
    if (wid) {
        SCWindow *w = findWindow(snapshot, wid, pid, false);
        if (w)
            preview(w, reply);
        else
            reply(queryError(@"Window closed"));
    } else if ([kind isEqual:@"catalog"]) {
        reply(catalog(snapshot));
    } else {
        reply(windowList(snapshot));
    }
}

static void request(NSString *kind, CGWindowID wid, int pid, Reply reply) {
    if (!CGPreflightScreenCaptureAccess()) {
        clearSnapshot();
        reply(queryError(@"Enable Screen Recording for omaportal"));
        return;
    }
    NSTimeInterval age = NSProcessInfo.processInfo.systemUptime - snapshotTime;
    if (wid && snapshot && age < 10) {
        SCWindow *w = findWindow(snapshot, wid, pid, false);
        if (w && stillVisible(w)) {
            preview(w, reply);
            return;
        }
    } else if (!wid && snapshot && age < 0.35) {
        answer(kind, wid, pid, reply);
        return;
    }
    clearSnapshot();
    os_log_debug(OS_LOG_DEFAULT, "omaportal query refreshing window list");
    fetchWindows(^(SCShareableContent *content, NSError *error) {
        if (!content || error) {
            reply(queryError(error.localizedDescription ?: @"Could not list windows"));
            return;
        }
        snapshot = content;
        snapshotTime = NSProcessInfo.processInfo.systemUptime;
        answer(kind, wid, pid, reply);
    });
}

bool omaportalQuit(const char *bundle) {
    @autoreleasepool {
        NSString *bid = [NSString stringWithUTF8String:bundle];
        // The desktop belongs to the Finder, and nobody would start it again.
        if ([bid isEqual:@"com.apple.finder"])
            return false;
        bool asked = false;
        for (NSRunningApplication *app in
             [NSRunningApplication runningApplicationsWithBundleIdentifier:bid])
            asked |= [app terminate];
        return asked;
    }
}

void omaportalRunQueries(void) {
    runApplication(^{
        [NSTimer
            scheduledTimerWithTimeInterval:5
                                   repeats:YES
                                     block:^(NSTimer *timer __unused) {
                                         if (snapshot &&
                                             NSProcessInfo.processInfo.systemUptime - snapshotTime >= 10)
                                             clearSnapshot();
                                     }];
    });
}

// The socket worker waits off the AppKit thread. Framework callbacks retain
// only their own data, never a Rust borrow, socket or streaming session.
void omaportalQuery(const char *kind, CGWindowID wid, int pid, void *out) {
    @autoreleasepool {
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block NSData *result;
        NSString *name = [NSString stringWithUTF8String:kind];
        dispatch_async(dispatch_get_main_queue(), ^{
            request(name, wid, pid, ^(NSData *data) {
                result = data;
                dispatch_semaphore_signal(done);
            });
        });
        dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
        omaportalQueryReply(out, result.bytes, result.length);
    }
}
