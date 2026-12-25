#import <AppKit/AppKit.h>
#include <assert.h>

@interface NSWorkspace (TrayTest)
- (void)checkApplicationAtURL:(NSURL *)url
                configuration:(NSWorkspaceOpenConfiguration *)configuration
            completionHandler:(void (^)(NSRunningApplication *, NSError *))handler;
@end

// Shows no item, and opens nothing.
#define openApplicationAtURL checkApplicationAtURL
#import "../crates/omaportal-client/native/mac/tray.m"
#undef openApplicationAtURL

static NSArray<NSString *> *opened;

@implementation NSWorkspace (TrayTest)

- (void)checkApplicationAtURL:(NSURL *)url
                configuration:(NSWorkspaceOpenConfiguration *)configuration
            completionHandler:(void (^)(NSRunningApplication *, NSError *))handler {
    assert([url isEqual:NSBundle.mainBundle.bundleURL]);
    // Another process of this app is running, at least the one of the item.
    assert(configuration.createsNewApplicationInstance);
    opened = configuration.arguments;
}

@end

static Tray *tray;

static bool hears(NSString *line) { return [tray show:[line dataUsingEncoding:NSUTF8StringEncoding]]; }

static NSString *entries(void) {
    NSMutableArray *titles = [NSMutableArray array];
    for (NSMenuItem *item in tray.menu.itemArray)
        [titles addObject:item.separatorItem ? @"-" : item.title];
    return [titles componentsJoinedByString:@"|"];
}

static NSMenuItem *entry(NSString *title) { return [tray.menu itemWithTitle:title]; }

static NSData *drawn(NSString *state) {
    NSImage *image = portal(state);
    assert(image.template);
    return image.TIFFRepresentation;
}

int main(void) {
    @autoreleasepool {
        tray = [Tray new];
        assert(!hears(@"no JSON") && !hears(@"[]") && !tray.menu);

        assert(hears(@"{\"machines\":[],\"autostart\":false}"));
        assert(
            [entries() isEqual:@"Open Omaportal|-|No computers yet|-|Share this Mac…|Start at Login"]);
        assert([tray.state isEqual:@"idle"] && [tray.summary isEqual:@"No computers yet"]);
        assert(entry(@"Start at Login").state == NSControlStateValueOff);
        assert([entry(@"Start at Login").representedObject isEqual:(@[ @"autostart", @"on" ])]);

        assert(hears(@"{\"machines\":["
                      "{\"id\":\"1\",\"host\":\"studio\",\"state\":\"connected\"},"
                      "{\"id\":\"2\",\"host\":\"book\",\"state\":\"offline\","
                      "\"reason\":\"book is asleep\",\"hint\":\"Wake it\"},"
                      "{\"id\":\"3\",\"host\":\"mini\",\"state\":\"idle\"}],\"autostart\":true}"));
        assert([entries() isEqual:@"Open Omaportal|-|studio · Connected|Reconnect studio|book is asleep|"
                                   "Reconnect book|mini · Not connected|Reconnect mini|-|"
                                   "Share this Mac…|Start at Login"]);
        // What needs attention shows.
        assert([tray.state isEqual:@"offline"]);
        assert([tray.summary isEqual:@"studio · Connected\nbook is asleep\nmini · Not connected"]);
        assert(!entry(@"book is asleep").action &&
               [entry(@"book is asleep").toolTip isEqual:@"Wake it"]);
        assert([entry(@"Reconnect book").representedObject
            isEqual:(@[ @"reconnect", @"--machine", @"2" ])]);
        assert(entry(@"Start at Login").state == NSControlStateValueOn);
        assert([entry(@"Start at Login").representedObject isEqual:(@[ @"autostart", @"off" ])]);

        for (NSMenuItem *item in @[ entry(@"Open Omaportal"), entry(@"Share this Mac…") ])
            [NSApplication.sharedApplication sendAction:item.action to:item.target from:item];
        assert([opened isEqual:@[ @"--share" ]]);
        assert(![tray applicationShouldHandleReopen:NSApp hasVisibleWindows:NO] && !opened.count);

        NSMutableSet *pictures = [NSMutableSet set];
        for (NSString *state in states())
            [pictures addObject:drawn(state)];
        assert(pictures.count == 4);
    }
}
