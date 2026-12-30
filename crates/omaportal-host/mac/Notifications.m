// Passes on the notifications that this Mac shows. No app can ask macOS for
// those of others, but Notification Center draws them in windows, which
// Accessibility can read. Apple may rearrange these at any time. So this relies
// on little more than the kind of an element and its label, and it leaves alone
// what it doesn't recognize.
#import "Elements.h"
#import "Host.h"

enum { MAX_ELEMENTS = 2000, MAX_TITLE = 200, MAX_TEXT = 1000, MAX_SEEN = 500, MAX_PRESSABLE = 100 };

// Seconds until an element has all of its text, between two looks if nothing
// seems to change, and until a text can come again if nothing else tells two
// notifications apart.
static const NSTimeInterval Settles = 0.2, Pause = 2, Forgets = 60;

@interface Notice : NSObject
@property id element;
@property NSString *identifier, *label, *stacking, *app;
// Several of an app lie on top of each other, and this one is the first.
@property bool stack;
@end
@implementation Notice
@end

// Everything here belongs to the main queue.
static AXObserverRef observer;
static pid_t observed;
static id center;
// What was there before anybody asked is old.
static bool arriving;
static NSSet<NSString *> *before;
static NSMutableDictionary<NSString *, NSNumber *> *seen, *numbers;
static NSMutableDictionary<NSNumber *, Notice *> *pressable;
static uint32_t last;

static NSString *cut(NSString *text, NSUInteger length) {
    if (text.length > length)
        text = [text substringToIndex:[text rangeOfComposedCharacterSequenceAtIndex:length].location];
    return [text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
}

// The text can have lines, but nothing else that a terminal would act on.
static NSString *lines(NSString *text) {
    NSMutableArray *all = [NSMutableArray array];
    [text enumerateLinesUsingBlock:^(NSString *line, BOOL *stop __unused) {
        [all addObject:cleanTextField(line)];
    }];
    return cut([all componentsJoinedByString:@"\n"], MAX_TEXT);
}

// macOS ends the label of a stack with a remark, and that of a notification
// from an iPhone too. These are the ones of all languages, longest first.
static NSArray<NSString *> *remarks(void) {
    static NSArray *all;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        NSMutableSet *found = [NSMutableSet set];
        NSDictionary *languages = [NSDictionary
            dictionaryWithContentsOfFile:@"/System/Library/CoreServices/NotificationCenter.app/Contents/"
                                         @"Resources/Localizable.loctable"];
        for (NSDictionary *texts in languages.allValues) {
            if (![texts isKindOfClass:NSDictionary.class])
                continue;
            for (NSString *key in
                 @[ @"%@, %@, stacked, from iPhone", @"%@, %@, stacked", @"%@, %@, from iPhone" ]) {
                NSString *format = texts[key];
                if (![format isKindOfClass:NSString.class])
                    continue;
                NSRange argument = [format rangeOfString:@"@" options:NSBackwardsSearch];
                if (argument.length && NSMaxRange(argument) < format.length)
                    [found addObject:[format substringFromIndex:NSMaxRange(argument)]];
            }
        }
        all = [found.allObjects sortedArrayUsingComparator:^(NSString *a, NSString *b) {
            return [@(b.length) compare:@(a.length)];
        }];
    });
    return all;
}

static NSString *withoutRemark(NSString *label) {
    for (NSString *remark in remarks())
        if (label.length > remark.length && [label hasSuffix:remark])
            return [label substringToIndex:label.length - remark.length];
    return label;
}

static bool divides(unichar c) {
    // Commas of all kinds, and marks for the direction of writing.
    return [NSCharacterSet.whitespaceCharacterSet characterIsMember:c] ||
           [@",，、،\u200e\u200f" rangeOfString:[NSString stringWithCharacters:&c length:1]].length;
}

static NSString *skipDividers(NSString *text) {
    NSUInteger i = 0;
    while (i < text.length && divides([text characterAtIndex:i]))
        i++;
    return [text substringFromIndex:i];
}

