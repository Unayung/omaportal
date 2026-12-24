// The menu bar is on the Mac's screen, so a mirror of a window has none. The
// viewer gets the commands in it as text and chooses one by its number.
#import "Host.h"

enum { MAX_ROWS = 3000, MAX_DEPTH = 5, MAX_TITLE = 200, MAX_RECORD = 16 * 1024 };

// Seconds for all menus of an app together.
static const CFTimeInterval Patience = 3;

// Everything here belongs to the menu queue. Number 1 is the first row.
static NSMutableArray *rows;
static NSMutableData *record;
static CFAbsoluteTime deadline, sent;

static NSArray *values(id element, NSArray *names) {
    CFArrayRef found = NULL;
    AXUIElementCopyMultipleAttributeValues((__bridge AXUIElementRef)element, (__bridge CFArrayRef)names,
                                           0, &found);
    return CFBridgingRelease(found);
}

// What an element lacks comes as an error value in its place.
static id value(NSArray *values, NSUInteger index, Class kind) {
    id found = index < values.count ? values[index] : nil;
    return [found isKindOfClass:kind] ? found : nil;
}

static void flush(bool last) {
    if (last)
        *(uint8_t *)record.mutableBytes |= MENU_END;
    frostlightRecord(RECORD_MENU, record.bytes, record.length);
    record = [NSMutableData dataWithLength:1];
    sent = CFAbsoluteTimeGetCurrent();
}

static NSString *field(NSString *text) {
    text = cleanTextField(text);
    if (text.length > MAX_TITLE)
        text = [text substringToIndex:[text rangeOfComposedCharacterSequenceAtIndex:MAX_TITLE].location];
    return [text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
}

static int shortcutModifiers(int flags) {
    return (flags & kAXMenuItemModifierShift ? SHIFT : 0) |
           (flags & kAXMenuItemModifierOption ? OPTION : 0) |
           (flags & kAXMenuItemModifierControl ? CONTROL : 0) |
           (flags & kAXMenuItemModifierNoCommand ? 0 : COMMAND);
}

// Depth first, so the rows above one tell where it is.
static void visit(id menu, int depth) {
    NSArray *names = @[
        (__bridge id)kAXTitleAttribute, (__bridge id)kAXChildrenAttribute,
        (__bridge id)kAXEnabledAttribute, (__bridge id)kAXMenuItemMarkCharAttribute,
        (__bridge id)kAXMenuItemCmdCharAttribute, (__bridge id)kAXMenuItemCmdVirtualKeyAttribute,
        (__bridge id)kAXMenuItemCmdModifiersAttribute
    ];
    NSArray *items = value(values(menu, @[ (__bridge id)kAXChildrenAttribute ]), 0, NSArray.class);
    // The first menu of every app is about the Mac.
    for (NSUInteger i = depth ? 0 : 1; i < items.count; i++) {
        if (rows.count >= MAX_ROWS || CFAbsoluteTimeGetCurrent() > deadline)
            return;
        NSArray *found = values(items[i], names);
        NSString *title = field(value(found, 0, NSString.class));
        // A line between two groups.
        if (!title.length)
            continue;
        id submenu = [value(found, 1, NSArray.class) firstObject];
        int state = (submenu ? MENU_LEADS : 0) |
                    ([value(found, 2, NSNumber.class) boolValue] ? MENU_ENABLED : 0) |
                    ([value(found, 3, NSString.class) length] ? MENU_MARKED : 0);
        // Return, the arrows and their like have no character of their own.
        NSString *key = field(value(found, 4, NSString.class));
        NSNumber *code = value(found, 5, NSNumber.class);
        if (code && (!key.length || [key characterAtIndex:0] >= NSUpArrowFunctionKey))
            key = [NSString stringWithFormat:@"#%d", code.intValue];
        int modifiers = key.length ? shortcutModifiers([value(found, 6, NSNumber.class) intValue]) : 0;
        [rows addObject:items[i]];
        NSData *line = [[NSString stringWithFormat:@"%d\t%d\t%d\t%@\t%@\n", depth, state, modifiers, key,
                                                   title] dataUsingEncoding:NSUTF8StringEncoding];
        if (record.length + line.length > MAX_RECORD ||
            (record.length > 1 && CFAbsoluteTimeGetCurrent() - sent > 0.1))
            flush(false);
        [record appendData:line];
        if (submenu && depth < MAX_DEPTH)
            visit(submenu, depth + 1);
    }
}

static void list(void) {
    rows = [NSMutableArray array];
    record = [NSMutableData dataWithBytes:&(uint8_t){MENU_BEGIN} length:1];
    sent = CFAbsoluteTimeGetCurrent();
    deadline = sent + Patience;
    id app = CFBridgingRelease(AXUIElementCreateApplication(mirroredApp()));
    // An app that hangs must not keep us for longer.
    AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)app, 0.5);
    id bar = value(values(app, @[ (__bridge id)kAXMenuBarAttribute ]), 0, NSObject.class);
    if (bar && CFGetTypeID((__bridge CFTypeRef)bar) == AXUIElementGetTypeID())
        visit(bar, 0);
    flush(true);
}

void useMenu(uint32_t number) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        queue = dispatch_queue_create("com.bgub.beam.menu", DISPATCH_QUEUE_SERIAL);
    });
    // Apps can be slow to answer. Never hold up the input thread.
    dispatch_async(queue, ^{
        @autoreleasepool {
            if (!number)
                list();
            else if (number <= rows.count)
                AXUIElementPerformAction((__bridge AXUIElementRef)rows[number - 1], kAXPressAction);
        }
    });
}
