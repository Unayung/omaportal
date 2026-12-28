#import "../crates/omaportal-host/mac/Catalog.m"
#include <assert.h>

static NSURL *makeApp(NSURL *root, NSString *path, NSString *bid) {
    NSURL *app = [root URLByAppendingPathComponent:path];
    NSURL *contents = [app URLByAppendingPathComponent:@"Contents"];
    assert([NSFileManager.defaultManager createDirectoryAtURL:contents
                                  withIntermediateDirectories:YES
                                                   attributes:nil
                                                        error:nil]);
    NSURL *info = [contents URLByAppendingPathComponent:@"Info.plist"];
    assert([@{@"CFBundleIdentifier" : bid} writeToURL:info error:nil]);
    return app;
}

static void findsAppsInFolders(void) {
    NSString *name = [@"omaportal-catalog-" stringByAppendingString:NSUUID.UUID.UUIDString];
    NSURL *root = [[NSURL fileURLWithPath:NSTemporaryDirectory()] URLByAppendingPathComponent:name];
    makeApp(root, @"Editor.app", @"test.editor");
    makeApp(root, @"Editor.app/Contents/Helper.app", @"test.helper");
    makeApp(root, @"Games/Kart.app", @"test.kart");
    makeApp(root, @"Games/More/Golf.app", @"test.golf");
    makeApp(root, @"Web Apps.localized/Mail.app", @"test.mail");
    makeApp(root, @"Games/KeePassXC.app", @"test.keepass");
    // The same app twice, with the folder before and after it.
    makeApp(root, @"A/Editor.app", @"test.editor");
    makeApp(root, @"Z/Editor.app", @"test.editor");
    NSMutableDictionary<NSString *, NSURL *> *apps = [NSMutableDictionary dictionary];
    addApps(apps, root, true);
    NSArray *found = [apps.allKeys sortedArrayUsingSelector:@selector(compare:)];
    assert([found isEqual:(@[ @"test.editor", @"test.kart", @"test.mail" ])]);
    NSString *folder = apps[@"test.editor"].URLByDeletingLastPathComponent.lastPathComponent;
    assert([folder isEqual:name]);
    assert([NSFileManager.defaultManager removeItemAtURL:root error:nil]);

    // macOS has its own folder of apps.
    assert([installedApps()[@"com.apple.Terminal"].path
        isEqual:@"/System/Applications/Utilities/Terminal.app"]);
}

// Launchers read this as true or false. A number there makes them refuse the whole list.
int main(void) {
    findsAppsInFolders();
    NSURL *notes = [NSURL fileURLWithPath:@"/System/Applications/Notes.app"];
    NSURL *keynote = [NSURL fileURLWithPath:@"/Applications/Keynote.app"];
    NSURL *safari = [NSURL fileURLWithPath:@"/Applications/Safari.app"];
    NSArray *marks = @[
        included(@"com.apple.Notes", notes), included(@"com.apple.Keynote", keynote),
        included(@"com.apple.Safari", safari)
    ];
    NSData *json = [NSJSONSerialization dataWithJSONObject:marks options:0 error:nil];
    assert([json isEqual:[@"[true,false,true]" dataUsingEncoding:NSUTF8StringEncoding]]);

    // An empty picture would only have some hundred characters.
    for (NSString *name in @[ @"Books", @"Notes" ]) {
        NSString *path = [NSString stringWithFormat:@"/System/Applications/%@.app", name];
        assert(iconData([NSURL fileURLWithPath:path]).length > 1000);
    }
}
