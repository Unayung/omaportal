#import "../crates/omaportal-host/mac/Catalog.m"
#include <assert.h>

// Launchers read this as true or false. A number there makes them refuse the whole list.
int main(void) {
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