// The longest of these names that the label begins with.
static NSString *leadingName(NSString *label, NSDictionary<NSString *, NSString *> *names) {
    NSString *best = nil;
    for (NSString *name in names)
        if (name.length > best.length && [label hasPrefix:name] &&
            (name.length == label.length || divides([label characterAtIndex:name.length])))
            best = name;
    return best;
}

static NSDictionary<NSString *, NSString *> *installedNames(void) {
    static NSDictionary *names;
    static CFAbsoluteTime listed;
    CFAbsoluteTime now = CFAbsoluteTimeGetCurrent();
    if (!names || now - listed > Forgets) {
        names = appNames(true);
        listed = now;
    }
    return names;
}

static NSDictionary *children(id element, NSMutableArray *queue) {
    NSArray *has = values(element, @[
        (__bridge id)kAXRoleAttribute, (__bridge id)kAXSubroleAttribute,
        (__bridge id)kAXIdentifierAttribute, (__bridge id)kAXValueAttribute,
        (__bridge id)kAXChildrenAttribute
    ]);
    [queue addObjectsFromArray:value(has, 4, NSArray.class) ?: @[]];
    return @{
        @"role" : value(has, 0, NSString.class) ?: @"",
        @"subrole" : value(has, 1, NSString.class) ?: @"",
        @"identifier" : value(has, 2, NSString.class) ?: @"",
        @"text" : value(has, 3, NSString.class) ?: @""
    };
}

// The title and then the rest, from versions that keep them apart.
static NSArray<NSString *> *texts(id element) {
    NSMutableArray *found = [NSMutableArray array], *queue = [NSMutableArray arrayWithObject:element];
    for (NSUInteger i = 0; i < queue.count && i < 60; i++) {
        NSDictionary *has = children(queue[i], queue);
        if ([has[@"role"] isEqual:(__bridge id)kAXStaticTextRole] && [has[@"text"] length] &&
            ![@[ @"header", @"date" ] containsObject:has[@"identifier"]])
            [found addObject:has[@"text"]];
    }
    return found;
}

static Notice *notice(id element, NSString *identifier, bool stack) {
    NSArray *has = values(
        element,
        @[ (__bridge id)kAXDescriptionAttribute, @"AXAttributedDescription", @"AXStackingIdentifier" ]);
    Notice *notice = [Notice new];
    notice.element = element;
    notice.identifier = identifier;
    notice.stack = stack;
    notice.stacking = value(has, 2, NSString.class);
    NSString *label = value(has, 0, NSString.class);
    if (!label.length)
        label = [value(has, 1, NSAttributedString.class) string];
    if (!label.length)
        label = [texts(element) componentsJoinedByString:@", "];
    notice.label = withoutRemark(skipDividers(label ?: @""));
    return notice;
}

// The newest comes first. Tells whether it is the list that opens with a click
// on the clock, where old ones come back.
static NSArray<Notice *> *notices(bool *list) {
    NSArray *kinds = @[ @"AXNotificationCenterBanner", @"AXNotificationCenterAlert" ];
    NSArray *stacks = @[ @"AXNotificationCenterBannerStack", @"AXNotificationCenterAlertStack" ];
    NSArray *others =
        @[ @"widget-editor-button", @"AXShowHistoryButton", @"today-view-onboarding-text" ];
    NSMutableArray *found = [NSMutableArray array];
    NSArray *windows = value(values(center, @[ (__bridge id)kAXWindowsAttribute ]), 0, NSArray.class);
    for (id window in windows) {
        NSUInteger count = found.count;
        bool more = false;
        NSMutableArray *queue = [NSMutableArray arrayWithObject:window];
        for (NSUInteger i = 0; i < queue.count && i < MAX_ELEMENTS; i++) {
            NSMutableArray *inside = [NSMutableArray array];
            NSDictionary *has = children(queue[i], inside);
            bool stack = [stacks containsObject:has[@"subrole"]];
            // Those on the desktop have a window for themselves.
            bool widget = [has[@"identifier"] hasPrefix:@"widget-local:"];
            more = more || widget || [others containsObject:has[@"identifier"]];
            if (stack || [kinds containsObject:has[@"subrole"]])
                [found addObject:notice(queue[i], has[@"identifier"], stack)];
            else if (!widget)
                [queue addObjectsFromArray:inside];
        }
        *list = *list || (more && found.count > count);
    }
    return found;
}

