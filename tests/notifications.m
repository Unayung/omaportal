// The windows of a made-up Notification Center become lines of text, one for
// each notification, and a number leads back to it.
#import "../crates/omaportal-host/mac/Host.h"
#include <assert.h>

@interface Item : NSObject
@property NSDictionary *has;
@end
@implementation Item
@end

static Item *fake;
static NSMutableArray<NSDictionary *> *sent;
static NSMutableArray *pressed;
static NSMutableArray<NSNumber *> *fronts;
static CFAbsoluteTime uptime;

@interface NSDictionary (Texts)
+ (NSDictionary *)textsIn:(NSString *)path;
@end
@implementation NSDictionary (Texts)

+ (NSDictionary *)textsIn:(NSString *)path {
    assert([path hasPrefix:@"/System/"]);
    return @{
        @"LocProvenance" : @"none",
        @"en" : @{
            @"%@, %@, stacked" : @"%@, %@, stacked",
            @"%@, %@, stacked, from iPhone" : @"%@, %@, stacked, from iPhone",
            @"%@, %@, from iPhone" : @"%@, %@, from iPhone",
            @"Alerts" : @"Alerts"
        },
        @"zh_TW" : @{@"%@, %@, stacked" : @"%@，%@，已堆疊"},
        @"xx" : @{@"%@, %@, stacked" : @"nothing", @"%@, %@, from iPhone" : @"%@, %@"}
    };
}

@end

static AXError copyValues(AXUIElementRef element, CFArrayRef names, AXCopyMultipleAttributeOptions how,
                          CFArrayRef *found) {
    assert(element && !how);
    NSDictionary *has = ((__bridge Item *)element).has;
    // Nobody needs to know what a widget shows.
    assert(!has[@"private"]);
    NSMutableArray *all = [NSMutableArray array];
    for (NSString *name in (__bridge NSArray *)names) {
        AXError missing = kAXErrorNoValue;
        [all addObject:has[name] ?: CFBridgingRelease(AXValueCreate(kAXValueTypeAXError, &missing))];
    }
    *found = CFBridgingRetain(all);
    return kAXErrorSuccess;
}

static AXError press(AXUIElementRef element, CFStringRef action) {
    assert(CFEqual(action, kAXPressAction));
    [pressed addObject:(__bridge Item *)element];
    return kAXErrorSuccess;
}

@interface App : NSObject
@property pid_t processIdentifier;
@end
@implementation App

+ (NSArray<App *> *)runningApplicationsWithBundleIdentifier:(NSString *)bundle {
    App *app = [App new];
    app.processIdentifier = 7;
    return [bundle isEqual:@"org.spark"] ? @[ app ] : @[];
}

@end

// It has to know before the app comes to the front.
void noteFront(pid_t app, pid_t before) {
    assert(before > 0 && fronts.count == pressed.count);
    [fronts addObject:@(app)];
}

void becomeApp(void) {}

void sendPacket(NSData *packet) {
    const char *bytes = packet.bytes;
    assert(packet.length < 8192 && memchr(bytes, '\n', packet.length) == bytes + packet.length - 1);
    [sent addObject:[NSJSONSerialization JSONObjectWithData:packet options:0 error:nil]];
}

NSString *cleanTextField(NSString *text) {
    if (!text)
        return @"";
    return [[text componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet]
        componentsJoinedByString:@" "];
}

bool shareable(NSString *name, NSString *bundle) {
    assert(name && bundle.length);
    return ![name hasPrefix:@"1Password"];
}

NSDictionary<NSString *, NSString *> *appNames(bool installed) {
    NSDictionary *running =
        @{@"Spark" : @"org.spark", @"Google" : @"org.google", @"Google Chrome" : @"org.chrome"};
    NSMutableDictionary *names = [running mutableCopy];
    if (installed)
        names[@"行事曆"] = @"com.apple.iCal";
    return names;
}

