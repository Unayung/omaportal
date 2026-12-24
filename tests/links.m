// Where a link goes: to the session of the app it was opened in, or not.
#import <AppKit/AppKit.h>
#include <assert.h>

// A Mac of its own. The name of an app is all there is to it.
static NSMutableDictionary<NSString *, NSURL *> *defaults;
static NSString *former;
static NSString *refuses;
static int questions;

@interface Bundle : NSObject
@property NSString *bundleIdentifier;
@property NSURL *bundleURL;
@property(class, readonly) Bundle *mainBundle;
@end
@implementation Bundle

+ (Bundle *)bundleWithURL:(NSURL *)url {
    Bundle *bundle = [Bundle new];
    bundle.bundleIdentifier = url.lastPathComponent;
    bundle.bundleURL = url;
    return bundle;
}

+ (Bundle *)mainBundle {
    return [self bundleWithURL:[NSURL fileURLWithPath:@"/Links"]];
}

@end

@interface Notes : NSObject
@property(class, readonly) Notes *standardUserDefaults;
@end
@implementation Notes

+ (Notes *)standardUserDefaults {
    return [Notes new];
}

- (NSString *)stringForKey:(NSString *)key {
    return former;
}

- (void)setObject:(NSString *)value forKey:(NSString *)key {
    former = value;
}

@end

@interface Workspace : NSObject
@property(class, readonly) Workspace *sharedWorkspace;
@end
@implementation Workspace

+ (Workspace *)sharedWorkspace {
    return [Workspace new];
}

- (NSURL *)URLForApplicationToOpenURL:(NSURL *)page {
    return defaults[page.scheme];
}

- (NSURL *)URLForApplicationWithBundleIdentifier:(NSString *)name {
    return [NSURL fileURLWithPath:[@"/" stringByAppendingString:name]];
}

- (void)setDefaultApplicationAtURL:(NSURL *)app
              toOpenURLsWithScheme:(NSString *)scheme
                 completionHandler:(void (^)(NSError *))then {
    questions++;
    if ([scheme isEqual:refuses])
        return then([NSError errorWithDomain:NSCocoaErrorDomain code:1 userInfo:nil]);
    defaults[scheme] = app;
    then(nil);
}

- (void)openURLs:(NSArray<NSURL *> *)urls
    withApplicationAtURL:(NSURL *)app
           configuration:(NSWorkspaceOpenConfiguration *)configuration
       completionHandler:(void (^)(NSRunningApplication *, NSError *))then {
    abort();
}

@end

#define NSBundle Bundle
#define NSUserDefaults Notes
#define NSWorkspace Workspace
#define main linksMain
#include "../crates/frostlight-mac/mac/Links.m"
#undef main

// Begins with these two apps and returns what is left in the end.
static NSString *after(NSString *http, NSString *https, bool standard, bool fine) {
    defaults = [@{@"http" : [NSURL fileURLWithPath:http], @"https" : [NSURL fileURLWithPath:https]}
        mutableCopy];
    questions = 0;
    __block int answers = 0;
    become(standard, ^(bool done) {
        assert(done == fine);
        answers++;
    });
    assert(answers == 1);
    return [NSString stringWithFormat:@"%@ %@", defaults[@"http"].lastPathComponent,
                                      defaults[@"https"].lastPathComponent];
}

static void becomesDefault(void) {
    assert([after(@"/Fox", @"/Fox", true, true) isEqual:@"Links Links"] && [former isEqual:@"Fox"]);
    assert([after(@"/Links", @"/Links", true, true) isEqual:@"Links Links"] && !questions);
    assert([former isEqual:@"Fox"]);
    assert([after(@"/Links", @"/Links", false, true) isEqual:@"Fox Fox"]);
    // Each can be on its own.
    assert([after(@"/Links", @"/Bear", false, true) isEqual:@"Fox Bear"] && questions == 1);
    assert([after(@"/Bear", @"/Links", false, true) isEqual:@"Bear Fox"] && questions == 1);
    assert([after(@"/Fox", @"/Bear", false, true) isEqual:@"Fox Bear"] && !questions);
    assert([after(@"/Bear", @"/Links", true, true) isEqual:@"Links Links"]);
    assert([former isEqual:@"Bear"]);
    // Whoever says no once has said no to both.
    refuses = @"http";
    assert([after(@"/Fox", @"/Bear", true, false) isEqual:@"Fox Bear"]);
    refuses = @"https";
    assert([after(@"/Fox", @"/Bear", true, false) isEqual:@"Fox Bear"]);
    refuses = nil;
}

