// The menus of a made-up app become rows of text, and a row chooses its command.
#import "../crates/frostlight-mac/mac/Host.h"
#include <assert.h>

@interface Item : NSObject
@property NSDictionary *has;
@end
@implementation Item
@end

static Item *fake;
static NSMutableArray<NSData *> *records;
static NSMutableArray *pressed;
static dispatch_semaphore_t done;
static CFAbsoluteTime now;
// Seconds the app takes for each answer.
static double slowness;

static AXError copyValues(AXUIElementRef element, CFArrayRef names, AXCopyMultipleAttributeOptions how,
                          CFArrayRef *found) {
    assert(!how);
    now += slowness;
    NSMutableArray *all = [NSMutableArray array];
    for (NSString *name in (__bridge NSArray *)names) {
        AXError missing = kAXErrorNoValue;
        [all addObject:((__bridge Item *)element).has[name]
                           ?: CFBridgingRelease(AXValueCreate(kAXValueTypeAXError, &missing))];
    }
    *found = CFBridgingRetain(all);
    return kAXErrorSuccess;
}

static AXError press(AXUIElementRef element, CFStringRef action) {
    assert(CFEqual(action, kAXPressAction));
    [pressed addObject:(__bridge Item *)element];
    dispatch_semaphore_signal(done);
    return kAXErrorSuccess;
}

void frostlightRecord(uint32_t kind, const uint8_t *bytes, size_t length) {
    assert(kind == RECORD_MENU && length && length <= 16 * 1024);
    [records addObject:[NSData dataWithBytes:bytes length:length]];
    if (bytes[0] & MENU_END)
        dispatch_semaphore_signal(done);
}

NSString *cleanTextField(NSString *text) {
    if (!text)
        return @"";
    return [[text componentsSeparatedByCharactersInSet:NSCharacterSet.controlCharacterSet]
        componentsJoinedByString:@" "];
}

pid_t mirroredApp(void) { return 7; }

#define AXUIElementCopyMultipleAttributeValues copyValues
#define AXUIElementCreateApplication(pid) (assert(pid == 7), (AXUIElementRef)CFBridgingRetain(fake))
#define AXUIElementSetMessagingTimeout(element, seconds) assert((element) && (seconds) < 1)
#define AXUIElementPerformAction press
#define AXUIElementGetTypeID() CFGetTypeID((__bridge CFTypeRef)[Item new])
#define CFAbsoluteTimeGetCurrent() now
#include "../crates/frostlight-mac/mac/Menu.m"

static Item *item(NSString *title, NSDictionary *more) {
    Item *item = [Item new];
    NSMutableDictionary *has = [@{@"AXTitle" : title, @"AXEnabled" : @YES} mutableCopy];
    [has addEntriesFromDictionary:more];
    item.has = has;
    return item;
}

static Item *menu(NSString *title, NSArray *items) {
    return item(title, @{@"AXChildren" : @[ item(title, @{@"AXChildren" : items}) ]});
}

static void finish(void) {
    assert(!dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)));
}

static NSString *listed(NSArray *menus) {
    fake = [Item new];
    fake.has = menus ? @{@"AXMenuBar" : item(@"", @{@"AXChildren" : menus})} : @{};
    records = [NSMutableArray array];
    useMenu(0);
    finish();
    NSMutableString *all = [NSMutableString string];
    for (NSData *record in records) {
        uint8_t flags = *(const uint8_t *)record.bytes;
        assert(!(flags & MENU_BEGIN) == (record != records.firstObject));
        assert(!(flags & MENU_END) == (record != records.lastObject));
        NSString *text =
            [[NSString alloc] initWithData:[record subdataWithRange:NSMakeRange(1, record.length - 1)]
                                  encoding:NSUTF8StringEncoding];
        assert(!text.length || [text hasSuffix:@"\n"]);
        [all appendString:text];
    }
    return all;
}

int main(void) {
    @autoreleasepool {
        done = dispatch_semaphore_create(0);
        pressed = [NSMutableArray array];
        // An app without any, or one that says nothing.
        assert([listed(nil) isEqual:@""] && records.count == 1);
        assert([listed(@[]) isEqual:@""] && records.count == 1);

        NSString *up = [NSString stringWithFormat:@"%C", (unichar)NSUpArrowFunctionKey];
        Item *save = item(@"Save", @{@"AXMenuItemCmdChar" : @"S", @"AXMenuItemCmdModifiers" : @0});
        Item *recent = item(@"會議紀錄.rtf", @{});
        NSArray *menus = @[
            menu(@"Apple", @[ item(@"Shut Down…", @{}) ]),
            menu(@"File",
                 @[
                     save, item(@"", @{}), menu(@"Open Recent", @[ recent ]),
                     item(
                         @"Revert",
                         @{@"AXEnabled" : @NO}),
                     item(
                         @"Up", @{
                             @"AXMenuItemCmdChar" : up,
                             @"AXMenuItemCmdVirtualKey" : @126,
                             @"AXMenuItemCmdModifiers" :
                                 @(kAXMenuItemModifierShift | kAXMenuItemModifierOption)
                         }),
                     item(
                         @"Go", @{
                             @"AXMenuItemCmdVirtualKey" : @36,
                             @"AXMenuItemCmdModifiers" :
                                 @(kAXMenuItemModifierNoCommand | kAXMenuItemModifierControl)
                         }),
                     item(@" Two\nlines\t", @{@"AXMenuItemMarkChar" : @"✓"})
                 ])
        ];
        NSArray *rows = @[
            @"0\t3\t0\t\tFile", @"1\t1\t8\tS\tSave", @"1\t3\t0\t\tOpen Recent",
            @"2\t1\t0\t\t會議紀錄.rtf", @"1\t0\t0\t\tRevert", @"1\t1\t13\t#126\tUp", @"1\t1\t2\t#36\tGo",
            @"1\t5\t0\t\tTwo lines", @""
        ];
        assert([listed(menus) isEqual:[rows componentsJoinedByString:@"\n"]]);

        // Rows count from one. Whatever isn't among them does nothing.
        useMenu(9);
        useMenu(4);
        finish();
        useMenu(2);
        finish();
        assert(([pressed isEqual:@[ recent, save ]]));

        // More than anybody could read, in records of a bearable size.
        NSMutableArray *many = [NSMutableArray array];
        NSString *family = @"👩‍💻";
        NSString *title = [@"" stringByPaddingToLength:family.length * 90
                                            withString:family
                                       startingAtIndex:0];
        for (int i = 0; i < 4000; i++)
            [many addObject:item(title, @{})];
        NSArray *lines =
            [listed(@[ item(@"", @{}), menu(@"Many", many) ]) componentsSeparatedByString:@"\n"];
        assert(lines.count == 3001 && records.count > 10);
        NSString *shortened = [lines[1] componentsSeparatedByString:@"\t"].lastObject;
        assert(shortened.length <= 200 && shortened.length > 190 && !(shortened.length % family.length));

        // Give up on an app that takes ages, but send what there is, bit by bit.
        slowness = 0.06;
        lines = [listed(@[ item(@"", @{}), menu(@"Many", many) ]) componentsSeparatedByString:@"\n"];
        assert(lines.count > 40 && lines.count < 60 && records.count > 20);
        // A menu that leads into itself ends, too.
        slowness = 0;
        Item *loop = menu(@"Loop", @[]);
        loop.has = @{@"AXTitle" : @"Loop", @"AXChildren" : @[ item(@"", @{@"AXChildren" : @[ loop ]}) ]};
        assert([listed(@[ item(@"", @{}), loop ]) componentsSeparatedByString:@"\n"].count == 7);
    }
}