#define AXUIElementCopyMultipleAttributeValues copyValues
#define AXUIElementPerformAction press
#define CFAbsoluteTimeGetCurrent() uptime
#define dictionaryWithContentsOfFile textsIn
#define NSRunningApplication App
#include "../crates/omaportal-host/mac/Notifications.m"

static Item *item(NSDictionary *has) {
    Item *item = [Item new];
    item.has = has;
    return item;
}

static Item *shown(NSString *kind, NSString *identifier, NSString *label) {
    return item(@{
        @"AXRole" : @"AXButton",
        @"AXSubrole" : [@"AXNotificationCenter" stringByAppendingString:kind],
        @"AXIdentifier" : identifier,
        @"AXAttributedDescription" : [[NSAttributedString alloc] initWithString:label]
    });
}

static Item *window(NSArray *items) {
    Item *scroll = item(@{@"AXRole" : @"AXScrollArea", @"AXChildren" : items});
    return item(@{@"AXRole" : @"AXWindow", @"AXChildren" : @[ item(@{@"AXChildren" : @[ scroll ]}) ]});
}

static Item *widget(void) {
    return item(@{
        @"AXIdentifier" : @"widget-local:com.apple.iCal",
        @"AXChildren" : @[ item(
            @{@"private" : @YES}) ]
    });
}

// Whatever is new after a look at these windows.
static NSArray<NSDictionary *> *lookAt(NSArray *windows) {
    sent = [NSMutableArray array];
    fake.has = @{@"AXWindows" : windows};
    look();
    uptime += 2;
    return sent;
}

// A new notification has to say the same thing twice.
static NSArray<NSDictionary *> *appears(NSArray *items) {
    assert(!lookAt(@[ window(@[ widget() ]), window(items) ]).count);
    return lookAt(@[ window(@[ widget() ]), window(items) ]);
}

static void expect(NSDictionary *line, NSString *app, NSString *name, NSString *title, NSString *text) {
    if ([line[@"app"] isEqual:app] && [line[@"name"] isEqual:name] && [line[@"title"] isEqual:title] &&
        [line[@"text"] isEqual:text] && [line[@"n"] unsignedIntValue] == last)
        return;
    NSLog(@"%@", line);
    abort();
}

static NSString *uuid(int i) { return [NSString stringWithFormat:@"8A2C5D5E-0000-4000-8000-%012d", i]; }

static NSDictionary *only(NSArray *all) {
    assert(all.count == 1);
    return all.firstObject;
}