// Versions before 27 say which app it is, and begin the label with the title.
static NSString *stackingApp(NSString *stacking) {
    NSString *prefix = @"bundleIdentifier=";
    if (![stacking hasPrefix:prefix])
        return nil;
    NSMutableCharacterSet *allowed = [NSMutableCharacterSet alphanumericCharacterSet];
    [allowed addCharactersInString:@"._-"];
    NSString *rest = [stacking substringFromIndex:prefix.length];
    NSRange end = [rest rangeOfCharacterFromSet:allowed.invertedSet];
    return end.length ? [rest substringToIndex:end.location] : rest;
}

static void report(Notice *notice) {
    NSString *label = notice.label, *app = stackingApp(notice.stacking), *name;
    NSDictionary *names = appNames(false);
    if (app) {
        name = [names allKeysForObject:app].firstObject
                   ?: [installedNames() allKeysForObject:app].firstObject;
    } else {
        name = leadingName(label, names);
        if (!name)
            name = leadingName(label, names = installedNames());
        app = names[name ?: @""];
        label = skipDividers([label substringFromIndex:name.length]);
    }
    if (!shareable(name ?: label, app ?: @"unknown"))
        return;
    NSArray<NSString *> *parts = texts(notice.element);
    NSRange comma = [label rangeOfString:@", "];
    // This is how the title, the subtitle and the message are joined in every
    // language. If the title has a comma itself, its rest moves to the text.
    if (parts.count < 2)
        parts = comma.length ? @[
            [label substringToIndex:comma.location], [label substringFromIndex:NSMaxRange(comma)]
        ]
                             : @[ label ];
    NSString *title = cut(cleanTextField(parts[0]), MAX_TITLE);
    NSString *text = lines(
        [[parts subarrayWithRange:NSMakeRange(1, parts.count - 1)] componentsJoinedByString:@"\n"]);
    if (!title.length && !text.length)
        return;
    // A notification that says something else now stays the same one. A stack
    // isn't one, whatever its identifier.
    bool unique = !notice.stack && [[NSUUID alloc] initWithUUIDString:notice.identifier];
    NSNumber *number = unique ? numbers[notice.identifier] : nil;
    if (!number)
        number = @(++last);
    if (unique)
        numbers[notice.identifier] = number;
    notice.app = app;
    // Pressing a stack would only spread it out.
    if (!notice.stack)
        pressable[number] = notice;
    NSMutableData *line = [[NSJSONSerialization dataWithJSONObject:@{
        @"n" : number,
        @"app" : app ?: @"",
        @"name" : cut(cleanTextField(name), MAX_TITLE),
        @"title" : title,
        @"text" : text
    }
                                                           options:0
                                                             error:nil] mutableCopy];
    [line appendBytes:"\n" length:1];
    sendPacket(line);
}

static void tidy(CFAbsoluteTime now) {
    for (NSString *entry in seen.allKeys) {
        NSString *identifier = [entry componentsSeparatedByString:@"\n"].firstObject;
        if (now - seen[entry].doubleValue > Forgets && ![[NSUUID alloc] initWithUUIDString:identifier])
            [seen removeObjectForKey:entry];
    }
    if (seen.count > MAX_SEEN) {
        NSArray *oldest = [seen keysSortedByValueUsingSelector:@selector(compare:)];
        NSArray *extra = [oldest subarrayWithRange:NSMakeRange(0, seen.count - MAX_SEEN)];
        [seen removeObjectsForKeys:extra];
        for (NSString *entry in extra)
            [numbers removeObjectForKey:[entry componentsSeparatedByString:@"\n"].firstObject];
    }
    for (NSNumber *number in pressable.allKeys)
        if (number.unsignedIntValue + MAX_PRESSABLE < last)
            [pressable removeObjectForKey:number];
}