static bool stays(NSString *link) { return belongsHere([NSURLComponents componentsWithString:link], 0); }

// A session that answers one offer after another.
static int session(NSString *path, NSString *answers, NSMutableArray *offers, dispatch_group_t group) {
    struct sockaddr_un address = {.sun_family = AF_UNIX};
    strlcpy(address.sun_path, path.UTF8String, sizeof address.sun_path);
    int server = socket(AF_UNIX, SOCK_STREAM, 0);
    assert(!bind(server, (struct sockaddr *)&address, sizeof address) && !listen(server, 4));
    dispatch_group_async(group, dispatch_get_global_queue(0, 0), ^{
        for (NSUInteger i = 0; i < answers.length; i++) {
            char text[LONGEST];
            int fd = accept(server, NULL, NULL);
            ssize_t size = read(fd, text, sizeof text);
            assert(size > 0);
            NSString *offer = [[NSString alloc] initWithBytes:text
                                                       length:(NSUInteger)size
                                                     encoding:NSUTF8StringEncoding];
            @synchronized(offers) {
                [offers addObject:offer];
            }
            if ([answers characterAtIndex:i] == '1')
                write(fd, "1", 1);
            close(fd);
        }
    });
    return server;
}

int main(void) {
    @autoreleasepool {
        becomesDefault();
        for (NSString *link in @[
                 @"https://example.com/", @"HTTP://example.com", @"https://example.com/?next=a:b",
                 @"https://example.com/?u=https://example.org/%3Fv%3D1", @"https://localhost.example",
                 @"https://example.com/?redirect_uri=https%3A%2F%2Fexample.org%2Fdone"
             ])
            assert(!stays(link));
        for (NSString *link in @[
                 @"http://localhost:8080/", @"http://127.0.0.1", @"http://[::1]:3000/", @"file:///etc",
                 @"https://", @"http://app.localhost/", @"mailto:someone",
                 @"https://example.com/?redirect_uri=http%3A%2F%2Flocalhost%3A1234%2F",
                 @"https://example.com/?a=1&redirect_uri=com.example.app%3A%2Foauth",
                 @"https://example.com/?u=https%3A%2F%2Fexample.org%2F%3Fback%3Dslack%253A%252F%252Fdone"
             ])
            assert(stays(link));

        char folder[] = "/tmp/frostlight-links.XXXXXX";
        assert(mkdtemp(folder));
        NSString *root = @(folder);
        NSURL *link = [NSURL URLWithString:@"https://example.com/?q=%E4%B8%AD#here"];
        assert(!taken("/nowhere", 7, link) && !taken(folder, 7, link));
        NSMutableArray *offers = [NSMutableArray array];
        dispatch_group_t group = dispatch_group_create();
        NSString *first = [root stringByAppendingPathComponent:@"link-1"],
                 *second = [root stringByAppendingPathComponent:@"link-2"];
        int a = session(first, @"01", offers, group), b = session(second, @"01", offers, group);
        assert(!taken(folder, 7, link) && offers.count == 2);
        assert([offers[0] isEqual:@"7 https://example.com/?q=%E4%B8%AD#here\n"]);
        // One is enough. After that, it hangs, and the other one gets its turn.
        assert(taken(folder, 7, link) && offers.count == 3);
        assert(taken(folder, 7, link) && offers.count == 4);
        dispatch_group_wait(group, DISPATCH_TIME_FOREVER);
        // Sessions that are gone leave their address behind.
        close(a);
        close(b);
        assert(!access(first.fileSystemRepresentation, F_OK));
        assert(!taken(folder, 7, link));
        assert(access(first.fileSystemRepresentation, F_OK) &&
               access(second.fileSystemRepresentation, F_OK));
        assert(!taken(folder, 0, link));
        // Nobody else may listen in.
        int c = session(first, @"1", offers, group);
        chmod(folder, 0755);
        assert(!taken(folder, 7, link));
        chmod(folder, 0700);
        assert(taken(folder, 7, link));
        dispatch_group_wait(group, DISPATCH_TIME_FOREVER);
        close(c);
        [NSFileManager.defaultManager removeItemAtPath:root error:nil];
    }
}