int main(void) {
    @autoreleasepool {
        uptime = 1000;
        fake = [Item new];
        prepare();
        center = fake;
        pressed = [NSMutableArray array];
        fronts = [NSMutableArray array];
        arriving = true;

        // Those from before are old, and the same goes for looking again.
        Item *old = shown(@"Alert", uuid(1), @"Spark, Old, Text");
        for (int i = 0; i < 3; i++)
            assert(!lookAt(@[ window(@[ old ]) ]).count);
        assert(!lookAt(@[]).count && !lookAt(@[ window(@[ old ]) ]).count);

        // Languages put different things behind the name of the app.
        Item *mail = shown(@"Banner", uuid(2), @"Spark, Bob, Lunch?, At noon");
        NSArray *two = @[ mail, old ];
        expect(only(appears(two)), @"org.spark", @"Spark", @"Bob", @"Lunch?, At noon");
        assert(!lookAt(@[ window(two) ]).count);
        expect(only(appears(@[ shown(@"Banner", uuid(3), @"Spark 王小明, 會議, 明天十點") ])),
               @"org.spark", @"Spark", @"王小明", @"會議, 明天十點");
        expect(only(appears(@[ shown(@"Alert", uuid(4), @"\u200fSpark، \u200fBob, Hi") ])), @"org.spark",
               @"Spark", @"Bob", @"Hi");
        expect(only(appears(@[ shown(@"Banner", uuid(5), @"Google Chrome Done") ])), @"org.chrome",
               @"Google Chrome", @"Done", @"");
        // One that only runs in the background.
        expect(only(appears(@[ shown(@"Banner", uuid(6), @"行事曆 開會, 下午三點") ])),
               @"com.apple.iCal", @"行事曆", @"開會", @"下午三點");
        // A name must end where the label goes on.
        expect(only(appears(@[ shown(@"Banner", uuid(7), @"Sparkle, Update, Ready") ])), @"", @"",
               @"Sparkle", @"Update, Ready");
        assert(!appears(@[ shown(@"Banner", uuid(8), @"1Password, Code, 123456") ]).count);
        assert(!appears(@[ shown(@"Banner", uuid(9), @"") ]).count);

        // Several at once arrive in their order.
        NSArray *both = appears(@[
            shown(@"Banner", uuid(11), @"Spark, Second"), shown(@"Banner", uuid(10), @"Spark, First")
        ]);
        assert(both.count == 2 && [both[0][@"title"] isEqual:@"First"]);
        expect(both[1], @"org.spark", @"Spark", @"Second", @"");
        assert([both[0][@"n"] intValue] + 1 == [both[1][@"n"] intValue]);

        // The text can come later, and change later on.
        assert(!lookAt(@[ window(@[ shown(@"Banner", uuid(12), @"Spark") ]) ]).count);
        assert(!lookAt(@[ window(@[ shown(@"Banner", uuid(12), @"Spark, 10%") ]) ]).count);
        expect(only(lookAt(@[ window(@[ shown(@"Banner", uuid(12), @"Spark, 10%") ]) ])), @"org.spark",
               @"Spark", @"10%", @"");
        uint32_t number = last;
        expect(only(appears(@[ shown(@"Banner", uuid(12), @"Spark, 90%") ])), @"org.spark", @"Spark",
               @"90%", @"");
        assert(last == number);

        // A stack shows the newest one, whichever identifier it has.
        expect(only(appears(@[ shown(@"BannerStack", uuid(13), @"Spark, Third, stacked") ])),
               @"org.spark", @"Spark", @"Third", @"");
        expect(only(appears(@[ shown(@"BannerStack", uuid(13), @"Spark Fourth, Hi，已堆疊") ])),
               @"org.spark", @"Spark", @"Fourth", @"Hi");
        assert(last == number + 2);
        // It isn't new once it lies there alone.
        assert(!appears(@[ shown(@"Banner", uuid(13), @"Spark Fourth, Hi") ]).count);
        expect(only(appears(@[ shown(@"AlertStack", @"group", @"Spark, A, stacked, from iPhone") ])),
               @"org.spark", @"Spark", @"A", @"");

        // Without an identifier of its own, the same text can come again later.
        Item *again = shown(@"Banner", @"", @"Spark, Tea");
        assert(appears(@[ again ]).count == 1);
        for (int i = 0; i < 100; i++)
            assert(!lookAt(@[ window(@[ again ]) ]).count);
        assert(!lookAt(@[]).count && !appears(@[ again ]).count && !lookAt(@[]).count);
        uptime += 61;
        assert(!lookAt(@[]).count && appears(@[ again ]).count == 1);

        // The list has old ones, and they stay old.
        NSArray *more = @[ @"widget-editor-button", @"AXShowHistoryButton" ];
        for (NSString *identifier in more) {
            NSUInteger i = [more indexOfObject:identifier];
            Item *missed = shown(@"Banner", uuid(20 + (int)i), @"Spark, Missed");
            NSArray *list = @[ missed, mail, item(@{@"AXIdentifier" : identifier}) ];
            assert(!appears(list).count && !appears(@[ missed ]).count);
        }
        assert(!appears(@[ shown(@"Banner", uuid(22), @"Spark, Missed"), widget() ]).count);

        // As macOS 27.2 shows them, with texts that say where the title ends.
        Item *item27 = shown(@"Alert", uuid(31), @"行事曆, Tea, or coffee, At noon\nRoom 4");
        NSMutableDictionary *has = [item27.has mutableCopy];
        has[@"AXChildren"] = @[
            item(@{
                @"AXRole" : @"AXStaticText",
                @"AXIdentifier" : @"title",
                @"AXValue" : @"Tea, or coffee"
            }),
            item(@{
                @"AXRole" : @"AXStaticText",
                @"AXIdentifier" : @"body",
                @"AXValue" : @"At noon\nRoom 4"
            })
        ];
        item27.has = has;
        expect(only(appears(@[ item27, item(@{@"AXIdentifier" : @"widgets-overlay-view"}) ])),
               @"com.apple.iCal", @"行事曆", @"Tea, or coffee", @"At noon\nRoom 4");

        // Older versions: the app is somewhere else, or the texts are separate.
        Item *item15 = shown(@"Banner", uuid(30), @"Spark plugs, Sale, 50%");
        item15.has = @{
            @"AXSubrole" : @"AXNotificationCenterBanner",
            @"AXDescription" : @"Spark plugs, Sale, 50%",
            @"AXStackingIdentifier" : @"bundleIdentifier=org.shop-app;x"
        };
        expect(only(appears(@[ item15 ])), @"org.shop-app", @"", @"Spark plugs", @"Sale, 50%");
        NSArray *inside = @[
            item(@{@"AXRole" : @"AXStaticText", @"AXIdentifier" : @"header", @"AXValue" : @"SPARK"}),
            item(@{@"AXRole" : @"AXStaticText", @"AXIdentifier" : @"title", @"AXValue" : @"Doe, Bob"}),
            item(@{@"AXRole" : @"AXStaticText", @"AXValue" : @"One\r\nTwo\tand\x1b[0m"}),
        ];
        Item *item14 = item(@{
            @"AXSubrole" : @"AXNotificationCenterAlert",
            @"AXStackingIdentifier" : @"bundleIdentifier=org.spark",
            @"AXChildren" : inside
        });
        expect(only(appears(@[ item14 ])), @"org.spark", @"Spark", @"Doe, Bob", @"One\nTwo and [0m");

        // More text than anybody would read here.
        NSString *much = [@"" stringByPaddingToLength:5000 withString:@"會" startingAtIndex:0];
        NSDictionary *line = only(appears(
            @[ shown(@"Banner", uuid(40), [NSString stringWithFormat:@"Spark, %@, %@", much, much]) ]));
        assert([line[@"title"] length] == MAX_TITLE && [line[@"text"] length] == MAX_TEXT);

        // Numbers lead back to those that can be opened.
        Item *first = shown(@"Banner", uuid(50), @"Spark, Open me");
        number = [only(appears(@[ first ]))[@"n"] unsignedIntValue];
        uint32_t stack = [only(appears(@[ shown(@"AlertStack", uuid(51), @"Spark, Not me") ]))[@"n"]
            unsignedIntValue];
        // An app that isn't running has no number yet.
        Item *second = shown(@"Banner", uuid(52), @"行事曆, Me too");
        uint32_t late = [only(appears(@[ second ]))[@"n"] unsignedIntValue];
        for (NSNumber *n in @[ @(stack), @(number), @0, @99999, @(late) ])
            openNotification(n.unsignedIntValue);
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, false);
        assert(([pressed isEqual:@[ first, second ]] && [fronts isEqual:@[ @7, @0 ]]));

        // Nothing piles up.
        for (int i = 100; i < 1000; i++)
            lookAt(@[ window(@[
                shown(@"Banner", uuid(i), @"Spark, One"), shown(@"Banner", uuid(i - 1), @"Spark, One")
            ]) ]);
        assert(last > 900 && seen.count == MAX_SEEN && numbers.count <= MAX_SEEN);
        assert(pressable.count <= MAX_PRESSABLE + 1);
        NSArray *end = @[ window(@[ shown(@"Banner", uuid(999), @"Spark, One") ]) ];
        assert(lookAt(end).count == 1 && !lookAt(end).count);
    }
    return 0;
}