static void look(void);

static void lookSoon(NSTimeInterval delay) {
    static bool planned;
    if (planned)
        return;
    planned = true;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(delay * NSEC_PER_SEC)),
                   dispatch_get_main_queue(), ^{
                       planned = false;
                       look();
                   });
}

static void look(void) {
    if (!center)
        return;
    @autoreleasepool {
        bool list = false, unsettled = false;
        NSArray<Notice *> *found = notices(&list);
        CFAbsoluteTime now = CFAbsoluteTimeGetCurrent();
        NSMutableSet *entries = [NSMutableSet set];
        for (Notice *notice in found.reverseObjectEnumerator) {
            NSString *entry = [NSString stringWithFormat:@"%@\n%@", notice.identifier, notice.label];
            [entries addObject:entry];
            bool known = seen[entry] != nil;
            // SwiftUI can take a moment to fill in the text.
            if (!known && !arriving && !list && ![before containsObject:entry]) {
                unsettled = true;
                continue;
            }
            seen[entry] = @(now);
            if (!known && !arriving && !list)
                report(notice);
        }
        before = entries;
        arriving = false;
        tidy(now);
        if (unsettled)
            lookSoon(Settles);
    }
}

static void changed(AXObserverRef from __unused, AXUIElementRef element __unused,
                    CFStringRef what __unused, void *context __unused) {
    lookSoon(0.05);
}

// Notification Center can end at any time, and macOS starts another.
static void observe(pid_t pid) {
    if (pid == observed)
        return;
    if (observer) {
        CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer),
                              kCFRunLoopCommonModes);
        CFRelease(observer);
        observer = NULL;
    }
    observed = pid;
    center = nil;
    if (!pid)
        return;
    arriving = true;
    center = CFBridgingRelease(AXUIElementCreateApplication(pid));
    if (AXObserverCreate(pid, changed, &observer) != kAXErrorSuccess)
        return;
    for (id name in @[
             (__bridge id)kAXWindowCreatedNotification, (__bridge id)kAXCreatedNotification,
             (__bridge id)kAXLayoutChangedNotification
         ])
        AXObserverAddNotification(observer, (__bridge AXUIElementRef)center, (__bridge CFStringRef)name,
                                  NULL);
    CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), kCFRunLoopCommonModes);
}

static void prepare(void) {
    seen = [NSMutableDictionary dictionary];
    numbers = [NSMutableDictionary dictionary];
    pressable = [NSMutableDictionary dictionary];
}

void omaportalNotifications(void) {
    @autoreleasepool {
        becomeApp();
        prepare();
        // For all elements, so that one which hangs doesn't hold up the others.
        id everything = CFBridgingRelease(AXUIElementCreateSystemWide());
        AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)everything, 0.5);
        sendPacket([@"NOTIFICATIONS 1\n" dataUsingEncoding:NSUTF8StringEncoding]);
        // Without a window, macOS would soon let this process sleep.
        id activity = [NSProcessInfo.processInfo
            beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep
                              reason:@"Passing on notifications"];
        void (^check)(NSTimer *) = ^(NSTimer *timer __unused) {
            observe([NSRunningApplication
                        runningApplicationsWithBundleIdentifier:@"com.apple.notificationcenterui"]
                        .firstObject.processIdentifier);
            look();
        };
        check(nil);
        [NSTimer scheduledTimerWithTimeInterval:Pause repeats:YES block:check].tolerance = Pause / 4;
        [NSApp run];
        [NSProcessInfo.processInfo endActivity:activity];
    }
}

void openNotification(uint32_t number) {
    dispatch_async(dispatch_get_main_queue(), ^{
        Notice *notice = pressable[@(number)];
        if (!notice)
            return;
        // It brings its app to the front, and a mirror follows.
        NSRunningApplication *app =
            [NSRunningApplication runningApplicationsWithBundleIdentifier:notice.app ?: @""].firstObject;
        noteFront(app.processIdentifier, NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier);
        AXUIElementPerformAction((__bridge AXUIElementRef)notice.element, kAXPressAction);
    });
}
